//! HM-56 acceptance pins (`milestones/HM-56.md`), quoted verbatim in the
//! comments above each test (A.12: every pin quoted above its test). The
//! daemon-level pins run the REAL `hobereaud` binary over a REAL unix
//! socket; the A1 byte-identical build pins ride the real `hobereau`
//! binary in `crates/hbr-cli/tests/hm56_pins.rs`.
//!
//! Plan pins exercised here:
//! - A2: "The socket directory is mode 0700 and connections from other
//!   users are refused."
//! - A3: "Idle exit and daemon stop leave no stale socket or lock."
//! - A4: "A protocol version mismatch restarts the daemon transparently."

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hbr_daemon::client::{self, BuildOutcome};
use hbr_daemon::proto::BuildRequest;
use hbr_daemon::{DaemonEnv, PROTO_VERSION};
use hbr_exec::ToolDriver;

/// The bin target (the real `hobereaud`).
const HOBEREAUD: &str = "CARGO_BIN_EXE_hobereaud";

/// Spawns the real daemon binary with `extra` env knobs and waits for its
/// socket to bind. Returns (socket dir, the child's spawn... detached).
fn spawn_daemon(socket_dir: &Path, extra: &[(&str, &str)]) {
    let bin = std::env::var(HOBEREAUD).expect("the hobereaud bin is built");
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert(
        "HBR_DAEMON_SOCKET_DIR".to_owned(),
        socket_dir.display().to_string(),
    );
    for (key, value) in extra {
        env.insert((*key).to_owned(), (*value).to_owned());
    }
    let request = hbr_exec::ToolRequest {
        argv: vec![bin],
        env,
        cwd: std::env::temp_dir(),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: "hm56-daemon-spawn".to_owned(),
    };
    let pid = hbr_exec::spawn_detached(&hbr_exec::RealDriver::new(), &request)
        .expect("the daemon spawns");
    let socket = socket_dir.join("daemon.sock");
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            return;
        }
        let _ = pid;
        std::thread::sleep(Duration::from_millis(40));
    }
    panic!("the daemon never bound its socket at {}", socket.display());
}

/// A scratch socket dir.
fn scratch_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hbr-daemon-{label}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// HM-56 A2: "The socket directory is mode 0700 and connections from
/// other users are refused."
///
/// The dir mode is asserted over the REAL daemon's runtime dir (the
/// spawned binary created it). The peer-refusal half is pinned at T2 by
/// the decision path over real kernel credentials
/// (`runtime.rs::peer_check_refuses_foreign_uid`); the cross-uid end-to-end
/// case needs two uid accounts (T4, macOS/Linux CI).
#[test]
fn a2_socket_dir_is_0700() {
    let dir = scratch_dir("a2");
    spawn_daemon(&dir, &[("HBR_DAEMON_IDLE_SECS", "120")]);
    let mode = std::fs::metadata(&dir)
        .expect("the runtime dir exists")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700, "the runtime dir is 0700");
    // The client completes a status round trip over the real socket.
    let env = DaemonEnv::default();
    let reply =
        client::status(&dir.join("daemon.sock"), &dir, &env).expect("the status round trip");
    assert_eq!(
        reply["daemon-status-v1"]["proto_version"], PROTO_VERSION,
        "the daemon speaks protocol v1"
    );
    client::stop(&dir.join("daemon.sock"), &dir, &env).expect("the daemon stops");
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-56 A3: "Idle exit and daemon stop leave no stale socket or lock."
///
/// The stop half: `daemon stop` removes the socket and the lock files.
/// The idle half: a daemon with a one-second idle budget exits and cleans
/// up without any client action.
#[test]
fn a3_stop_and_idle_leave_no_stale_socket_or_lock() {
    // The stop half.
    let dir = scratch_dir("a3-stop");
    spawn_daemon(&dir, &[("HBR_DAEMON_IDLE_SECS", "600")]);
    let env = DaemonEnv::default();
    client::stop(&dir.join("daemon.sock"), &dir, &env).expect("the daemon stops");
    // Both files go away as the daemon winds down; wait for the pair so
    // the assertion cannot race the two unlinks.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && (dir.join("daemon.sock").exists() || dir.join("lock").exists())
    {
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(
        !dir.join("daemon.sock").exists(),
        "no stale socket after stop"
    );
    assert!(!dir.join("lock").exists(), "no stale lock after stop");

    // The idle half.
    let dir = scratch_dir("a3-idle");
    spawn_daemon(&dir, &[("HBR_DAEMON_IDLE_SECS", "1")]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && dir.join("daemon.sock").exists() {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !dir.join("daemon.sock").exists(),
        "no stale socket after idle exit"
    );
    assert!(!dir.join("lock").exists(), "no stale lock after idle exit");
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-56 A4: "A protocol version mismatch restarts the daemon
/// transparently."
///
/// A stale daemon (protocol 0, the public `HBR_DAEMON_PROTOCOL_VERSION`
/// knob an operator pins a rollback with) is served a build consult: the
/// client stops it, respawns a fresh daemon and completes the exchange
/// through the daemon — the outcome is `Daemon`, never a fallback.
#[test]
fn a4_version_mismatch_restarts_transparently() {
    let dir = scratch_dir("a4");
    spawn_daemon(&dir, &[("HBR_DAEMON_PROTOCOL_VERSION", "0")]);
    let env = DaemonEnv::default();
    let request = BuildRequest {
        argv_tail: vec!["--version".to_owned()],
        env: BTreeMap::new(),
        cwd: std::env::temp_dir().display().to_string(),
        timeout_secs: Some(60),
    };
    let daemon_bin = std::env::var(HOBEREAUD).expect("the hobereaud bin is built");
    let outcome = client::build_via_daemon(
        &dir,
        &request,
        &env,
        Some(Path::new(&daemon_bin)),
        &mut |_line| {},
    );
    match outcome {
        BuildOutcome::Daemon { .. } | BuildOutcome::UpToDate { .. } => {
            // The restart proof is the completed daemon exchange itself:
            // the stale daemon was stopped, a fresh one respawned and the
            // build ran THERE (asserted via `builds_hosted` below). The
            // child's exit code depends on whether the workspace built
            // the `hobereau` sibling (the full workspace run) or this
            // crate tested alone — where the child refuses honestly with
            // `HBR-1806` through the Output stream. HM-58: an `UpToDate`
            // arm cannot fire on a cold daemon's first consult (no
            // fingerprint recorded yet); if it ever did, the daemon still
            // answered, so the restart proof holds either way.
        }
        BuildOutcome::Fallback { reason } => {
            panic!("the A4 restart fell back in-process: {reason}");
        }
    }
    // The surviving daemon speaks protocol v1 and hosted the build.
    let reply =
        client::status(&dir.join("daemon.sock"), &dir, &env).expect("the fresh daemon answers");
    assert_eq!(reply["daemon-status-v1"]["proto_version"], PROTO_VERSION);
    assert_eq!(
        reply["daemon-status-v1"]["builds_hosted"], 1,
        "the restart hosted the build in the fresh daemon"
    );
    client::stop(&dir.join("daemon.sock"), &dir, &env).expect("cleanup");
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-56 scope: "single-instance lock" — a second `hobereaud` over the
/// same runtime dir exits non-zero with the typed `HBR-1802` refusal
/// while the first daemon holds the flock.
#[test]
fn second_instance_refuses_on_the_lock() {
    let dir = scratch_dir("lock");
    spawn_daemon(&dir, &[("HBR_DAEMON_IDLE_SECS", "120")]);
    let bin = std::env::var(HOBEREAUD).expect("the hobereaud bin is built");
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert(
        "HBR_DAEMON_SOCKET_DIR".to_owned(),
        dir.display().to_string(),
    );
    let request = hbr_exec::ToolRequest {
        argv: vec![bin],
        env,
        cwd: std::env::temp_dir(),
        stdin: None,
        timeout: Some(Duration::from_secs(30)),
        limits: hbr_exec::Limits::default(),
        tag: "hm56-second-instance".to_owned(),
    };
    let second = hbr_exec::RealDriver::new()
        .run(&request)
        .expect("the second instance runs and exits");
    assert_ne!(second.exit, 0, "the second instance refuses");
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        stderr.contains("HBR-1802") || stderr.contains("single-instance lock"),
        "the refusal names the lock: {stderr:?}"
    );
    // The first daemon still serves.
    let env = DaemonEnv::default();
    client::status(&dir.join("daemon.sock"), &dir, &env).expect("the first daemon serves");
    client::stop(&dir.join("daemon.sock"), &dir, &env).expect("cleanup");
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-56 scope: "daemon status|stop|logs" — the log ring answers a logs
/// request with the daemon's own lifecycle lines.
#[test]
fn logs_serve_the_lifecycle_lines() {
    let dir = scratch_dir("logs");
    spawn_daemon(&dir, &[("HBR_DAEMON_IDLE_SECS", "120")]);
    let env = DaemonEnv::default();
    client::status(&dir.join("daemon.sock"), &dir, &env).expect("status works");
    let lines = client::logs(&dir.join("daemon.sock"), &dir, &env, 10).expect("the logs reply");
    assert!(
        lines.iter().any(|line| line.contains("serving on")),
        "the lifecycle lines are in the ring: {lines:?}"
    );
    client::stop(&dir.join("daemon.sock"), &dir, &env).expect("cleanup");
    let _ = std::fs::remove_dir_all(&dir);
}
