//! Shared test fixture for the `hbr-sign` suites: the scratch worktree
//! root. (The Mach-O image fixtures live inline in the `hm78_pins`
//! suite, the hello-bundle fixtures in the `sign` suite — their only
//! users.)

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-sign-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}
