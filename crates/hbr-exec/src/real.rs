//! The [`RealDriver`] — the only sanctioned `std::process::Command` site in
//! the workspace (HM-07 A1, enforced by
//! `crates/hbr-exec/tests/repo_spawn_seam.rs`): process-group spawn, whole
//! group timeout kill, exact-env application, output caps with spill, and
//! the cancellable [`RunHandle`].

use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hbr_diag::Diagnostic;
use rustix::process::{Pid, Signal};

use crate::ToolDriver;
use crate::error::ExecError;
use crate::request::ToolRequest;
use crate::response::ToolResponse;
use crate::token::{NoTokens, TokenSource};

/// The process-spawning driver (§5.4): every spawn goes into its own
/// process group, receives exactly `req.env` as its environment (the
/// parent environment is cleared first, so nothing leaks by accident),
/// and is bounded by the request's caps and timeout.
#[derive(Clone)]
pub struct RealDriver {
    tokens: Arc<dyn TokenSource>,
}

impl RealDriver {
    /// Creates the driver with the default no-op token source.
    #[must_use]
    pub fn new() -> Self {
        RealDriver {
            tokens: Arc::new(NoTokens),
        }
    }

    /// Creates the driver with a scheduler-provided token source (HM-13
    /// wires the GNU jobserver client here).
    #[must_use]
    pub fn with_token_source(tokens: Arc<dyn TokenSource>) -> Self {
        RealDriver { tokens }
    }
}

impl Default for RealDriver {
    fn default() -> Self {
        RealDriver::new()
    }
}

impl ToolDriver for RealDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let started = Instant::now();
        let mut run = self.spawn(req)?;
        run.wait_bounded(req.timeout, started)
    }
}

/// A live, cancellable run: the child sits in its own process group and
/// [`RunHandle::kill_group`] signals the whole group. `wait` reaps the
/// child and collects the capped streams.
pub struct RunHandle {
    pid: u32,
    status_rx: mpsc::Receiver<std::io::Result<ExitStatus>>,
    stdout_rx: Option<mpsc::Receiver<CapturedStream>>,
    stderr_rx: Option<mpsc::Receiver<CapturedStream>>,
    tokens: Arc<dyn TokenSource>,
    token: Option<u64>,
    released: bool,
}

impl RunHandle {
    /// The direct child's pid, which is also the process group id of the
    /// run (the child was spawned with `process_group(0)`).
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Kills the whole process group of this run (`SIGKILL` to every
    /// member, best-effort: members that escaped the group by calling
    /// `setsid` themselves are documented as out of reach).
    ///
    /// # Errors
    ///
    /// The `HBR-1010` diagnostic when the kernel refuses the signal.
    pub fn kill_group(&self) -> Result<(), Diagnostic> {
        kill_group(self.pid)
    }

    /// Waits for the child (unbounded), collects the capped streams and
    /// releases the jobserver token.
    ///
    /// # Errors
    ///
    /// `HBR-1006` when the child cannot be reaped, `HBR-1008` when a spill
    /// write failed mid-capture.
    pub fn wait(mut self) -> Result<ToolResponse, Diagnostic> {
        let started = Instant::now();
        self.wait_bounded(None, started)
    }

    /// Shared wait for the bounded (`run`) and unbounded (`wait`) paths.
    fn wait_bounded(
        &mut self,
        timeout: Option<Duration>,
        started: Instant,
    ) -> Result<ToolResponse, Diagnostic> {
        let deadline = timeout.map(|budget| started + budget);
        let status = match deadline {
            Some(deadline) => match self.status_rx.recv_timeout(remaining(deadline)) {
                Ok(status) => status.map_err(|error| reap_io(self.pid, &error))?,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // The whole group dies before the typed timeout
                    // diagnostic is returned (HM-07 A2).
                    self.kill_group()?;
                    let status = self.reap()?;
                    return Err(ExecError::Timeout {
                        tool: format!("pid {}", self.pid),
                        detail: format!(
                            "the {timeout:?} budget fired; the process group was killed \
                             (exit observation: {status:?})"
                        ),
                    }
                    .diagnostic());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(reap_disconnected(self.pid));
                }
            },
            None => self.reap()?,
        };
        // The child exited (or the budget fired): streams close when the
        // whole group is gone. Bound the collection by the same deadline so
        // a grandchild holding the inherited pipe cannot hang a bounded run
        // (the group is killed to close the pipes; the child's own status
        // stands).
        let stdout = collect_stream(self.stdout_rx.take(), deadline, self.pid)?;
        let stderr = collect_stream(self.stderr_rx.take(), deadline, self.pid)?;
        self.release();
        // A stream that could not be fully captured (spill write refused,
        // reader IO error) is a typed diagnostic, never a silent truncation
        // beyond the cap.
        if let Some(detail) = stdout.error.as_ref().or(stderr.error.as_ref()) {
            return Err(match stdout.spill.clone().or(stderr.spill.clone()) {
                Some(path) => ExecError::Spill {
                    path,
                    detail: detail.clone(),
                },
                None => ExecError::Spawn {
                    tool: format!("pid {}", self.pid),
                    detail: detail.clone(),
                },
            }
            .diagnostic());
        }
        Ok(assemble(status, stdout, stderr, started.elapsed()))
    }

    /// Reaps the child status, unbounded.
    fn reap(&self) -> Result<ExitStatus, Diagnostic> {
        self.status_rx
            .recv()
            .map_err(|_| reap_disconnected(self.pid))?
            .map_err(|error| reap_io(self.pid, &error))
    }

    /// Releases the jobserver token exactly once per run.
    fn release(&mut self) {
        if !self.released {
            self.released = true;
            if let Some(token) = self.token {
                self.tokens.release(token);
            }
        }
    }
}

impl Drop for RunHandle {
    /// The token must not leak when a caller drops the handle without
    /// waiting (a cancelled run still releases its jobslot in HM-13 terms).
    fn drop(&mut self) {
        self.release();
    }
}

/// The raw spawn plumbing: the child pid plus one receiver for the exit
/// status and one per captured stream.
type SpawnParts = (
    u32,
    mpsc::Receiver<std::io::Result<ExitStatus>>,
    mpsc::Receiver<CapturedStream>,
    mpsc::Receiver<CapturedStream>,
);

/// The first-output spawn plumbing (HM-121 A4): the child pid, the
/// pre-drain first stdout byte and the standard receiver trio.
type FirstOutputParts = (
    u32,
    Option<u8>,
    mpsc::Receiver<std::io::Result<ExitStatus>>,
    mpsc::Receiver<CapturedStream>,
    mpsc::Receiver<CapturedStream>,
);

/// One captured stream: the in-memory prefix, the spill file (when one was
/// needed and configured) and the capture failure, if any.
#[derive(Debug, Default)]
pub(crate) struct CapturedStream {
    pub(crate) bytes: Vec<u8>,
    pub(crate) spill: Option<PathBuf>,
    pub(crate) error: Option<String>,
}

/// Computes the time left to `deadline`; a fired deadline waits zero.
pub(crate) fn remaining(deadline: Instant) -> Duration {
    deadline
        .checked_duration_since(Instant::now())
        .unwrap_or(Duration::ZERO)
}

/// Maps a reaping-channel failure to the spawn diagnostic.
pub(crate) fn reap_disconnected(pid: u32) -> Diagnostic {
    ExecError::Spawn {
        tool: format!("pid {pid}"),
        detail: "the run's waiter thread disappeared before the status was reaped".to_owned(),
    }
    .diagnostic()
}

/// Maps a waiter-thread IO failure to the spawn diagnostic.
pub(crate) fn reap_io(pid: u32, error: &std::io::Error) -> Diagnostic {
    ExecError::Spawn {
        tool: format!("pid {pid}"),
        detail: format!("waiting for the child failed: {error}"),
    }
    .diagnostic()
}

/// Sends `SIGKILL` to the whole process group led by `pid`.
pub(crate) fn kill_group(pid: u32) -> Result<(), Diagnostic> {
    let raw = i32::try_from(pid).map_err(|_error| unreachable_pid(pid))?;
    let target = Pid::from_raw(raw).ok_or_else(|| unreachable_pid(pid))?;
    rustix::process::kill_process_group(target, Signal::KILL).map_err(|error| {
        ExecError::GroupKill {
            pid,
            detail: error.to_string(),
        }
        .diagnostic()
    })
}

/// The sanctioned group-kill seam for the scheduler's cancellation (HM-13
/// A4): signals `SIGKILL` to the whole process group led by `pid`, exactly
/// like [`RunHandle::kill_group`]. The scheduler registers live group ids
/// through its cancellation token and calls this on cancel; keeping the
/// kill inside `hbr-exec` preserves the single-spawn-site invariant (A1).
///
/// # Errors
///
/// The `HBR-1010` diagnostic when the kernel refuses the signal.
pub fn kill_process_group(pid: u32) -> Result<(), Diagnostic> {
    kill_group(pid)
}

/// A pid of zero cannot come from a spawned child; the type system cannot
/// see it, so this is a defensive refusal, never a runtime condition.
fn unreachable_pid(pid: u32) -> Diagnostic {
    ExecError::GroupKill {
        pid,
        detail: "pid 0 is not a spawnable group id".to_owned(),
    }
    .diagnostic()
}

/// Collects one captured stream, killing the group (`pid` leads it) to
/// close grandchild-held pipes when a deadline is present and fires.
pub(crate) fn collect_stream(
    rx: Option<mpsc::Receiver<CapturedStream>>,
    deadline: Option<Instant>,
    pid: u32,
) -> Result<CapturedStream, Diagnostic> {
    let Some(rx) = rx else {
        return Ok(CapturedStream::default());
    };
    match deadline {
        Some(deadline) => match rx.recv_timeout(remaining(deadline)) {
            Ok(captured) => Ok(captured),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // A descendant still holds the pipe: the group dies so the
                // run cannot outlive its budget.
                kill_group(pid)?;
                rx.recv().map_err(|_| reap_disconnected(pid))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(reap_disconnected(pid)),
        },
        None => rx.recv().map_err(|_| reap_disconnected(pid)),
    }
}

/// Assembles the response from the reaped status and both streams.
pub(crate) fn assemble(
    status: ExitStatus,
    stdout: CapturedStream,
    stderr: CapturedStream,
    dur: Duration,
) -> ToolResponse {
    let signal = status.signal();
    ToolResponse {
        // Killed-by-signal children have no exit code; -1 marks that
        // observationally without inventing a success.
        exit: status.code().unwrap_or(-1),
        signal,
        stdout: stdout.bytes,
        stderr: stderr.bytes,
        dur,
        stdout_spill: stdout.spill,
        stderr_spill: stderr.spill,
    }
}

/// The first-output observation (HM-121 A4): the wall nanoseconds from
/// the spawn to the child's first stdout byte, plus the completed run's
/// response. `produced_output` is honest: a child that exits silently
/// records `false`, never a fabricated duration.
#[derive(Debug, Clone)]
pub struct FirstOutput {
    /// The wall nanoseconds from the spawn to the first stdout byte.
    pub first_output_ns: u64,
    /// `true` when the child produced at least one stdout byte.
    pub produced_output: bool,
    /// The completed run's response (status and capped streams).
    pub response: ToolResponse,
}

impl RealDriver {
    /// The sanctioned first-output timing seam (HM-121 A4): spawns the
    /// request exactly like [`ToolDriver::run`] — own process group,
    /// exact env, caps, timeout, group kill — measures the wall time
    /// from before the spawn to the first byte the child writes to
    /// stdout, then drives the run to completion through the standard
    /// [`RunHandle`] path and returns the full response. The A1
    /// invariant holds: the child is spawned inside this crate, the one
    /// sanctioned `Command` site.
    ///
    /// # Errors
    ///
    /// `HBR-1011` for an empty argv, `HBR-1006` when the tool cannot be
    /// spawned, `HBR-1008` when a spill write failed mid-capture, the
    /// HM-07 A2 timeout diagnostic when the group outlives the budget.
    pub fn run_first_output(&self, req: &ToolRequest) -> Result<FirstOutput, Diagnostic> {
        if req.argv.is_empty() {
            return Err(ExecError::InvalidRequest {
                detail: "argv is empty; a request needs at least the tool name".to_owned(),
            }
            .diagnostic());
        }
        let token = self.tokens.acquire();
        let started = Instant::now();
        let spawned = Self::spawn_child_first_output(req);
        let (pid, first_byte, status_rx, stdout_rx, stderr_rx) = match spawned {
            Ok(parts) => parts,
            Err(diagnostic) => {
                if let Some(acquired) = token {
                    self.tokens.release(acquired);
                }
                return Err(diagnostic);
            }
        };
        let first_output_ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let mut handle = RunHandle {
            pid,
            status_rx,
            stdout_rx: Some(stdout_rx),
            stderr_rx: Some(stderr_rx),
            tokens: Arc::clone(&self.tokens),
            token,
            released: false,
        };
        let response = handle.wait_bounded(req.timeout, started)?;
        Ok(FirstOutput {
            first_output_ns,
            produced_output: first_byte.is_some(),
            response,
        })
    }

    /// The first-output spawn variant: identical wiring to
    /// [`Self::spawn_child`] (minus the stdin payload — the startup
    /// probes are argument-driven), except the first stdout byte is read
    /// from the raw pipe before the drain thread takes the remainder.
    fn spawn_child_first_output(req: &ToolRequest) -> Result<FirstOutputParts, Diagnostic> {
        let tool = req.argv.first().map_or("<none>", String::as_str);
        let mut command = Command::new(tool);
        command
            .args(req.argv.iter().skip(1))
            .current_dir(&req.cwd)
            .env_clear()
            .envs(&req.env)
            .process_group(0)
            .stdin(Stdio::null())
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
        // The timing read happens here, in the sanctioned zone, before
        // any drain thread: one byte or the honest `None` on EOF.
        let mut stdout_pipe = child.stdout.take();
        let first_byte = match stdout_pipe.as_mut() {
            Some(pipe) => {
                let mut first = [0_u8; 1];
                match pipe.read(&mut first) {
                    Ok(1) => Some(first[0]),
                    _ => None,
                }
            }
            None => None,
        };
        let stdout_rx = drain_stdout(stdout_pipe, req);
        let stderr_rx = drain_stderr(child.stderr.take(), req);
        let (status_tx, status_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = status_tx.send(child.wait());
        });
        Ok((pid, first_byte, status_rx, stdout_rx, stderr_rx))
    }
}

impl RealDriver {
    /// Spawns the request's child into its own process group and returns
    /// the cancellable handle. The caller drives it to completion with
    /// [`RunHandle::wait`] or cancels with [`RunHandle::kill_group`].
    ///
    /// # Errors
    ///
    /// `HBR-1011` for an empty argv, `HBR-1006` when the tool cannot be
    /// spawned, `HBR-1009` when the stdin payload cannot be delivered
    /// (reported through the same spawn path, before the wait).
    pub fn spawn(&self, req: &ToolRequest) -> Result<RunHandle, Diagnostic> {
        if req.argv.is_empty() {
            return Err(ExecError::InvalidRequest {
                detail: "argv is empty; a request needs at least the tool name".to_owned(),
            }
            .diagnostic());
        }
        // Admission hook first (HM-13): the jobslot is held for the whole
        // run, through cancellation, until the wait settles or the handle
        // drops.
        let token = self.tokens.acquire();
        match Self::spawn_child(req) {
            Ok((pid, status_rx, stdout_rx, stderr_rx)) => Ok(RunHandle {
                pid,
                status_rx,
                stdout_rx: Some(stdout_rx),
                stderr_rx: Some(stderr_rx),
                tokens: self.tokens.clone(),
                token,
                released: false,
            }),
            Err(diagnostic) => {
                if let Some(acquired) = token {
                    self.tokens.release(acquired);
                }
                Err(diagnostic)
            }
        }
    }

    /// Builds and starts the child, wiring the drain and waiter threads.
    fn spawn_child(req: &ToolRequest) -> Result<SpawnParts, Diagnostic> {
        let tool = req.argv.first().map_or("<none>", String::as_str);
        let mut command = Command::new(tool);
        command
            .args(req.argv.iter().skip(1))
            .current_dir(&req.cwd)
            .env_clear()
            .envs(&req.env)
            // The child leads its own group (HM-07 A2): the group id is the
            // child's pid, so one signal reaches every descendant.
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
        // The stdin writer runs on its own thread: a child that exits
        // without reading its stdin would otherwise deadlock the spawn.
        if let (Some(payload), Some(stdin)) = (req.stdin.clone(), child.stdin.take()) {
            std::thread::spawn(move || {
                let mut stdin = stdin;
                // A failed write means the child exited early; the outcome
                // is observed through the exit status, so the writer stays
                // best-effort by design.
                let _ = stdin.write_all(&payload);
            });
        }
        let stdout_rx = drain_stdout(child.stdout.take(), req);
        let stderr_rx = drain_stderr(child.stderr.take(), req);
        let (status_tx, status_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = status_tx.send(child.wait());
        });
        Ok((pid, status_rx, stdout_rx, stderr_rx))
    }
}

/// Spawns the drain thread for stdout: it accumulates up to the cap, spills
/// the remainder when a `spill_dir` is configured and sends the result once
/// the pipe hits EOF.
fn drain_stdout(pipe: Option<ChildStdout>, req: &ToolRequest) -> mpsc::Receiver<CapturedStream> {
    drain(
        pipe,
        req.limits.stdout_max_bytes,
        &req.tag,
        true,
        req.limits.spill_dir.as_deref(),
    )
}

/// The stderr twin of [`drain_stdout`].
fn drain_stderr(pipe: Option<ChildStderr>, req: &ToolRequest) -> mpsc::Receiver<CapturedStream> {
    drain(
        pipe,
        req.limits.stderr_max_bytes,
        &req.tag,
        false,
        req.limits.spill_dir.as_deref(),
    )
}

/// The generic drain: reads until EOF, keeps the capped prefix, spills the
/// remainder into `<spill_dir>/<tag>.{stdout|stderr}.spill`.
pub(crate) fn drain<R: Read + Send + 'static>(
    pipe: Option<R>,
    cap: usize,
    tag: &str,
    is_stdout: bool,
    spill_dir: Option<&Path>,
) -> mpsc::Receiver<CapturedStream> {
    let (tx, rx) = mpsc::channel();
    if let Some(pipe) = pipe {
        let tag = spill_stem(tag);
        let stream_name = if is_stdout { "stdout" } else { "stderr" };
        let spill_dir = spill_dir.map(Path::to_path_buf);
        std::thread::spawn(move || {
            let mut reader = pipe;
            let mut captured = CapturedStream::default();
            let mut writer: Option<std::fs::File> = None;
            let mut buffer = [0u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => {
                        let chunk = &buffer[..read];
                        let kept = captured.bytes.len();
                        if kept < cap {
                            let take = (cap - kept).min(chunk.len());
                            captured.bytes.extend_from_slice(&chunk[..take]);
                            if take < chunk.len() {
                                // The spill file opens with the capped
                                // prefix so it always holds the full
                                // stream, then keeps appending the
                                // remainder.
                                let prefix = captured.bytes.clone();
                                writer = spill(
                                    &mut captured,
                                    writer,
                                    &prefix,
                                    spill_dir.as_deref(),
                                    &tag,
                                    stream_name,
                                );
                                writer = spill(
                                    &mut captured,
                                    writer,
                                    &chunk[take..],
                                    spill_dir.as_deref(),
                                    &tag,
                                    stream_name,
                                );
                            }
                        } else {
                            writer = spill(
                                &mut captured,
                                writer,
                                chunk,
                                spill_dir.as_deref(),
                                &tag,
                                stream_name,
                            );
                        }
                    }
                    Err(error) => {
                        captured.error = Some(error.to_string());
                        break;
                    }
                }
            }
            let _ = tx.send(captured);
        });
    } else {
        let _ = tx.send(CapturedStream::default());
    }
    rx
}

/// Opens (or continues) the spill file and appends the beyond-cap bytes.
fn spill(
    captured: &mut CapturedStream,
    writer: Option<std::fs::File>,
    chunk: &[u8],
    spill_dir: Option<&Path>,
    tag: &str,
    stream_name: &str,
) -> Option<std::fs::File> {
    let Some(spill_dir) = spill_dir else {
        // No spill directory: the beyond-cap bytes are truncated (the
        // capped prefix is all the response keeps).
        return writer;
    };
    let mut writer = writer.or_else(|| {
        let path = spill_dir.join(format!("{tag}.{stream_name}.spill"));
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
        && let Err(source) = file.write_all(chunk)
    {
        captured.error = Some(source.to_string());
    }
    writer
}

/// The spill file stem: the request tag with non-alphanumerics flattened,
/// so the name is stable and filesystem-safe.
pub(crate) fn spill_stem(tag: &str) -> String {
    tag.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}
