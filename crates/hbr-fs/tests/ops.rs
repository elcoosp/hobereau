//! HM-02 atomic write and sorted-walk contract tests.
//!
//! These pin the remaining §12 HM-02 surface: "`PathToken`, `StatCache`, atomic
//! write (temp+rename), reflink probe (`cp -c`) with copy fallback, sorted
//! walk", under the §5.1 rule that "all directory iteration is sorted
//! (`walkdir` + `sort_by`) before use".

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fs::{PathToken, walk_sorted, write_atomic};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("hbr-fs-ops-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

#[test]
fn write_atomic_lands_content_and_leaves_no_temp_files() {
    let root = scratch("atomic");
    let target = root.join("out.bin");
    write_atomic(&target, b"first").expect("first write");
    assert_eq!(std::fs::read(&target).expect("read"), b"first");

    // A second atomic write replaces the file via rename, atomically.
    write_atomic(&target, b"second generation").expect("second write");
    assert_eq!(std::fs::read(&target).expect("read"), b"second generation");

    let leftovers: Vec<String> = std::fs::read_dir(&root)
        .expect("dir read")
        .filter_map(std::result::Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        leftovers,
        vec!["out.bin".to_owned()],
        "no temp files remain"
    );
}

#[test]
fn write_atomic_failure_is_an_hbr_0006_diagnostic() {
    let root = scratch("atomic-fail");
    // Parent "directory" is actually a file: temp creation must fail.
    let blocker = root.join("blocker");
    std::fs::write(&blocker, b"not a directory").expect("blocker written");
    let target = blocker.join("child.bin");

    let error = write_atomic(&target, b"data").expect_err("write must fail");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0006");
}

#[test]
fn walk_sorted_returns_every_entry_in_lexicographic_order() {
    let root = scratch("walk");
    std::fs::create_dir_all(root.join("a")).expect("dir a");
    std::fs::write(root.join("a/x.txt"), b"x").expect("x");
    std::fs::write(root.join("a/z.txt"), b"z").expect("z");
    std::fs::write(root.join("b.txt"), b"b").expect("b");
    std::fs::write(root.join("9.txt"), b"9").expect("9");
    std::fs::write(root.join("10.txt"), b"10").expect("10");

    let first = walk_sorted(&root).expect("walk succeeds");
    let tokens: Vec<&str> = first.iter().map(PathToken::as_str).collect();
    assert_eq!(
        tokens,
        vec!["10.txt", "9.txt", "a", "a/x.txt", "a/z.txt", "b.txt",],
        "all entries (dirs included), lexicographically sorted, root excluded"
    );

    let second = walk_sorted(&root).expect("walk is repeatable");
    assert_eq!(first, second, "two walks produce identical order");
}

#[test]
fn walk_sorted_of_empty_dir_is_empty() {
    let root = scratch("walk-empty");
    assert!(
        walk_sorted(&root).expect("walk succeeds").is_empty(),
        "empty dir walks to nothing"
    );
}

#[test]
fn walk_sorted_missing_root_is_an_hbr_0007_diagnostic() {
    let root = scratch("walk-missing");
    let ghost = root.join("ghost-dir");
    let error = walk_sorted(&ghost).expect_err("missing root");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0007");
}
