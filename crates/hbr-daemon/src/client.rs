//! The daemon client half: connect, handshake, the auto-spawn (HM-56
//! "auto-spawn by CLI"), the A4 transparent restart on a version mismatch,
//! the build exchange with its live `Output` stream and the
//! `status | stop | logs` requests. Every failure mode resolves to either
//! a typed error or an in-process fallback reason — the client never
//! guesses.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hbr_exec::{RealDriver, ToolRequest, spawn_detached};

use crate::env::DaemonEnv;
use crate::error::DaemonError;
use crate::proto::{BuildRequest, ClientFrame, PROTO_VERSION, ServerFrame};

/// How long the client waits for the auto-spawned daemon to bind its
/// socket before falling back in-process.
const SPAWN_WAIT: Duration = Duration::from_secs(15);

/// The build exchange outcome (A1): either the daemon-hosted result (the
/// client's stdout is the child's verbatim bytes) or the typed in-process
/// fallback reason.
#[derive(Debug)]
pub enum BuildOutcome {
    /// The build ran in the daemon: the child's exit code and its verbatim
    /// stdout (the client writes them through unchanged, so the in-process
    /// and daemon-hosted outputs are byte-identical).
    Daemon {
        /// The build child's exit code.
        exit: i32,
        /// The build child's stdout, verbatim.
        stdout: String,
    },
    /// The warm fast path answered up to date (HM-58 A1): the daemon's
    /// fingerprint matched and no build child ran. The client treats this
    /// as a successful no-op build (exit 0, empty stdout) and echoes the
    /// fingerprint as provenance on stderr when verbose.
    UpToDate {
        /// The matching build fingerprint (hex).
        fingerprint: String,
    },
    /// The daemon was unusable; the client builds in-process. The reason
    /// is a human line for stderr (never a crash).
    Fallback {
        /// Why the daemon path was abandoned.
        reason: String,
    },
}

/// The full A1/A4 client flow for one build invocation:
///
/// 1. consult the daemon at `socket_dir` (`HBR_NO_DAEMON` skips it);
/// 2. connect; a missing socket auto-spawns the daemon binary;
/// 3. handshake; a version mismatch stops the stale daemon, respawns and
///    retries ONCE (A4: "A protocol version mismatch restarts the daemon
///    transparently");
/// 4. send `Build`, forward every `Output` frame through `on_line`, return
///    the `BuildDone` payload;
/// 5. any daemon-side failure resolves to `Fallback` — the caller then
///    runs the identical in-process build.
pub fn build_via_daemon(
    socket_dir: &Path,
    request: &BuildRequest,
    env: &DaemonEnv,
    spawn_hint: Option<&Path>,
    on_line: &mut dyn FnMut(&str),
) -> BuildOutcome {
    if env.no_daemon {
        return BuildOutcome::Fallback {
            reason: "the no-daemon flag is set".to_owned(),
        };
    }
    let socket_path = socket_dir.join(SOCKET_FILE);
    // (3) attempt, then the A4 restart, then the honest fallback.
    for attempt in 0..2 {
        match ensure_running(&socket_path, socket_dir, env, spawn_hint) {
            Ok(()) => {}
            Err(reason) => return BuildOutcome::Fallback { reason },
        }
        let stream = match UnixStream::connect(&socket_path) {
            Ok(stream) => stream,
            Err(error) => {
                return BuildOutcome::Fallback {
                    reason: format!("the daemon socket is not connectable ({error})"),
                };
            }
        };
        match run_build_exchange(stream, request, on_line) {
            Ok(outcome) => return outcome,
            Err(ExchangeFailure::VersionMismatch { server }) if attempt == 0 => {
                // A4: stop the stale daemon, wait for the socket to
                // disappear, respawn, retry once.
                let _ = stop_and_wait(&socket_path);
                if ensure_running(&socket_path, socket_dir, env, spawn_hint).is_err() {
                    return BuildOutcome::Fallback {
                        reason: format!(
                            "the stale daemon (protocol {server}) could not be replaced"
                        ),
                    };
                }
            }
            Err(ExchangeFailure::VersionMismatch { server }) => {
                return BuildOutcome::Fallback {
                    reason: format!("the daemon still speaks protocol {server} after the restart"),
                };
            }
            Err(ExchangeFailure::Error(reason)) => return BuildOutcome::Fallback { reason },
        }
    }
    BuildOutcome::Fallback {
        reason: "the daemon exchange did not settle".to_owned(),
    }
}

/// Connects (auto-spawning the daemon when the socket is missing) and
/// runs one framed request → reply exchange. The handshake verifies the
/// server version and maps a mismatch to the typed error.
fn request_with<R>(
    socket_path: &Path,
    socket_dir: &Path,
    request: &ClientFrame,
    env: &DaemonEnv,
    take_reply: impl FnOnce(ServerFrame) -> Result<R, DaemonError>,
) -> Result<R, DaemonError> {
    ensure_running(socket_path, socket_dir, env, None)
        .map_err(|reason| DaemonError::Unavailable { detail: reason })?;
    let mut stream = UnixStream::connect(socket_path)?;
    let reply = handshake(&mut stream, env.protocol_version)?;
    if reply != PROTO_VERSION && reply != env.protocol_version {
        // The status/stop/logs commands speak what they speak; the CALLER
        // decides what a mismatch means (the build flow restarts).
        return Err(DaemonError::ProtocolMismatch {
            client_version: PROTO_VERSION,
            server_version: reply,
        });
    }
    crate::proto::write_frame(&mut stream, request)?;
    let reply: ServerFrame = crate::proto::read_frame_as(&mut stream, &mut Vec::new())?;
    take_reply(reply)
}

/// The status document (`daemon status`).
///
/// # Errors
///
/// The typed daemon errors (unavailable, mismatch, frame).
pub fn status(
    socket_path: &Path,
    socket_dir: &Path,
    env: &DaemonEnv,
) -> Result<serde_json::Value, DaemonError> {
    request_with(
        socket_path,
        socket_dir,
        &ClientFrame::Status,
        env,
        |reply| match reply {
            ServerFrame::StatusReply { reply } => Ok(reply),
            ServerFrame::Refused {
                code,
                message,
                remediation,
            } => Err(refused(code, &message, &remediation)),
            other => Err(DaemonError::FrameInvalid {
                detail: format!("expected the status reply, got {other:?}"),
            }),
        },
    )
}

/// Stops the daemon (`daemon stop`); the daemon removes its socket and
/// lock before exiting.
///
/// # Errors
///
/// The typed daemon errors.
pub fn stop(socket_path: &Path, socket_dir: &Path, env: &DaemonEnv) -> Result<(), DaemonError> {
    request_with(
        socket_path,
        socket_dir,
        &ClientFrame::Stop,
        env,
        |reply| match reply {
            ServerFrame::Stopped { .. } => Ok(()),
            ServerFrame::Refused {
                code,
                message,
                remediation,
            } => Err(refused(code, &message, &remediation)),
            other => Err(DaemonError::FrameInvalid {
                detail: format!("expected the stopped reply, got {other:?}"),
            }),
        },
    )
}

/// The last `tail` log lines (`daemon logs`).
///
/// # Errors
///
/// The typed daemon errors.
pub fn logs(
    socket_path: &Path,
    socket_dir: &Path,
    env: &DaemonEnv,
    tail: usize,
) -> Result<Vec<String>, DaemonError> {
    request_with(
        socket_path,
        socket_dir,
        &ClientFrame::Logs { tail },
        env,
        |reply| match reply {
            ServerFrame::LogsReply { lines } => Ok(lines),
            ServerFrame::Refused {
                code,
                message,
                remediation,
            } => Err(refused(code, &message, &remediation)),
            other => Err(DaemonError::FrameInvalid {
                detail: format!("expected the logs reply, got {other:?}"),
            }),
        },
    )
}

/// One build exchange over an established connection: handshake, `Build`,
/// drain `Output` frames, return the `BuildDone` payload.
fn run_build_exchange(
    mut stream: UnixStream,
    request: &BuildRequest,
    on_line: &mut dyn FnMut(&str),
) -> Result<BuildOutcome, ExchangeFailure> {
    let server_version = handshake(&mut stream, PROTO_VERSION)
        .map_err(|error| ExchangeFailure::Error(error.to_string()))?;
    if server_version != PROTO_VERSION {
        return Err(ExchangeFailure::VersionMismatch {
            server: server_version,
        });
    }
    crate::proto::write_frame(
        &mut stream,
        &ClientFrame::Build {
            request: request.clone(),
        },
    )
    .map_err(|error| ExchangeFailure::Error(error.to_string()))?;
    let mut scratch = Vec::new();
    loop {
        let frame: ServerFrame = crate::proto::read_frame_as(&mut stream, &mut scratch)
            .map_err(|error| ExchangeFailure::Error(error.to_string()))?;
        match frame {
            ServerFrame::Output { line } => on_line(&line),
            ServerFrame::BuildDone {
                exit,
                stdout,
                detail,
            } => {
                if let Some(detail) = detail {
                    on_line(&detail);
                }
                return Ok(BuildOutcome::Daemon { exit, stdout });
            }
            ServerFrame::UpToDate { fingerprint } => {
                // HM-58 A1: the warm fast path hit — no build child ran.
                return Ok(BuildOutcome::UpToDate { fingerprint });
            }
            ServerFrame::Refused {
                code,
                message,
                remediation,
            } => {
                return Err(ExchangeFailure::Error(format!(
                    "the daemon refused the build (HBR-{code:04}): {message}; {remediation}"
                )));
            }
            other => {
                return Err(ExchangeFailure::Error(format!(
                    "unexpected frame mid-build: {other:?}"
                )));
            }
        }
    }
}

/// Why a build exchange failed (the A4 restart distinguishes a version
/// mismatch from everything else).
enum ExchangeFailure {
    VersionMismatch { server: u16 },
    Error(String),
}

/// The handshake: send `Hello`, expect `Welcome`, return the server's
/// version.
fn handshake(stream: &mut UnixStream, client_version: u16) -> Result<u16, DaemonError> {
    crate::proto::write_frame(
        stream,
        &ClientFrame::Hello {
            version: client_version,
        },
    )?;
    let reply: ServerFrame = crate::proto::read_frame_as(stream, &mut Vec::new())?;
    match reply {
        ServerFrame::Welcome { version, .. } => Ok(version),
        ServerFrame::Refused {
            code,
            message,
            remediation,
        } => Err(refused(code, &message, &remediation)),
        other => Err(DaemonError::FrameInvalid {
            detail: format!("expected the welcome frame, got {other:?}"),
        }),
    }
}

/// Ensures a daemon is listening: a connectable socket returns `Ok(())`;
/// a missing (or stale) socket auto-spawns the daemon binary and waits
/// for the socket to appear.
fn ensure_running(
    socket_path: &Path,
    socket_dir: &Path,
    env: &DaemonEnv,
    spawn_hint: Option<&Path>,
) -> Result<(), String> {
    if UnixStream::connect(socket_path).is_ok() {
        return Ok(());
    }
    // No (live) daemon: auto-spawn. The binary resolution mirrors the
    // daemon's own build-child resolution: the explicit hint first (the
    // test harness), then the `hobereaud` sibling of the current exe, else
    // the current exe when it IS the CLI binary (serve mode through the
    // env hook).
    let (exe, extra_env) = spawn_binary(spawn_hint)
        .ok_or_else(|| "no daemon binary found beside the running executable".to_owned())?;
    let mut spawn_env: BTreeMap<String, String> = std::env::vars().collect();
    spawn_env.insert("HBR_DAEMON_INTERNAL_SERVE".to_owned(), "1".to_owned());
    // The client and the daemon must agree on the runtime dir even when
    // the client resolved a non-default repo root.
    spawn_env.insert(
        "HBR_DAEMON_SOCKET_DIR".to_owned(),
        socket_dir.display().to_string(),
    );
    spawn_env.insert("HBR_DAEMON_IDLE_SECS".to_owned(), env.idle_secs.to_string());
    if env.protocol_version != PROTO_VERSION {
        spawn_env.insert(
            "HBR_DAEMON_PROTOCOL_VERSION".to_owned(),
            env.protocol_version.to_string(),
        );
    }
    for (key, value) in extra_env {
        spawn_env.insert(key, value);
    }
    let request = ToolRequest {
        argv: vec![exe.display().to_string()],
        env: spawn_env,
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: "daemon-spawn".to_owned(),
    };
    let driver = RealDriver::new();
    spawn_detached(&driver, &request)
        .map_err(|diagnostic| format!("the daemon spawn failed ({})", diagnostic.message()))?;
    // Wait for the socket to become connectable (the bind is the spawn's
    // completion signal).
    let deadline = Instant::now() + SPAWN_WAIT;
    while Instant::now() < deadline {
        if UnixStream::connect(socket_path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err("the spawned daemon never bound its socket".to_owned())
}

/// Stops the daemon and waits for its socket to disappear (the A4 restart
/// hand-off; best-effort — the wait is bounded). The exchange is
/// read-after-write: the server bails on a handshake whose reply write
/// fails, so dropping the stream before reading `Welcome` would strand
/// the `Stop` frame unread.
fn stop_and_wait(socket_path: &Path) -> bool {
    if let Ok(mut stream) = UnixStream::connect(socket_path) {
        let handshake = crate::proto::write_frame(
            &mut stream,
            &ClientFrame::Hello {
                version: PROTO_VERSION,
            },
        )
        .and_then(|()| {
            crate::proto::read_frame_as::<ServerFrame, UnixStream>(&mut stream, &mut Vec::new())
                .map(|_| ())
        });
        if handshake.is_ok() {
            let _ = crate::proto::write_frame(&mut stream, &ClientFrame::Stop);
            // Drain the `Stopped` reply so the server sees the exchange
            // complete before the socket closes.
            let _ = crate::proto::read_frame_as::<ServerFrame, UnixStream>(
                &mut stream,
                &mut Vec::new(),
            );
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if UnixStream::connect(socket_path).is_err() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    false
}

/// The daemon binary to auto-spawn: a `hobereaud` sibling of the current
/// exe when one exists; else the current exe when it is the `hobereau`
/// CLI (serve mode rides the env hook). Returns the exe plus any extra
/// env the serve mode needs.
#[must_use]
pub fn spawn_binary(spawn_hint: Option<&Path>) -> Option<(PathBuf, Vec<(String, String)>)> {
    if let Some(hint) = spawn_hint
        && hint.is_file()
    {
        // The explicit hint (the test harness's built daemon bin) serves
        // through the same env hook as the CLI binary.
        return Some((
            hint.to_path_buf(),
            vec![("HBR_DAEMON_INTERNAL_SERVE".to_owned(), "1".to_owned())],
        ));
    }
    let current = std::env::current_exe().ok()?;
    let dir = current.parent()?;
    let daemon = dir.join("hobereaud");
    if daemon.is_file() {
        return Some((daemon, Vec::new()));
    }
    if current.file_name().is_some_and(|name| name == "hobereau") {
        // The CLI binary itself serves through the env hook.
        return Some((
            current,
            vec![("HBR_DAEMON_INTERNAL_SERVE".to_owned(), "1".to_owned())],
        ));
    }
    None
}

/// Maps a `Refused` frame back into the typed registry error.
fn refused(code: u16, message: &str, remediation: &str) -> DaemonError {
    DaemonError::FrameInvalid {
        detail: format!("HBR-{code:04}: {message} — {remediation}"),
    }
}

/// Drains a `Read`er of lines (the client's stderr forward helper used by
/// the CLI integration; exposed for the unit tests of the framing).
///
/// # Errors
///
/// Propagates IO failures.
pub fn forward_lines<R: std::io::Read>(
    reader: R,
    on_line: &mut dyn FnMut(&str),
) -> std::io::Result<()> {
    let buffered = std::io::BufReader::new(reader);
    for line in buffered.lines() {
        let line = line?;
        on_line(&line);
    }
    Ok(())
}

/// The socket file name (the runtime layout constant, shared with the
/// server).
pub const SOCKET_FILE: &str = "daemon.sock";
