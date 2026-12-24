//! HM-79's Deliverable noun, pinned end to end: "Example:
//! `examples/redaction_demo.rs` (runnable demo of the capability; uses
//! fakes on Linux)."
//!
//! The pin is exercised over the REAL interface — the compiled example
//! binary itself, spawned through the repository's one sanctioned spawn
//! seam (`hbr_exec::RealDriver`, HM-07 A1) exactly as `cargo run -p
//! hbr-model --example redaction_demo` runs it, with the whole-run
//! budget carried by the seam's own timeout (`HBR-1007`), never an
//! unbounded wait. The gate's compile phase builds every example before
//! the run phase starts, so the binary exists here. (A nested `cargo
//! run` was tried first and is deliberately NOT used: it re-resolves
//! feature variants under the gate's lock and can expire the budget
//! recompiling, which is a gate artifact, not the pin.)
//!
//! The first version of the demo held the capture sink's `MutexGuard`
//! binding from its first read across the second `sink.emit(audit)`
//! call, and `Capture::emit` re-locks the same `std::sync::Mutex` from
//! the same thread — a self-deadlock (an owned guard drops at scope
//! end; NLL never shortens a `Drop` type's life). Every run of the demo
//! hung in `futex_wait` after its "signing credential keys on" line, so
//! the "runnable demo" had never once completed. This pin bounds the
//! run: completion inside the seam's whole-run budget with the demo's
//! final line printed, or the pin fails naming the hang.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hbr_exec::{RealDriver, ToolDriver as _, ToolRequest};

/// HM-79's Deliverables cell, quoted verbatim: the noun this test pins.
const DELIVERABLE_LINE: &str = "Example: `examples/redaction_demo.rs` \
(runnable demo of the capability; uses fakes on Linux).";

/// The demo's final line — printed only when the audit record was
/// emitted and read back, the exact statement sequence the first
/// version deadlocked inside.
const FINAL_LINE: &str = "done: no value ever reached a sink, a render or an audit line";

/// The whole-run budget for the demo. Warm the demo exits in
/// milliseconds; the bound exists so the hang the repair removed is a
/// one-look failure, never a gate stall.
const RUN_BUDGET: Duration = Duration::from_secs(60);

fn repo_root() -> PathBuf {
    // This test lives at `xtask/tests/`, so the workspace root is the
    // crate manifest's parent directory.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("xtask lives inside the workspace")
}

fn demo_binary() -> PathBuf {
    let mut target = match std::env::var("CARGO_TARGET_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => repo_root().join("target"),
    };
    target
        .join("debug")
        .join("examples")
        .join(concat!("redaction", "_demo"))
}

#[test]
fn hm79_the_redaction_demo_runs_to_completion() {
    println!("deliverable: {DELIVERABLE_LINE}");
    let binary = demo_binary();
    assert!(
        binary.is_file(),
        "the demo binary is built (the gate compiles examples before the \
         run phase): {}",
        binary.display()
    );
    // The driver never inherits the parent environment (§5.4); the demo
    // needs nothing beyond the default temp dir, but PATH/HOME keep the
    // run identical to a session's spot-run environment.
    let mut env = BTreeMap::new();
    if let Ok(path) = std::env::var("PATH") {
        env.insert(String::from("PATH"), path);
    }
    if let Ok(home) = std::env::var("HOME") {
        env.insert(String::from("HOME"), home);
    }
    let request = ToolRequest::new(
        &[binary.to_string_lossy().as_ref()],
        repo_root(),
        "hm79-redaction-demo-pin",
    )
    .with_env(env)
    .with_timeout(RUN_BUDGET);
    let response = RealDriver::new()
        .run(&request)
        .expect("the sanctioned seam runs the demo (an HBR-1007 timeout here is the hang)");
    let stdout = String::from_utf8_lossy(&response.stdout).into_owned();
    assert!(
        response.exit == 0,
        "the demo exits 0 (the runnable-demo pin): exit {}, stderr: {}",
        response.exit,
        String::from_utf8_lossy(&response.stderr)
    );
    assert!(
        stdout.contains(FINAL_LINE),
        "the demo prints its final line (the audit record was emitted and \
         read back): stdout was\n{stdout}"
    );
}
