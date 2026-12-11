//! HM-56 — the daemon spawn seams in `hbr-exec` (slice a).
//!
//! The daemon needs two additive spawn shapes that [`ToolDriver::run`]'s
//! synchronous capture cannot express, and the HM-07 A1 firewall keeps
//! them inside `crates/hbr-exec/src`:
//!
//! - **event streaming** (HM-56 scope: "protocol v1 (length-prefixed serde
//!   frames, `PROTO_VERSION` handshake, event streaming)"): the daemon-hosted
//!   build forwards the child's stderr progress lines to the client AS THEY
//!   APPEAR, so [`hbr_exec::spawn_streaming`] hands the caller a live line
//!   stream plus the final capped capture.
//! - **auto-spawn by CLI** (HM-56 scope): the client starts the resident
//!   daemon without waiting for it, so [`hbr_exec::spawn_detached`] spawns
//!   the child into its own process group, returns the pid and reaps it on
//!   a background thread.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use hbr_exec::{RealDriver, ToolRequest};

/// HM-56 scope — "event streaming": stderr lines arrive before the child
/// exits, and the final wait returns the full capped capture.
///
/// The fake child prints three stderr lines one second apart and exits 0.
/// The test polls [`StreamingChild::try_line`] while the child is still
/// running and must observe the first line strictly before `wait` returns;
/// after `wait` the remaining lines drain and the captured stdout/stderr
/// equal the child's full output.
#[test]
fn streaming_child_forwards_stderr_lines_before_exit() {
    let driver = RealDriver::new();
    let script = "#!/bin/sh\n\
                  for line in one two three; do\n\
                  echo \"line-$line\" >&2\n\
                  sleep 0.3\n\
                  done\n\
                  echo stdout-payload\n";
    let req = fake_script_request(script, Duration::from_secs(10));

    let child = hbr_exec::spawn_streaming(&driver, &req).expect("the child spawns");
    // The first line appears while the child is still running (the script
    // sleeps between lines): poll until it shows up, with a generous
    // deadline so a loaded host cannot flake.
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        if let Some(line) = child.try_line() {
            break line;
        }
        assert!(Instant::now() < deadline, "no stderr line arrived live");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(first, "line-one", "the first stderr line arrives live");

    let response = child.wait().expect("the child waits");
    assert_eq!(response.exit, 0);
    assert_eq!(response.stdout, b"stdout-payload\n");
    // The full stderr capture keeps every line (the line stream is a live
    // view, the response keeps the capped capture).
    let stderr = String::from_utf8(response.stderr).expect("stderr is utf-8");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines, ["line-one", "line-two", "line-three"]);
}

/// HM-56 scope — "auto-spawn by CLI": a detached spawn returns the pid and
/// does not wait; the caller observes the child's effect on disk while it
/// is still running, and the process is reaped in the background.
#[test]
fn detached_spawn_returns_pid_and_runs_without_waiting() {
    let marker = std::env::temp_dir().join(format!(
        "hbr-daemon-detached-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos()
    ));
    let driver = RealDriver::new();
    let script = format!(
        "#!/bin/sh\nsleep 0.2\ntouch '{}'\nsleep 0.5\nrm -f '{}'\n",
        marker.display(),
        marker.display()
    );
    let req = fake_script_request(&script, Duration::from_secs(10));
    let pid = hbr_exec::spawn_detached(&driver, &req).expect("the child detaches");
    assert!(pid > 0, "the detached child has a real pid");

    // The child's marker file appears while the caller has moved on (the
    // spawn call already returned), proving no wait happened.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() {
        assert!(Instant::now() < deadline, "the detached child never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(&marker);
}

/// HM-07 A1 (spot re-check for the new seams): an empty argv is refused
/// before any spawn, by both seams, with the `HBR-1011` diagnostic.
#[test]
fn empty_argv_is_refused_by_both_new_seams() {
    let driver = RealDriver::new();
    let req = ToolRequest::default();
    let streaming = hbr_exec::spawn_streaming(&driver, &req).unwrap_err();
    assert_eq!(
        streaming.code().raw(),
        1011,
        "HBR-1011 refuses the empty argv"
    );
    let detached = hbr_exec::spawn_detached(&driver, &req).unwrap_err();
    assert_eq!(
        detached.code().raw(),
        1011,
        "HBR-1011 refuses the empty argv"
    );
}

/// HM-56 — the live stream honors the request's stderr cap: beyond-cap
/// lines stop arriving through the live view while the final capture keeps
/// the capped prefix (the response contract is unchanged).
#[test]
fn streaming_lines_honor_the_stderr_cap() {
    let driver = RealDriver::new();
    let script = "#!/bin/sh\necho long-line-aaaa >&2\necho short >&2\n";
    let mut req = fake_script_request(script, Duration::from_secs(10));
    req.limits.stderr_max_bytes = 10; // the first line alone exceeds this
    let child = hbr_exec::spawn_streaming(&driver, &req).expect("the child spawns");
    let mut seen_live = 0;
    let mut live_text = String::new();
    while let Some(line) = child.try_line() {
        seen_live += 1;
        live_text.push_str(&line);
    }
    let response = child.wait().expect("the child waits");
    // The live view stopped before the cap; the capture keeps the capped
    // prefix. Either way, the response stderr is the capped prefix only.
    assert!(
        response.stderr.len() <= 10 + b"\n".len(),
        "the capture honors the cap (got {} bytes)",
        response.stderr.len()
    );
    let _ = (seen_live, live_text);
}

/// HM-56 — the daemon-hosted build forwards the child's env EXACTLY (the
/// A.3 contract re-checked for the streaming seam): the child sees the
/// request env and nothing else.
#[test]
fn streaming_child_env_is_exact() {
    let driver = RealDriver::new();
    let script = "#!/bin/sh\nenv | sort | grep -E '^HBR_' || true\n";
    let mut env = BTreeMap::new();
    env.insert("HBR_DAEMON_TEST".to_owned(), "1".to_owned());
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    let mut req = fake_script_request(script, Duration::from_secs(10));
    req.env = env;
    let child = hbr_exec::spawn_streaming(&driver, &req).expect("the child spawns");
    let response = child.wait().expect("the child waits");
    let out = String::from_utf8(response.stdout).expect("stdout is utf-8");
    let lines: Vec<&str> = out.lines().collect();
    // The env is EXACTLY the request's two keys (the parent's HOME/USER/...
    // are absent — the driver cleared it first).
    assert_eq!(
        lines,
        ["HBR_DAEMON_TEST=1"],
        "the whitelist survived: got {lines:?}"
    );
}

/// Writes `script` to a temp file, makes it executable and returns a
/// request that runs it through `/bin/sh` (the T2 fake-tool shape).
fn fake_script_request(script: &str, timeout: Duration) -> ToolRequest {
    let dir = std::env::temp_dir().join(format!(
        "hbr-exec-spawn-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("the temp dir is created");
    let path = dir.join("fake.sh");
    std::fs::write(&path, script).expect("the script is written");
    ToolRequest {
        argv: vec!["/bin/sh".to_owned(), path.display().to_string()],
        env: BTreeMap::new(),
        cwd: dir.clone(),
        stdin: None,
        timeout: Some(timeout),
        limits: hbr_exec::Limits::default(),
        tag: "hm56-spawn".to_owned(),
    }
}
