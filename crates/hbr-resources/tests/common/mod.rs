//! Shared T2 fixtures for the `hbr-resources` tests: deterministic fixture
//! bytes written under a scratch worktree — zero tool invocations (HM-72
//! A4: every native engine is in-process).

use std::path::{Path, PathBuf};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-resources-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Writes `bytes` to `path` creating parent directories.
pub fn write_file(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture dir");
    std::fs::write(path, bytes).expect("fixture written");
}
