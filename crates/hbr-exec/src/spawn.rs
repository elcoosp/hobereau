//! The HM-56 daemon spawn shapes (the HM-07 A1 firewall keeps every
//! `std::process::Command` inside this crate):
//!
//! - [`spawn_streaming`] — the daemon-hosted build's live stderr: the
//!   child's progress lines are forwarded to the caller AS THEY APPEAR
//!   (HM-56 scope, "event streaming") while the final response keeps the
//!   unchanged capped-capture contract.
//! - [`spawn_detached`] — the CLI's auto-spawn of the resident daemon
//!   (HM-56 scope, "auto-spawn by CLI"): the child leads its own process
//!   group, the call returns immediately with the pid and a background
//!   thread reaps it, so no zombie is left behind.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hbr_diag::Diagnostic;

use crate::RealDriver;
use crate::error::ExecError;
use crate::real::{
    CapturedStream, assemble, collect_stream, drain, kill_group, reap_disconnected, reap_io,
    remaining,
};
use crate::request::ToolRequest;
use crate::response::ToolResponse;

/// The live-run plumbing: one receiver for the exit status and one per
/// captured stream (the same shape [`crate::real::RunHandle`] drives).
pub(crate) struct SpawnStreams {
    status: mpsc::Receiver<std::io::Result<std::process::ExitStatus>>,
    stdout: Option<mpsc::Receiver<CapturedStream>>,
    stderr: Option<mpsc::Receiver<CapturedStream>>,
}

/// A live streaming run (HM-56): stderr progress lines are readable with
/// [`StreamingChild::try_line`] while the child runs; [`StreamingChild::wait`]
/// reaps it and returns the ordinary capped [`ToolResponse`].
pub struct StreamingChild {
    pid: u32,
    started: Instant,
    timeout: Option<Duration>,
    lines_rx: mpsc::Receiver<String>,
    streams: SpawnStreams,
}

impl std::fmt::Debug for StreamingChild {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamingChild")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

impl StreamingChild {
    /// The direct child's pid (also its process group id).
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Pops one stderr progress line that has arrived so far, or `None`
    /// when no complete line is pending (or the stream already ended).
    /// Lines stop arriving once the request's stderr cap is exceeded (the
    /// final capture in [`Self::wait`] is unaffected).
    #[must_use]
    pub fn try_line(&self) -> Option<String> {
        self.lines_rx.try_recv().ok()
    }

    /// Non-blocking exit probe: `Some(response)` once the child has exited
    /// and the streams are collected, `None` while it still runs (HM-56:
    /// the daemon forwards live lines between probes). After the exit the
    /// streams collect with a short deadline; a grandchild still holding a
    /// pipe gets its group killed first, exactly like the bounded `run`.
    ///
    /// # Errors
    ///
    /// `HBR-1006` (reap failure), `HBR-1008` (capture failure).
    pub fn try_wait(&mut self) -> Result<Option<ToolResponse>, Diagnostic> {
        let pid = self.pid;
        let started = self.started;
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = match self.streams.status.try_recv() {
            Ok(status) => status.map_err(|error| reap_io(pid, &error))?,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => return Err(reap_disconnected(pid)),
        };
        let stdout = collect_stream(self.streams.stdout.take(), Some(deadline), pid)?;
        let stderr = collect_stream(self.streams.stderr.take(), Some(deadline), pid)?;
        if let Some(detail) = stdout.error.as_ref().or(stderr.error.as_ref()) {
            return Err(match stdout.spill.clone().or(stderr.spill.clone()) {
                Some(path) => ExecError::Spill {
                    path,
                    detail: detail.clone(),
                },
                None => ExecError::Spawn {
                    tool: format!("pid {pid}"),
                    detail: detail.clone(),
                },
            }
            .diagnostic());
        }
        Ok(Some(assemble(status, stdout, stderr, started.elapsed())))
    }

    /// Waits for the child (bounded by the request's timeout when one was
    /// set), collects the capped streams and returns the ordinary response.
    ///
    /// # Errors
    ///
    /// `HBR-1007` (timeout, the whole group killed first), `HBR-1006`
    /// (reap failure), `HBR-1008` (capture failure).
    pub fn wait(self) -> Result<ToolResponse, Diagnostic> {
        let Self {
            pid,
            started,
            timeout,
            mut streams,
            ..
        } = self;
        let deadline = timeout.map(|budget| started + budget);
        let status = match deadline {
            Some(deadline) => match streams.status.recv_timeout(remaining(deadline)) {
                Ok(status) => status.map_err(|error| reap_io(pid, &error))?,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // The whole group dies before the typed timeout
                    // diagnostic is returned (HM-07 A2).
                    kill_group(pid)?;
                    let status = streams.status.recv().map_err(|_| reap_disconnected(pid))?;
                    status.map_err(|error| reap_io(pid, &error))?
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(reap_disconnected(pid)),
            },
            None => streams
                .status
                .recv()
                .map_err(|_| reap_disconnected(pid))?
                .map_err(|error| reap_io(pid, &error))?,
        };
        let stdout = collect_stream(streams.stdout.take(), deadline, pid)?;
        let stderr = collect_stream(streams.stderr.take(), deadline, pid)?;
        if let Some(detail) = stdout.error.as_ref().or(stderr.error.as_ref()) {
            return Err(match stdout.spill.clone().or(stderr.spill.clone()) {
                Some(path) => ExecError::Spill {
                    path,
                    detail: detail.clone(),
                },
                None => ExecError::Spawn {
                    tool: format!("pid {pid}"),
                    detail: detail.clone(),
                },
            }
            .diagnostic());
        }
        Ok(assemble(status, stdout, stderr, started.elapsed()))
    }
}

/// Spawns `req` through `driver` and returns the live [`StreamingChild`]:
/// stderr lines are forwarded as they appear (up to the request's stderr
/// cap), stdout and the full stderr are captured exactly like
/// the ordinary capped capture. The child leads its own process group.
///
/// # Errors
///
/// `HBR-1011` for an empty argv, `HBR-1006` when the tool cannot spawn.
pub fn spawn_streaming(
    _driver: &RealDriver,
    req: &ToolRequest,
) -> Result<StreamingChild, Diagnostic> {
    check_argv(req)?;
    let started = Instant::now();
    let (pid, streams, lines_rx) = spawn_parts(req)?;
    Ok(StreamingChild {
        pid,
        started,
        timeout: req.timeout,
        lines_rx,
        streams,
    })
}

/// Spawns `req` through `driver` detached (HM-56 "auto-spawn by CLI"):
/// stdin/stdout/stderr are `null`, the child leads its own process group,
/// the call returns the pid immediately and a background thread reaps the
/// child when it exits (no zombie is left behind).
///
/// # Errors
///
/// `HBR-1011` for an empty argv, `HBR-1006` when the tool cannot spawn.
pub fn spawn_detached(_driver: &RealDriver, req: &ToolRequest) -> Result<u32, Diagnostic> {
    check_argv(req)?;
    let tool = req.argv.first().map_or("<none>", String::as_str);
    let mut command = Command::new(tool);
    command
        .args(req.argv.iter().skip(1))
        .current_dir(&req.cwd)
        .env_clear()
        .envs(&req.env)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().map_err(|source| {
        ExecError::Spawn {
            tool: tool.to_owned(),
            detail: format!("could not spawn from cwd {}: {source}", req.cwd.display()),
        }
        .diagnostic()
    })?;
    let pid = child.id();
    // The reaper thread owns the child: the caller never waits, and the
    // kernel entry is collected as soon as the daemon exits.
    std::thread::spawn(move || {
        let mut child: Child = child;
        let _ = child.wait();
    });
    Ok(pid)
}

/// The `HBR-1011` admission check shared by both seams.
fn check_argv(req: &ToolRequest) -> Result<(), Diagnostic> {
    if req.argv.is_empty() {
        return Err(ExecError::InvalidRequest {
            detail: "argv is empty; a request needs at least the tool name".to_owned(),
        }
        .diagnostic());
    }
    Ok(())
}

/// Builds and starts the streaming child: the stdout drain keeps the
/// [`crate::real`] capture contract, the stderr thread forwards complete
/// lines live while accumulating the full capped capture, and a waiter
/// thread reaps the status.
fn spawn_parts(
    req: &ToolRequest,
) -> Result<(u32, SpawnStreams, mpsc::Receiver<String>), Diagnostic> {
    let tool = req.argv.first().map_or("<none>", String::as_str);
    let mut command = Command::new(tool);
    command
        .args(req.argv.iter().skip(1))
        .current_dir(&req.cwd)
        .env_clear()
        .envs(&req.env)
        .process_group(0)
        .stdin(if req.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|source| {
        ExecError::Spawn {
            tool: tool.to_owned(),
            detail: format!("could not spawn from cwd {}: {source}", req.cwd.display()),
        }
        .diagnostic()
    })?;
    let pid = child.id();
    if let (Some(payload), Some(stdin)) = (req.stdin.clone(), child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let mut stdin = stdin;
            let _ = stdin.write_all(&payload);
        });
    }
    let stdout_rx = drain(
        child.stdout.take(),
        req.limits.stdout_max_bytes,
        &req.tag,
        true,
        req.limits.spill_dir.as_deref(),
    );
    let (lines_tx, lines_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    if let Some(pipe) = child.stderr.take() {
        let cap = req.limits.stderr_max_bytes;
        let tag = crate::real::spill_stem(&req.tag);
        let spill_dir = req
            .limits
            .spill_dir
            .as_deref()
            .map(std::path::Path::to_path_buf);
        std::thread::spawn(move || {
            forward_lines_and_capture(pipe, cap, &tag, spill_dir.as_deref(), &lines_tx, &stderr_tx);
        });
    } else {
        let _ = stderr_tx.send(CapturedStream::default());
    }
    let (status_tx, status_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = status_tx.send(child.wait());
    });
    Ok((
        pid,
        SpawnStreams {
            status: status_rx,
            stdout: Some(stdout_rx),
            stderr: Some(stderr_rx),
        },
        lines_rx,
    ))
}

/// The stderr thread body: forwards every complete line (bounded by the
/// cap) and sends the full capped capture at EOF. The capture mirrors
/// [`crate::real::drain`]'s contract: the capped prefix in memory, the
/// beyond-cap remainder spilled when a directory is configured.
fn forward_lines_and_capture(
    pipe: std::process::ChildStderr,
    cap: usize,
    tag: &str,
    spill_dir: Option<&std::path::Path>,
    lines_tx: &mpsc::Sender<String>,
    stderr_tx: &mpsc::Sender<CapturedStream>,
) {
    let mut reader = BufReader::new(pipe);
    let mut captured = CapturedStream::default();
    let mut writer: Option<std::fs::File> = None;
    let mut forwarded = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                // The live view is bounded by the same cap the capture
                // keeps; beyond it the lines are suppressed (the daemon's
                // memory never grows unbounded on a chatty child).
                if forwarded + line.len() <= cap {
                    forwarded += line.len();
                    let clean = line.trim_end_matches(['\n', '\r']).to_owned();
                    // A hung-up reader must not stop the capture; the send
                    // is best-effort by design.
                    let _ = lines_tx.send(clean);
                }
                // The capture keeps its own contract: capped prefix, spill
                // beyond.
                let chunk = line.as_bytes();
                let kept = captured.bytes.len();
                if kept < cap {
                    let take = (cap - kept).min(chunk.len());
                    captured.bytes.extend_from_slice(&chunk[..take]);
                    if take < chunk.len() {
                        let prefix = captured.bytes.clone();
                        writer = spill_chunk(&mut captured, writer, &prefix, spill_dir, tag);
                        writer = spill_chunk(&mut captured, writer, &chunk[take..], spill_dir, tag);
                    }
                } else {
                    writer = spill_chunk(&mut captured, writer, chunk, spill_dir, tag);
                }
            }
            Err(error) => {
                captured.error = Some(error.to_string());
                break;
            }
        }
    }
    let _ = stderr_tx.send(captured);
}

/// Appends beyond-cap bytes to the spill file (the same contract as
/// [`crate::real::drain`]'s private helper; kept local so the stream name
/// can stay fixed).
fn spill_chunk(
    captured: &mut CapturedStream,
    writer: Option<std::fs::File>,
    chunk: &[u8],
    spill_dir: Option<&std::path::Path>,
    tag: &str,
) -> Option<std::fs::File> {
    let Some(spill_dir) = spill_dir else {
        // No spill directory: the beyond-cap bytes are truncated (the
        // capped prefix is all the response keeps).
        return writer;
    };
    let mut writer = writer.or_else(|| {
        let path = spill_dir.join(format!("{tag}.stderr.spill"));
        match std::fs::create_dir_all(spill_dir).and_then(|()| std::fs::File::create(&path)) {
            Ok(file) => {
                captured.spill = Some(path);
                Some(file)
            }
            Err(source) => {
                captured.error = Some(source.to_string());
                None
            }
        }
    });
    if let Some(file) = writer.as_mut()
        && let Err(source) = std::io::Write::write_all(file, chunk)
    {
        captured.error = Some(source.to_string());
    }
    writer
}
