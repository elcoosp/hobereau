//! HM-05 `copy_tree` contract tests: deterministic materialization, normalized
//! modes, symlink policies.
//!
//! Plan pin (milestones/HM-05.md, quoted verbatim):
//! - A4: "Symlinks are never silently followed out of the worktree root."

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fs::{FileCopy, MaterializePolicy, SymlinkPolicy};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-fs-tree-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Builds a small source tree: nested dirs, two files, one executable, one
/// in-root symlink.
fn build_source(root: &Path) {
    std::fs::create_dir_all(root.join("src/deep")).expect("dirs");
    std::fs::write(root.join("src/main.swift"), b"print(1)").expect("file");
    std::fs::write(root.join("src/deep/inner.txt"), b"inner").expect("file");
    let exe = root.join("src/hobereau-bin");
    std::fs::write(&exe, b"#!/bin/sh").expect("exe");
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    symlink("main.swift", root.join("src/link.swift")).expect("link");
}

/// `copy_tree` materializes every file, preserves the executable bit and
/// normalizes modes deterministically (dirs 0o755, files 0o644/0o755).
#[test]
fn copy_tree_materializes_files_and_normalizes_modes() {
    let src_root = scratch("modes-src");
    let dst_root = scratch("modes-dst");
    build_source(&src_root);

    let stats = hbr_fs::copy_tree(
        &src_root,
        &dst_root,
        MaterializePolicy::Copy,
        &SymlinkPolicy::Record,
        &FileCopy::new(),
    )
    .expect("tree copies");

    assert_eq!(
        std::fs::read(dst_root.join("src/main.swift")).expect("read"),
        b"print(1)"
    );
    assert_eq!(
        std::fs::read(dst_root.join("src/deep/inner.txt")).expect("read"),
        b"inner"
    );
    let exe_mode = std::fs::metadata(dst_root.join("src/hobereau-bin"))
        .expect("exe stat")
        .permissions()
        .mode();
    assert_eq!(exe_mode & 0o777, 0o755, "executable bit preserved");
    let file_mode = std::fs::metadata(dst_root.join("src/main.swift"))
        .expect("file stat")
        .permissions()
        .mode();
    assert_eq!(file_mode & 0o777, 0o644, "plain file mode normalized");
    let dir_mode = std::fs::metadata(dst_root.join("src"))
        .expect("dir stat")
        .permissions()
        .mode();
    assert_eq!(dir_mode & 0o777, 0o755, "directory mode normalized");

    assert_eq!(stats.files, 3, "two plain files plus the executable");
    assert_eq!(stats.dirs, 2, "src and src/deep");
    assert_eq!(stats.symlinks, 1, "the in-root link is recorded");
    let link_target =
        std::fs::read_link(dst_root.join("src/link.swift")).expect("symlink recreated");
    assert_eq!(
        link_target,
        Path::new("main.swift"),
        "recorded as a symlink"
    );
}

/// A4: `SymlinkPolicy::Record` copies symlinks as symlinks — an out-of-root
/// link is re-created verbatim, never followed and never materialized.
#[test]
fn a4_record_policy_never_follows_links() {
    // "Symlinks are never silently followed out of the worktree root."
    let src_root = scratch("record-src");
    let dst_root = scratch("record-dst");
    build_source(&src_root);
    let outside = scratch("outside").join("secret.txt");
    std::fs::write(&outside, b"outside").expect("outside file");
    symlink(&outside, src_root.join("escape.lnk")).expect("escape link");

    let stats = hbr_fs::copy_tree(
        &src_root,
        &dst_root,
        MaterializePolicy::Copy,
        &SymlinkPolicy::Record,
        &FileCopy::new(),
    )
    .expect("tree copies with recorded links");

    assert_eq!(
        stats.symlinks, 2,
        "in-root and escaping links both recorded"
    );
    let recreated = std::fs::read_link(dst_root.join("escape.lnk")).expect("escape link recorded");
    assert_eq!(recreated, outside, "link target recorded verbatim");
    assert!(
        !dst_root.join("escape-target.txt").exists(),
        "the escaping link was never followed"
    );
}

/// A4: `SymlinkPolicy::Reject` turns any symlink into a typed diagnostic
/// (`HBR-0013`) instead of following it.
#[test]
fn a4_reject_policy_refuses_links_with_typed_error() {
    let src_root = scratch("reject-src");
    let dst_root = scratch("reject-dst");
    build_source(&src_root);

    let error = hbr_fs::copy_tree(
        &src_root,
        &dst_root,
        MaterializePolicy::Copy,
        &SymlinkPolicy::Reject,
        &FileCopy::new(),
    )
    .expect_err("links are rejected");

    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0013");
    assert!(
        diagnostic.message().contains("link.swift"),
        "the diagnostic names the offending link: {}",
        diagnostic.message()
    );
}

/// A4: `SymlinkPolicy::FollowWithin` follows links that resolve inside the
/// root and refuses escaping links with the same typed diagnostic.
#[test]
fn a4_follow_within_follows_inside_and_refuses_outside() {
    let src_root = scratch("follow-src");
    let dst_root = scratch("follow-dst");
    build_source(&src_root);
    let outside = scratch("follow-outside").join("secret.txt");
    std::fs::write(&outside, b"outside").expect("outside file");
    symlink(&outside, src_root.join("escape.lnk")).expect("escape link");

    // The in-root link resolves to a file: FollowWithin materializes its
    // content under the link's own name — but the escaping link aborts the
    // copy with the typed diagnostic.
    let error = hbr_fs::copy_tree(
        &src_root,
        &dst_root,
        MaterializePolicy::Copy,
        &SymlinkPolicy::FollowWithin(src_root.clone()),
        &FileCopy::new(),
    )
    .expect_err("the escaping link aborts the copy");

    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0013");
    assert!(
        diagnostic.message().contains("escape.lnk"),
        "the diagnostic names the escaping link: {}",
        diagnostic.message()
    );
    assert!(
        !dst_root.join("escape.lnk").exists(),
        "no materialization of the escaping target"
    );
}

/// `FollowWithin` with only in-root links completes and materializes the
/// target content.
#[test]
fn follow_within_materializes_in_root_link_targets() {
    let src_root = scratch("follow-in-src");
    let dst_root = scratch("follow-in-dst");
    std::fs::create_dir_all(src_root.join("src")).expect("dir");
    std::fs::write(src_root.join("src/main.swift"), b"print(1)").expect("file");
    symlink("main.swift", src_root.join("src/link.swift")).expect("link");

    let stats = hbr_fs::copy_tree(
        &src_root,
        &dst_root,
        MaterializePolicy::Copy,
        &SymlinkPolicy::FollowWithin(src_root.clone()),
        &FileCopy::new(),
    )
    .expect("in-root links are followed");

    assert_eq!(stats.symlinks, 0, "the link was followed, not recorded");
    assert_eq!(
        std::fs::read(dst_root.join("src/link.swift")).expect("read"),
        b"print(1)",
        "the link's target content is materialized"
    );
}

/// The mirror-loop guard: a destination inside the source tree is a typed
/// error (`HBR-0015`), never an infinite recursion.
#[test]
fn destination_inside_source_is_a_typed_error() {
    let src_root = scratch("mirror-src");
    std::fs::write(src_root.join("a.txt"), b"a").expect("file");

    let error = hbr_fs::copy_tree(
        &src_root,
        &src_root.join("nested/copy"),
        MaterializePolicy::Copy,
        &SymlinkPolicy::Record,
        &FileCopy::new(),
    )
    .expect_err("destination inside the source tree");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0015");
}
