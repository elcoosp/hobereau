//! HM-58 acceptance pin (T2, the 24-module corpus's daemon half): a build
//! child that FAILS never leaves a warm fingerprint behind — the next
//! consult runs the real build again. Driven through the real `hobereaud`
//! binary over the real protocol (the HM-56 pin convention): the client
//! exchange runs twice over the same unchanged repo.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hbr_daemon::DaemonEnv;
use hbr_daemon::client::{self, BuildOutcome};
use hbr_daemon::proto::BuildRequest;

/// The bin target (the real `hobereaud`).
const HOBEREAUD: &str = "CARGO_BIN_EXE_hobereaud";

/// A scratch repo with a tracked `hobereau.toml` (the warm state's
/// tracked-file set) and a scratch socket dir beside it.
struct Scratch {
    socket_dir: PathBuf,
    repo: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.socket_dir);
        let _ = std::fs::remove_dir_all(&self.repo);
    }
}

fn scratch(label: &str) -> Scratch {
    let base =
        std::env::temp_dir().join(format!("hm58-failed-build-{label}-{}", std::process::id()));
    let socket_dir = base.join("sock");
    let repo = base.join("repo");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&socket_dir).expect("socket dir is creatable");
    std::fs::create_dir_all(&repo).expect("repo dir is creatable");
    std::fs::write(repo.join("hobereau.toml"), "name = \"hm58\"\n").expect("config");
    Scratch { socket_dir, repo }
}

/// Spawns the real daemon binary and waits for its socket to bind (the
/// HM-56 harness shape).
fn spawn_daemon(socket_dir: &Path) {
    let bin = std::env::var(HOBEREAUD).expect("the hobereaud bin is built");
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert(
        "HBR_DAEMON_SOCKET_DIR".to_owned(),
        socket_dir.display().to_string(),
    );
    let request = hbr_exec::ToolRequest {
        argv: vec![bin],
        env,
        cwd: std::env::temp_dir(),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: "hm58-failed-build-spawn".to_owned(),
    };
    let pid = hbr_exec::spawn_detached(&hbr_exec::RealDriver::new(), &request)
        .expect("the daemon spawns");
    let socket = socket_dir.join("daemon.sock");
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            let _ = pid;
            return;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    panic!("the daemon never bound its socket at {}", socket.display());
}

// HM-58 A1, quoted verbatim: "A no-change rebuild with a warm daemon
// performs zero stat calls on unchanged inputs when the watcher has
// delivered no events (syscall counter seam)."
//
// The failed-build half the 24-module corpus exposed: the warm fingerprint
// describes a build that actually produced its outputs, so a child that
// exits non-zero never records one — the unchanged second consult misses
// the fast path and runs the real build again (the pre-fix daemon recorded
// the fingerprint BEFORE the child ran, so a failed build was answered
// "up to date" forever after).
#[test]
fn a1_a_failed_build_never_records_the_warm_fingerprint() {
    let scratch = scratch("failed-build");
    spawn_daemon(&scratch.socket_dir);
    let env = DaemonEnv::default();
    let request = BuildRequest {
        // An argv the real `hobereau` binary refuses (clap usage exit):
        // the hosted child fails without touching the repo.
        argv_tail: vec!["--hm58-no-such-flag".to_owned()],
        env: BTreeMap::new(),
        cwd: scratch.repo.display().to_string(),
        timeout_secs: Some(60),
    };
    let daemon_bin = std::env::var(HOBEREAUD).expect("the hobereaud bin is built");

    // The first consult runs the real build child, which fails.
    let first = client::build_via_daemon(
        &scratch.socket_dir,
        &request,
        &env,
        Some(Path::new(&daemon_bin)),
        &mut |_line| {},
    );
    let first_exit = match &first {
        BuildOutcome::Daemon { exit, .. } => *exit,
        other => panic!("the first consult hosts the build: {other:?}"),
    };
    assert_ne!(first_exit, 0, "the refused argv fails the child");

    // The unchanged second consult: no fingerprint was recorded by the
    // failed build, so the fast path never answers up to date — the real
    // build runs again (and fails again, deterministically).
    let second = client::build_via_daemon(
        &scratch.socket_dir,
        &request,
        &env,
        Some(Path::new(&daemon_bin)),
        &mut |_line| {},
    );
    match &second {
        BuildOutcome::Daemon { exit, .. } => {
            assert_ne!(*exit, 0, "the real build runs again and fails");
        }
        BuildOutcome::UpToDate { fingerprint } => {
            panic!(
                "a failed build answered the next consult up to date (fingerprint {fingerprint})"
            );
        }
        BuildOutcome::Fallback { reason } => {
            panic!("the second consult stays on the daemon path: {reason}");
        }
    }

    client::stop(
        &scratch.socket_dir.join("daemon.sock"),
        &scratch.socket_dir,
        &env,
    )
    .expect("cleanup");
}
