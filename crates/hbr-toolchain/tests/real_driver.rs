//! HM-06 `RealDriver` tests, now backed by the hbr-exec seam (HM-07): the
//! call site (docs/ARCHITECTURE.md §5.4). These run real (non-Apple)
//! system tools that exist on every Linux CI runner.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_exec::{RealDriver, ToolDriver, ToolRequest};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-real-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn request(argv: &[&str], env: &BTreeMap<String, String>, cwd: &Path) -> ToolRequest {
    ToolRequest {
        argv: argv.iter().map(ToString::to_string).collect(),
        env: env.clone(),
        cwd: cwd.to_path_buf(),
        ..ToolRequest::default()
    }
}

#[test]
fn real_driver_spawns_with_exactly_the_request_env() {
    let cwd = scratch("env");
    let mut env = BTreeMap::new();
    env.insert("HBR_PROBE".to_string(), "hermetic".to_string());
    let driver = RealDriver::new();

    let response = driver
        .run(&request(
            &["/bin/sh", "-c", "printf %s \"$HBR_PROBE\""],
            &env,
            &cwd,
        ))
        .expect("sh runs");
    assert_eq!(response.exit, 0);
    assert_eq!(
        response.stdout, b"hermetic",
        "the child sees exactly the scrubbed env"
    );
    assert_eq!(response.stderr, Vec::<u8>::new());
}

#[test]
fn real_driver_captures_stderr_and_exit_status() {
    let cwd = scratch("exit");
    let env = hbr_exec::EnvPolicy::from_env(&BTreeMap::new(), &cwd).scrub();
    let driver = RealDriver::new();

    let response = driver
        .run(&request(
            &["/bin/sh", "-c", "echo out; echo err >&2; exit 3"],
            &env,
            &cwd,
        ))
        .expect("sh runs");
    assert_eq!(response.exit, 3, "exit status is captured verbatim");
    assert_eq!(response.stdout, b"out\n");
    assert_eq!(response.stderr, b"err\n");
}

#[test]
fn real_driver_maps_spawn_failure_to_the_registered_diagnostic() {
    let cwd = scratch("spawn");
    let env = BTreeMap::new();
    let driver = RealDriver::new();

    let error = driver
        .run(&request(
            &["/nonexistent/hbr-fake-tool", "--version"],
            &env,
            &cwd,
        ))
        .expect_err("spawning a missing binary fails");
    let diagnostic = error;
    // HM-07 moved the spawn seam (and its typed diagnostic) to hbr-exec:
    // a missing binary is `HBR-1006` exec_spawn, not the v1 toolchain
    // code `HBR-0306` (which now covers only toolchain-level probes).
    assert_eq!(diagnostic.code().to_string(), "HBR-1006");
    assert!(
        diagnostic
            .message()
            .contains("required tool failed to spawn"),
        "named condition: {:?}",
        diagnostic.message()
    );
    assert!(
        diagnostic.message().contains("hbr-fake-tool"),
        "the tool name is in the message: {:?}",
        diagnostic.message()
    );
}
