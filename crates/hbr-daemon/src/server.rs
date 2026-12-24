//! The serve loop (`hobereaud`): bind the 0700 runtime dir, hold the
//! single-instance flock, accept connections one at a time, speak protocol
//! v1 (handshake → dispatch), host builds through the `hbr-exec` streaming
//! spawn seam, exit idle or on `Stop`, and leave no stale socket or lock.

use std::collections::BTreeMap;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hbr_diag::Diagnostic;
use hbr_exec::{RealDriver, ToolRequest, spawn_streaming};

use crate::env::DaemonEnv;
use crate::error::DaemonError;
use crate::fingerprint::{EnvWhitelist, FastPathVerdict};
use crate::proto::{BuildRequest, ClientFrame, ServerFrame};
use crate::runtime::{InstanceLock, check_peer, clean_exit_files, owner_uid, prepare_runtime_dir};
use crate::state::{ProbeOutcome, StateMap};

/// The serve loop's configuration (resolved from [`DaemonEnv`] by the
/// caller; the `hobereaud` binary and the CLI's serve hook both build it
/// through [`DaemonConfig::from_env`]).
#[derive(Clone, Debug)]
pub struct DaemonConfig {
    /// The runtime directory base (the socket dir).
    pub socket_dir: PathBuf,
    /// The idle-exit budget (A3).
    pub idle: Duration,
    /// The protocol version this daemon speaks (A4's restart dance reads
    /// it from `Welcome`).
    pub protocol_version: u16,
    /// The warm-state compaction cap in bytes.
    pub memory_cap_bytes: u64,
}

impl DaemonConfig {
    /// Resolves the config from the env knobs for the repo root `root`.
    #[must_use]
    pub fn from_env(env: &DaemonEnv, root: &Path) -> Self {
        DaemonConfig {
            socket_dir: env.socket_dir_for(root),
            idle: Duration::from_secs(env.idle_secs),
            protocol_version: env.protocol_version,
            memory_cap_bytes: env.memory_cap_bytes,
        }
    }
}

/// The served-build counters (the status document's evidence that a build
/// really ran in the daemon).
#[derive(Default)]
pub struct BuildCounters {
    /// Builds hosted since process start.
    pub hosted: u64,
    /// Hosted builds whose child exited 0.
    pub ok: u64,
    /// The last hosted build's exit code (`None` before the first).
    pub last_exit: Option<i32>,
}

/// The daemon's log ring (the `daemon logs` reply source).
#[derive(Default)]
pub struct LogRing {
    lines: std::collections::VecDeque<String>,
    cap: usize,
}

impl LogRing {
    fn new() -> Self {
        LogRing {
            lines: std::collections::VecDeque::new(),
            cap: 512,
        }
    }

    fn push(&mut self, line: String) {
        if self.lines.len() == self.cap {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    fn tail(&self, tail: usize) -> Vec<String> {
        let start = self.lines.len().saturating_sub(tail);
        self.lines.iter().skip(start).cloned().collect()
    }
}

/// The daemon's shared runtime state (counters, state map, log ring) —
/// single-connection dispatch means the mutexes are uncontended.
pub struct DaemonShared {
    /// Serve start (uptime display only; never a cache input).
    pub started: Instant,
    /// Build counters.
    pub counters: Mutex<BuildCounters>,
    /// The warm state map (cap-compacted).
    pub state: Mutex<StateMap>,
    /// The log ring.
    pub logs: Mutex<LogRing>,
    /// The env knobs the daemon was started with (the probe cache keys on
    /// the client's `DEVELOPER_DIR`).
    pub env: DaemonEnv,
}

impl DaemonShared {
    fn new(env: DaemonEnv, cap_bytes: u64) -> Self {
        DaemonShared {
            started: Instant::now(),
            counters: Mutex::new(BuildCounters::default()),
            state: Mutex::new(StateMap::new(cap_bytes)),
            logs: Mutex::new(LogRing::new()),
            env,
        }
    }
}

/// Runs the serve loop to completion. Exits when the idle budget fires
/// (A3) or a `Stop` frame arrives (A3); both paths clean the socket and
/// lock files before returning.
///
/// # Errors
///
/// [`DaemonError::LockHeld`] when another daemon owns the runtime dir;
/// [`DaemonError::RuntimeDir`] when the dir is unusable; [`DaemonError::Io`]
/// on unexpected socket failures.
///
/// # Panics
///
/// Only when a daemon's own mutex is poisoned by a panicking dispatch
/// thread — the loop is single-threaded, so this is unreachable outside a
/// bug in the dispatch code itself.
pub fn serve(env: DaemonEnv, config: &DaemonConfig) -> Result<i32, DaemonError> {
    let runtime = prepare_runtime_dir(&config.socket_dir)?;
    // Single instance first: the lock is the authority, not the socket
    // file (a crashed daemon leaves both, the lock is what stays held).
    let lock = InstanceLock::acquire(&runtime.lock_path)?;
    // With the lock held, any existing socket is stale — remove it so the
    // bind succeeds (A3's cleanup is also the crash-recovery path).
    let _ = std::fs::remove_file(&runtime.socket_path);
    let listener = UnixListener::bind(&runtime.socket_path)?;
    let shared = Arc::new(DaemonShared::new(env, config.memory_cap_bytes));
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "hobereaud serving on {} (pid {})",
            runtime.socket_path.display(),
            std::process::id()
        ));
    let result = accept_loop(&listener, &shared, config);
    // A3: idle exit and stop leave no stale socket or lock.
    let (removed_socket, removed_lock) = clean_exit_files(&runtime)?;
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "hobereaud exiting (socket removed: {removed_socket}, lock removed: {removed_lock})"
        ));
    drop(lock);
    result
}

/// The accept loop: non-blocking poll with the idle deadline, one
/// connection fully handled at a time.
fn accept_loop(
    listener: &UnixListener,
    shared: &Arc<DaemonShared>,
    config: &DaemonConfig,
) -> Result<i32, DaemonError> {
    listener.set_nonblocking(true)?;
    let idle = config.idle;
    let mut last_activity = Instant::now();
    loop {
        if last_activity.elapsed() >= idle {
            shared
                .logs
                .lock()
                .expect("the log mutex holds")
                .push("idle budget fired; exiting".to_owned());
            return Ok(0);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                // BSD/macOS hands the accepted socket the listener's
                // O_NONBLOCK; the connection handler is a blocking
                // request/response loop (the read timeout bounds it), so
                // clear the flag — Linux never sets it on accept.
                stream.set_nonblocking(false)?;
                last_activity = Instant::now();
                let outcome = handle_connection(stream, shared, config, &mut last_activity);
                if outcome.wants_exit {
                    return Ok(0);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// What one connection decided (exit or keep serving).
struct ConnectionOutcome {
    wants_exit: bool,
}

/// Handles one connection end to end: peer check, handshake, dispatch
/// until the peer hangs up or sends `Stop`.
fn handle_connection(
    stream: UnixStream,
    shared: &Arc<DaemonShared>,
    config: &DaemonConfig,
    last_activity: &mut Instant,
) -> ConnectionOutcome {
    // A2: every connection's kernel credentials are checked; a foreign
    // peer is refused and the connection dropped without a reply.
    if let Err(error) = check_peer(&stream, owner_uid()) {
        shared
            .logs
            .lock()
            .expect("the log mutex holds")
            .push(format!("peer refused: {error}"));
        return ConnectionOutcome { wants_exit: false };
    }
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(error) => {
            shared
                .logs
                .lock()
                .expect("the log mutex holds")
                .push(format!("socket clone failed: {error}"));
            return ConnectionOutcome { wants_exit: false };
        }
    };
    // The read side bounds each frame read so a silent client cannot pin
    // the daemon past the idle budget forever.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let mut reader = stream;
    let mut scratch = Vec::new();
    // Handshake: the first frame must be Hello.
    let first: ClientFrame = match crate::proto::read_frame_as(&mut reader, &mut scratch) {
        Ok(frame) => frame,
        Err(error) => {
            let _ = write_frame_quiet(&mut writer, &refusal_frame(&error));
            return ConnectionOutcome { wants_exit: false };
        }
    };
    let ClientFrame::Hello {
        version: client_version,
    } = first
    else {
        let error = DaemonError::FrameInvalid {
            detail: "the first frame must be the hello handshake".to_owned(),
        };
        let _ = write_frame_quiet(&mut writer, &refusal_frame(&error));
        return ConnectionOutcome { wants_exit: false };
    };
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "handshake: client protocol {client_version}, server protocol {}",
            config.protocol_version
        ));
    if write_frame_quiet(
        &mut writer,
        &ServerFrame::Welcome {
            version: config.protocol_version,
            pid: std::process::id(),
        },
    )
    .is_err()
    {
        return ConnectionOutcome { wants_exit: false };
    }
    // The dispatch loop.
    dispatch_loop(
        &mut reader,
        &mut writer,
        &mut scratch,
        shared,
        config,
        last_activity,
    )
}

/// The frame dispatch loop: read → answer until the peer hangs up or
/// sends `Stop`.
fn dispatch_loop(
    reader: &mut UnixStream,
    writer: &mut UnixStream,
    scratch: &mut Vec<u8>,
    shared: &Arc<DaemonShared>,
    config: &DaemonConfig,
    last_activity: &mut Instant,
) -> ConnectionOutcome {
    loop {
        *last_activity = Instant::now();
        let frame: ClientFrame = match crate::proto::read_frame_as(reader, scratch) {
            Ok(frame) => frame,
            Err(_) => {
                // A read timeout or a hung-up peer ends the connection.
                return ConnectionOutcome { wants_exit: false };
            }
        };
        match frame {
            ClientFrame::Hello { .. } => {
                let error = DaemonError::FrameInvalid {
                    detail: "the handshake frame is only valid as the first frame".to_owned(),
                };
                let _ = write_frame_quiet(writer, &refusal_frame(&error));
            }
            ClientFrame::Status => {
                let reply = status_document(shared, config);
                if write_frame_quiet(writer, &ServerFrame::StatusReply { reply }).is_err() {
                    return ConnectionOutcome { wants_exit: false };
                }
            }
            ClientFrame::Logs { tail } => {
                let lines = shared.logs.lock().expect("the log mutex holds").tail(tail);
                if write_frame_quiet(writer, &ServerFrame::LogsReply { lines }).is_err() {
                    return ConnectionOutcome { wants_exit: false };
                }
            }
            ClientFrame::Build { request } => {
                let done = host_build(&request, shared, writer);
                if write_frame_quiet(writer, &done).is_err() {
                    return ConnectionOutcome { wants_exit: false };
                }
            }
            ClientFrame::Stop => {
                shared
                    .logs
                    .lock()
                    .expect("the log mutex holds")
                    .push("stop requested".to_owned());
                let _ = write_frame_quiet(
                    writer,
                    &ServerFrame::Stopped {
                        removed_socket: true,
                        removed_lock: true,
                    },
                );
                return ConnectionOutcome { wants_exit: true };
            }
        }
        if scratch.capacity() > 4 * 1024 * 1024 {
            scratch.clear();
            scratch.shrink_to(4 * 1024 * 1024);
        }
    }
}

/// Builds the `daemon-status-v1` document (A1's evidence: the counters
/// prove the build ran in the daemon).
fn status_document(shared: &DaemonShared, config: &DaemonConfig) -> serde_json::Value {
    let counters = shared.counters.lock().expect("the counter mutex holds");
    let repos = shared
        .state
        .lock()
        .expect("the state mutex holds")
        .summary();
    serde_json::json!({
        "daemon-status-v1": {
            "proto_version": config.protocol_version,
            "pid": std::process::id(),
            "uptime_ms": u64::try_from(shared.started.elapsed().as_millis())
                .unwrap_or(u64::MAX),
            "builds_hosted": counters.hosted,
            "builds_ok": counters.ok,
            "last_build_exit": counters.last_exit,
            "repos": repos,
            "cap_bytes": config.memory_cap_bytes,
        }
    })
}

/// HM-58 A1: the warm fast-path consult. Returns the `UpToDate` frame on a
/// hit (zero stat calls, zero build child), or `None` on a miss, a cold
/// entry (no warm state yet) or the `HBR_NO_FAST_PATH` paranoid bypass.
fn consult_fast_path(
    root: &Path,
    request: &BuildRequest,
    shared: &DaemonShared,
) -> Option<ServerFrame> {
    if shared.env.no_fast_path {
        return None;
    }
    let env_whitelist = EnvWhitelist::default_build();
    let verdict = {
        let mut map = shared.state.lock().expect("the state mutex holds");
        map.entry_warm(root)
            .map(|entry| entry.fast_path(&env_whitelist, &request.env))
    };
    let FastPathVerdict::UpToDate { fingerprint } = verdict? else {
        return None;
    };
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "build host: up-to-date fast path hit (fingerprint={})",
            fingerprint.to_hex()
        ));
    Some(ServerFrame::UpToDate {
        fingerprint: fingerprint.to_hex(),
    })
}

/// HM-58 A1: records the post-build fingerprint so the next no-change
/// consult hits. Runs only after the build child exited 0 (a failed build
/// never leaves a warm fingerprint behind). A no-op under the
/// `HBR_NO_FAST_PATH` paranoid bypass (a stale entry is never trusted).
fn record_post_build_fingerprint(root: &Path, request: &BuildRequest, shared: &DaemonShared) {
    if shared.env.no_fast_path {
        return;
    }
    let env_whitelist = EnvWhitelist::default_build();
    let mut map = shared.state.lock().expect("the state mutex holds");
    if let Some(entry) = map.entry_warm(root) {
        let _ = entry.fast_path(&env_whitelist, &request.env);
    }
}

/// Hosts one build: re-validates the warm state for the request's cwd,
/// spawns the build child through the streaming spawn seam, forwards its
/// stderr lines live as `Output` frames (the protocol v1 event stream) and
/// returns the `BuildDone` frame with the child's verbatim stdout (A1's
/// byte-identical contract).
fn host_build(
    request: &BuildRequest,
    shared: &DaemonShared,
    writer: &mut UnixStream,
) -> ServerFrame {
    let started = Instant::now();
    {
        let mut counters = shared.counters.lock().expect("the counter mutex holds");
        counters.hosted += 1;
    }
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "build host: argv={:?} cwd={}",
            request.argv_tail, request.cwd
        ));
    // The warm state re-validates against disk before the build (P4) and
    // the probe cache rides the client's env; a failure invalidates the
    // entry but never fails the build.
    let root = PathBuf::from(&request.cwd);
    // HM-58 A1: the warm fast path (zero stat calls, zero build child on a
    // hit). The paranoid bypass (`HBR_NO_FAST_PATH`) skips it entirely.
    if let Some(frame) = consult_fast_path(&root, request, shared) {
        return frame;
    }
    update_warm_state(&root, request, shared);
    // The build child: the same binary the client ran, the client's argv
    // tail, the client's env plus the no-daemon guard, the client's cwd.
    let child_exe = match resolve_build_exe() {
        Ok(exe) => exe,
        Err(error) => return build_done_error(&error, started, shared),
    };
    let mut env: BTreeMap<String, String> = request.env.clone();
    env.insert("HBR_NO_DAEMON".to_owned(), "1".to_owned());
    let mut argv = vec![child_exe.display().to_string()];
    argv.extend(request.argv_tail.iter().cloned());
    let tool_request = ToolRequest {
        argv,
        env,
        // Cloned: the post-build fingerprint record (below, exit 0 only)
        // still needs the root after the child consumed its own copy.
        cwd: root.clone(),
        stdin: None,
        timeout: request.timeout_secs.map(Duration::from_secs),
        limits: hbr_exec::Limits::default(),
        tag: "daemon-build".to_owned(),
    };
    let driver = RealDriver::new();
    let mut child = match spawn_streaming(&driver, &tool_request) {
        Ok(child) => child,
        Err(diagnostic) => {
            return build_done_error(
                &DaemonError::BuildHostFailed {
                    detail: format!("the build child could not spawn: {}", diagnostic.message()),
                },
                started,
                shared,
            );
        }
    };
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!("build child pid {}", child.pid()));
    // The event stream: forward every pending stderr line as it appears,
    // poll the exit between polls, until the child settles.
    let mut forwarded = 0usize;
    let response = loop {
        while let Some(line) = child.try_line() {
            forwarded += 1;
            let _ = write_frame_quiet(writer, &ServerFrame::Output { line });
        }
        match child.try_wait() {
            Ok(Some(response)) => break response,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(diagnostic) => {
                return build_done_error(
                    &DaemonError::BuildHostFailed {
                        detail: diagnostic.message().to_owned(),
                    },
                    started,
                    shared,
                );
            }
        }
    };
    {
        let mut counters = shared.counters.lock().expect("the counter mutex holds");
        counters.last_exit = Some(response.exit);
        if response.exit == 0 {
            counters.ok += 1;
        }
    }
    // The fingerprint describes a build that actually produced its
    // outputs: a failed child never makes the next consult answer "up to
    // date".
    if response.exit == 0 {
        record_post_build_fingerprint(Path::new(&request.cwd), request, shared);
    }
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "build child exited {} ({forwarded} live lines, {} ms)",
            response.exit,
            started.elapsed().as_millis()
        ));
    // HM-58 A1, the corpus's failed-build half: the warm fingerprint
    // describes a build that actually produced its outputs, so ONLY an
    // exit-0 child records one — a failed build never leaves a warm
    // fingerprint behind and the next consult runs the real build again
    // (the pre-fix daemon recorded BEFORE the child ran, so a failed
    // build was answered "up to date" forever).
    if response.exit == 0 {
        record_post_build_fingerprint(&root, request, shared);
    }
    ServerFrame::BuildDone {
        exit: response.exit,
        stdout: String::from_utf8_lossy(&response.stdout).into_owned(),
        detail: response
            .signal
            .map(|signal| format!("the build child died by signal {signal}")),
    }
}

/// The warm-state update before a hosted build: re-validates the repo
/// entry through the real stat cache (P4) and refreshes the toolchain
/// probe when the client's `DEVELOPER_DIR` changed (the doctor's seam,
/// reused verbatim).
fn update_warm_state(root: &Path, request: &BuildRequest, shared: &DaemonShared) {
    if let Err(error) = shared
        .state
        .lock()
        .expect("the state mutex holds")
        .entry(root)
    {
        shared
            .logs
            .lock()
            .expect("the log mutex holds")
            .push(format!("warm state invalidated: {error}"));
        return;
    }
    let developer_dir = request
        .env
        .get("DEVELOPER_DIR")
        .cloned()
        .unwrap_or_default();
    if let Ok(entry) = shared
        .state
        .lock()
        .expect("the state mutex holds")
        .entry(root)
    {
        let needs_probe = entry
            .probe
            .as_ref()
            .is_none_or(|outcome| outcome.developer_dir != developer_dir);
        if needs_probe {
            let driver = RealDriver::new();
            let outcome = match hbr_toolchain::probe(&request.env, &driver) {
                Ok(layout) => ProbeOutcome {
                    developer_dir: developer_dir.clone(),
                    ok: true,
                    layout: Some(layout),
                    detail: None,
                },
                Err(error) => ProbeOutcome {
                    developer_dir: developer_dir.clone(),
                    ok: false,
                    layout: None,
                    detail: Some(error.diagnostic().message().to_owned()),
                },
            };
            entry.probe = Some(outcome);
        }
    }
}

/// The `BuildDone` error frame path: the counters keep the failure, the
/// log ring records it, the client sees the typed refusal inline.
fn build_done_error(error: &DaemonError, started: Instant, shared: &DaemonShared) -> ServerFrame {
    shared
        .logs
        .lock()
        .expect("the log mutex holds")
        .push(format!(
            "build host failed after {} ms: {error}",
            started.elapsed().as_millis()
        ));
    let diagnostic = error.diagnostic();
    ServerFrame::BuildDone {
        exit: 1,
        stdout: String::new(),
        detail: Some(format!(
            "{} {}",
            diagnostic.message(),
            diagnostic.remediation()
        )),
    }
}

/// Resolves the `hobereau` binary the build child runs: the sibling of
/// THIS process when the daemon was spawned by the CLI, else this process
/// itself (the CLI's serve mode). A daemon started from a test binary
/// refuses the build host honestly (`HBR-1806`).
fn resolve_build_exe() -> Result<PathBuf, DaemonError> {
    let current = std::env::current_exe().map_err(|error| DaemonError::BuildHostFailed {
        detail: format!("current_exe is unavailable: {error}"),
    })?;
    let dir = current
        .parent()
        .ok_or_else(|| DaemonError::BuildHostFailed {
            detail: "current_exe has no parent directory".to_owned(),
        })?;
    let sibling = dir.join("hobereau");
    if sibling.is_file() {
        return Ok(sibling);
    }
    if current.file_name().is_some_and(|name| name == "hobereau") {
        return Ok(current);
    }
    Err(DaemonError::BuildHostFailed {
        detail: format!(
            "no hobereau binary beside {} and this process is not hobereau",
            current.display()
        ),
    })
}

/// Writes a frame, dropping the error (a dead client socket must not
/// crash the serve loop; the next read observes the hangup).
fn write_frame_quiet(writer: &mut UnixStream, frame: &ServerFrame) -> Result<(), ()> {
    crate::proto::write_frame(writer, frame).map_err(|_| ())
}

/// The `Refused` frame for a protocol-level error.
fn refusal_frame(error: &DaemonError) -> ServerFrame {
    let diagnostic: Diagnostic = error.diagnostic();
    ServerFrame::Refused {
        code: diagnostic.code().raw(),
        message: diagnostic.message().to_owned(),
        remediation: diagnostic.remediation().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::{EnvWhitelist, FastPathVerdict};
    use std::collections::BTreeMap;

    /// HM-58 A1 wiring: `host_build` consults the warm fast path before
    /// the slow path. A warm entry whose fingerprint is recorded (no
    /// watcher events since the last build) answers `ServerFrame::UpToDate`
    /// — zero stat calls during the consult and no build child spawned
    /// (`counters.last_exit` stays `None`).
    #[test]
    fn host_build_consults_the_warm_fast_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("hobereau.toml"), "name = \"wire\"\n").expect("config");
        let shared = DaemonShared::new(DaemonEnv::default(), 1024 * 1024);
        let env_wl = EnvWhitelist::default_build();
        let request_env = BTreeMap::new();
        // Warm + pre-record the fingerprint (Miss then UpToDate) so the
        // consult below hits the fast path.
        let warmed = {
            let mut map = shared.state.lock().expect("the state mutex holds");
            let entry = map.entry(root).expect("the warm entry revalidates");
            assert!(
                matches!(
                    entry.fast_path(&env_wl, &request_env),
                    FastPathVerdict::Miss { .. }
                ),
                "the first consult is a miss"
            );
            assert!(
                matches!(
                    entry.fast_path(&env_wl, &request_env),
                    FastPathVerdict::UpToDate { .. }
                ),
                "the fast path settles"
            );
            entry.stat_probes()
        };
        assert!(warmed > 0, "warming stats the tracked files");
        let request = BuildRequest {
            argv_tail: vec!["build".to_owned()],
            env: request_env.clone(),
            cwd: root.display().to_string(),
            timeout_secs: None,
        };
        let (mut writer, _reader) = UnixStream::pair().expect("the socket pair");
        let frame = host_build(&request, &shared, &mut writer);
        assert!(
            matches!(frame, ServerFrame::UpToDate { .. }),
            "host_build returns UpToDate on the warm no-change state"
        );
        // A1: zero stat calls during the consult (the fast path touched no
        // file).
        let probes = {
            let mut map = shared.state.lock().expect("the state mutex holds");
            map.entry_warm(root)
                .expect("the warm entry exists")
                .stat_probes()
        };
        assert_eq!(
            probes, warmed,
            "the fast-path consult performed zero stat calls"
        );
        // No build child spawned (the slow path never ran).
        let counters = shared.counters.lock().expect("the counter mutex holds");
        assert_eq!(counters.hosted, 1, "the consult counts as hosted");
        assert!(
            counters.last_exit.is_none(),
            "no build child spawned on the fast path"
        );
    }

    /// HM-58 A1 risk mitigation: the paranoid bypass (`HBR_NO_FAST_PATH`)
    /// skips the warm fast path entirely. Even with a recorded fingerprint
    /// (a warm entry that would otherwise hit), `host_build` does NOT
    /// return `UpToDate` — it falls through to the slow path (here the
    /// build-child resolution fails honestly with `HBR-1806` because the
    /// test binary has no `hobereau` sibling; the point is no fast path).
    #[test]
    fn host_build_paranoid_bypass_skips_the_fast_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("hobereau.toml"), "name = \"paranoid\"\n").expect("config");
        let mut shared = DaemonShared::new(DaemonEnv::default(), 1024 * 1024);
        shared.env.no_fast_path = true;
        let env_wl = EnvWhitelist::default_build();
        let request_env = BTreeMap::new();
        // Pre-record the fingerprint so a non-bypassed consult WOULD hit.
        {
            let mut map = shared.state.lock().expect("the state mutex holds");
            let entry = map.entry(root).expect("the warm entry revalidates");
            let _ = entry.fast_path(&env_wl, &request_env);
            let _ = entry.fast_path(&env_wl, &request_env);
        }
        let request = BuildRequest {
            argv_tail: vec!["build".to_owned()],
            env: request_env.clone(),
            cwd: root.display().to_string(),
            timeout_secs: None,
        };
        let (mut writer, _reader) = UnixStream::pair().expect("the socket pair");
        let frame = host_build(&request, &shared, &mut writer);
        assert!(
            !matches!(frame, ServerFrame::UpToDate { .. }),
            "the paranoid bypass never serves an up-to-date fast path"
        );
    }
}
