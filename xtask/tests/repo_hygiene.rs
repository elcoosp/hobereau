//! Repository-hygiene pins: the session contract the tree ships under.
//!
//! The delivery flow (`.gitignore`'s own contract block: "The session
//! delivery bundle: the PR body and the ship manifest are session
//! artifacts, never repo content (the ship.toml contract)") requires every
//! dirty file to be session content; a build-output directory swept into a
//! commit by a bare `git add` breaks the union check and ships binary
//! junk into every tree. The `fuzz` workspace builds into `fuzz/target`
//! (the root ignore covers only `/target`), so its artifacts must be
//! ignored explicitly — pinned RED-first over the session that committed
//! 79 of them.
//!
//! Git rides the sanctioned spawn seam (HM-07 A1): every process spawn in
//! this file goes through `hbr_exec::ToolDriver`'s `RealDriver`, never a
//! direct `std` process spawn.

use std::path::PathBuf;

use hbr_exec::{RealDriver, ToolDriver, ToolRequest};

/// The repository root (xtask sits one level below it).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives inside the repository")
        .to_path_buf()
}

/// Runs `git` in the repository through the [`RealDriver`] seam and
/// returns (exit, trimmed stdout).
fn git(args: &[&str]) -> (i32, String) {
    let request = ToolRequest {
        argv: std::iter::once("git".to_owned())
            .chain(args.iter().map(ToString::to_string))
            .collect(),
        env: std::env::vars().collect(),
        cwd: repo_root(),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: "repo-hygiene-pin".to_owned(),
    };
    let response = RealDriver::new()
        .run(&request)
        .expect("git runs through the spawn seam");
    (
        response.exit,
        String::from_utf8_lossy(&response.stdout).trim().to_owned(),
    )
}

// The tree ships build-artifact-free: the `fuzz` workspace's build output
// directory (`fuzz/target`) is gitignored and carries no tracked file, so
// a fuzz run can never dirty the session's union of dirty files again.
#[test]
fn the_fuzz_build_output_is_ignored_and_untracked() {
    // Ignored: a fresh `cargo fuzz` run leaves the tree clean.
    let (code, _stdout) = git(&["check-ignore", "-q", "fuzz/target/release"]);
    assert_eq!(
        code, 0,
        "fuzz/target is gitignored (the root ignore covers only /target)"
    );
    // Untracked: the artifacts an earlier session committed are gone.
    let (code, tracked) = git(&["ls-files", "fuzz/target"]);
    assert_eq!(code, 0, "git ls-files runs");
    assert!(
        tracked.is_empty(),
        "no build artifact is tracked under fuzz/target, found: {}",
        if tracked.is_empty() {
            String::new()
        } else {
            tracked.lines().count().to_string()
        }
    );
}
