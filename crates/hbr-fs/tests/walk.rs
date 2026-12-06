//! HM-05 walk contract tests: streaming per-directory-sorted iteration,
//! ignore rules, symlink policies.
//!
//! Plan pin (milestones/HM-05.md, quoted verbatim):
//! - A4: "Symlinks are never silently followed out of the worktree root."

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fs::{PathToken, SymlinkPolicy, WalkOptions, walk_sorted_with};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-fs-walk-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn write_all(root: &Path, files: &[&str]) {
    for rel in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, b"x").expect("file");
    }
}

/// The streaming walk yields entries lazily, sorted within each directory,
/// and sees the same set as the collected walk.
#[test]
fn streaming_walk_sorts_each_directory_and_completes() {
    let root = scratch("stream");
    write_all(&root, &["b.txt", "a.txt", "sub/z.txt", "sub/a.txt"]);

    let options = WalkOptions::default();
    let streamed: Vec<String> = hbr_fs::walk_iter(&root, &options)
        .expect("walk starts")
        .map(|entry| entry.expect("entry").to_string())
        .collect();

    assert_eq!(
        streamed,
        vec![
            "@repo/a.txt",
            "@repo/b.txt",
            "@repo/sub",
            "@repo/sub/a.txt",
            "@repo/sub/z.txt",
        ],
        "per-directory sort: root entries sorted, the sub directory, then its subtree"
    );

    let collected = walk_sorted_with(&root, &options).expect("collected walk");
    assert_eq!(
        collected.len(),
        5,
        "the collected walk sees exactly the streamed set (directories included)"
    );
}

/// Ignore rules: with `respect_ignore_rules` the walk skips paths matched by
/// a `.ignore` file; the default keeps seeing everything.
#[test]
fn ignore_rules_are_optional_and_off_by_default() {
    let root = scratch("ignore-rules");
    write_all(&root, &["keep.txt", "ignored-dir/generated.tmp"]);
    std::fs::write(root.join(".ignore"), b"generated.tmp\n").expect("ignore file");

    let default_walk = walk_sorted_with(&root, &WalkOptions::default()).expect("default walk");
    assert!(
        default_walk
            .iter()
            .any(|token| token.as_str() == "ignored-dir/generated.tmp"),
        "by default every file is a token (HM-02 behavior)"
    );

    let options = WalkOptions {
        respect_ignore_rules: true,
        ..WalkOptions::default()
    };
    let respecting = walk_sorted_with(&root, &options).expect("respecting walk");
    assert!(
        !respecting
            .iter()
            .any(|token| token.as_str() == "ignored-dir/generated.tmp"),
        "the ignore rule hides the generated file"
    );
    assert!(
        respecting.iter().any(|token| token.as_str() == "keep.txt"),
        "unignored files are still walked"
    );
}

/// Parallel walking returns the same deterministic sorted set.
#[test]
fn parallel_walk_matches_the_sequential_set() {
    let root = scratch("parallel");
    write_all(&root, &["a.txt", "m.txt", "z.txt", "d1/f.txt", "d2/g.txt"]);

    let sequential = walk_sorted_with(&root, &WalkOptions::default()).expect("sequential");
    let parallel = walk_sorted_with(
        &root,
        &WalkOptions {
            parallel: true,
            ..WalkOptions::default()
        },
    )
    .expect("parallel");
    assert_eq!(
        sequential, parallel,
        "parallel results are sorted identically"
    );
}

/// A4 (walk side): `Record` (the default) yields a symlink as a token and
/// never follows it out of the root.
#[test]
fn a4_walk_record_yields_links_without_following() {
    // "Symlinks are never silently followed out of the worktree root."
    let root = scratch("walk-record");
    write_all(&root, &["real.txt"]);
    let outside = scratch("walk-record-outside").join("secret.txt");
    std::fs::write(&outside, b"outside").expect("outside file");
    symlink(&outside, root.join("escape.lnk")).expect("escape link");

    let tokens = walk_sorted_with(&root, &WalkOptions::default()).expect("walk");
    let rendered: Vec<&str> = tokens.iter().map(PathToken::as_str).collect();
    assert!(
        rendered.contains(&"escape.lnk"),
        "the link itself is recorded as a token"
    );
    assert_eq!(rendered.len(), 2, "the link's target is not walked");
}

/// A4 (walk side): `Reject` refuses any symlink with the typed diagnostic
/// (`HBR-0013`).
#[test]
fn a4_walk_reject_refuses_links() {
    let root = scratch("walk-reject");
    write_all(&root, &["real.txt"]);
    symlink("real.txt", root.join("inside.lnk")).expect("in-root link");

    let options = WalkOptions {
        symlinks: SymlinkPolicy::Reject,
        ..WalkOptions::default()
    };
    let error = walk_sorted_with(&root, &options).expect_err("links are rejected");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0013");
}

/// A4 (walk side): `FollowWithin` follows links resolving inside the root
/// and refuses escaping links with the typed diagnostic.
#[test]
fn a4_walk_follow_within_refuses_escape() {
    let root = scratch("walk-follow");
    write_all(&root, &["real.txt"]);
    let outside = scratch("walk-follow-outside").join("secret.txt");
    std::fs::write(&outside, b"outside").expect("outside file");
    symlink(&outside, root.join("escape.lnk")).expect("escape link");

    let options = WalkOptions {
        symlinks: SymlinkPolicy::FollowWithin(root.clone()),
        ..WalkOptions::default()
    };
    let error = walk_sorted_with(&root, &options).expect_err("escaping link refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0013");
    assert!(
        error.diagnostic().message().contains("escape.lnk"),
        "the diagnostic names the escaping link: {}",
        error.diagnostic().message()
    );
}

/// `FollowWithin` walks through an in-root directory link without leaving the
/// root.
#[test]
fn follow_within_walks_through_in_root_dir_link() {
    let root = scratch("walk-follow-dir");
    write_all(&root, &["real.txt", "target/inner.txt"]);
    symlink("target", root.join("alias")).expect("dir link");

    let options = WalkOptions {
        symlinks: SymlinkPolicy::FollowWithin(root.clone()),
        ..WalkOptions::default()
    };
    let tokens = walk_sorted_with(&root, &options).expect("walk");
    let rendered: Vec<&str> = tokens.iter().map(PathToken::as_str).collect();
    assert!(
        rendered.contains(&"alias/inner.txt"),
        "the in-root dir link is walked through: {rendered:?}"
    );
    assert_eq!(
        rendered.len(),
        5,
        "real.txt, target, target/inner.txt, alias, alias/inner.txt"
    );
}

/// A missing root still reports the root path in the walk diagnostic
/// (HM-02 contract carried over to the new walk seam).
#[test]
fn missing_root_walk_reports_the_root_path() {
    let ghost = Path::new("/definitely/missing/hbr-fs-root");
    let error = walk_sorted_with(ghost, &WalkOptions::default()).expect_err("missing root");
    assert!(
        error
            .to_string()
            .contains("/definitely/missing/hbr-fs-root")
    );
}
