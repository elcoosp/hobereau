//! The [`RealDriver`] (HM-07): the only place in the workspace that calls
//! `std::process::Command` (repository test A1). Children are spawned as
//! their own process group, reads are capped with spill-to-file, stdin is
//! fed from the request, and a timed-out child is killed together with its
//! whole process group (HM-07 A2).

use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use hbr_diag::Diagnostic;
use rustix::process::{Pid, Signal, kill_process_group};

use crate::driver::{JobHook, JobToken, RunningChild, RunningTool, ToolDriver, WAIT_POLL};
use crate::error::ExecError;
use crate::model::{OutputLimits, ToolRequest, ToolResponse};

/// The process-spawning driver (HM-07). The child environment is exactly
/// `req.env` — the command environment is cleared before the whitelist is
/// applied, so nothing leaks by accident (HM-07 A3). The optional
/// [`JobHook`] acquires one scheduler token per running tool (HM-13).
#[derive(Default)]
pub struct RealDriver {
    job_hook: Option<JobHook>,
}

impl fmt::Debug for RealDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealDriver")
            .field("job_hook", &self.job_hook.is_some())
            .finish()
    }
}

/// One capture thread's failure mode: the stream read failed, or the
/// overflow spill write failed. Success carries the bytes as the closure's
/// `Ok`, so this enum has no success variant.
enum Captured {
    ReadFailed(io::Error),
    SpillFailed { path: PathBuf, source: io::Error },
}

impl RealDriver {
    /// Creates the driver.
    #[must_use]
    pub const fn new() -> Self {
        RealDriver { job_hook: None }
    }

    /// Installs the scheduler token hook (HM-13): called once per started
    /// tool; the returned guard is dropped exactly when the invocation
    /// completes.
    #[must_use]
    pub fn with_job_hook(mut self, hook: JobHook) -> Self {
        self.job_hook = Some(hook);
        self
    }

    /// The sanitized spill file stem for a tag: tag characters outside
    /// `[A-Za-z0-9._-]` collapse to `_`; an empty tag becomes `tool`.
    fn spill_stem(tag: &str) -> String {
        let sanitized: String = tag
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if sanitized.is_empty() {
            "tool".to_owned()
        } else {
            sanitized
        }
    }

    /// The spill path for one stream under the policy's spill directory.
    fn spill_path(limits: &OutputLimits, tag: &str, stream: &str) -> Option<PathBuf> {
        let dir = limits.spill_dir()?;
        Some(dir.join(format!("{}.{}", Self::spill_stem(tag), stream)))
    }

    /// Reads one stream to the end, keeping the first `cap` bytes in the
    /// response and spilling overflow into `spill` (P2: never silently
    /// skip — capped policies always carry a spill directory, and the
    /// unlimited cap can never overflow).
    fn capture(
        mut reader: impl Read,
        cap: usize,
        spill: Option<&Path>,
    ) -> Result<Vec<u8>, Captured> {
        let mut head = Vec::new();
        let mut overflow_file: Option<std::fs::File> = None;
        let mut chunk = [0_u8; 8192];
        loop {
            let read = reader.read(&mut chunk).map_err(Captured::ReadFailed)?;
            if read == 0 {
                return Ok(head);
            }
            let take = cap.saturating_sub(head.len()).min(read);
            head.extend_from_slice(&chunk[..take]);
            if take == read {
                continue;
            }
            // Overflow: every remaining byte goes to the spill file. The
            // spill directory is guaranteed by `OutputLimits::capped` and
            // the unlimited cap never reaches this branch.
            let Some(path) = spill else {
                continue;
            };
            if overflow_file.is_none() {
                if let Some(parent) = path.parent() {
                    let _ignored = std::fs::create_dir_all(parent);
                }
                overflow_file =
                    Some(
                        std::fs::File::create(path).map_err(|source| Captured::SpillFailed {
                            path: path.to_path_buf(),
                            source,
                        })?,
                    );
            }
            let file = overflow_file
                .as_mut()
                .expect("the spill file was created above");
            file.write_all(&chunk[take..read])
                .map_err(|source| Captured::SpillFailed {
                    path: path.to_path_buf(),
                    source,
                })?;
        }
    }

    /// Joins one capture thread, mapping read/spill failures to their
    /// registered diagnostics.
    fn join_capture(
        thread: Option<JoinHandle<Result<Vec<u8>, Captured>>>,
        stream: &str,
        tool: &str,
    ) -> Result<Vec<u8>, Diagnostic> {
        let Some(thread) = thread else {
            return Ok(Vec::new());
        };
        match thread.join() {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(Captured::ReadFailed(source))) => Err(ExecError::Capture {
                stream: stream.to_owned(),
                source,
            }
            .diagnostic()
            .with_context("tool", tool)),
            Ok(Err(Captured::SpillFailed { path, source })) => {
                Err(ExecError::SpillWrite { path, source }.diagnostic())
            }
            Err(_) => Err(ExecError::Capture {
                stream: stream.to_owned(),
                source: io::Error::other("capture thread panicked"),
            }
            .diagnostic()
            .with_context("tool", tool)),
        }
    }

    /// The Unix group kill: `kill(-pgid, SIGKILL)` through the audited
    /// rustix leaf (ADR-0005), since the child is its own group leader.
    fn kill_group_unix(pid: u32, tool: &str) -> Result<(), Diagnostic> {
        #[cfg(unix)]
        {
            let raw = i32::try_from(pid).map_err(|_| {
                ExecError::Kill {
                    tool: tool.to_owned(),
                    detail: format!("pid {pid} does not fit the kernel pid type"),
                }
                .diagnostic()
            })?;
            let Some(pid) = Pid::from_raw(raw) else {
                return Err(ExecError::Kill {
                    tool: tool.to_owned(),
                    detail: format!("pid {pid} is not a valid kill target"),
                }
                .diagnostic());
            };
            kill_process_group(pid, Signal::KILL).map_err(|source| {
                ExecError::Kill {
                    tool: tool.to_owned(),
                    detail: format!("kill(-{raw}, SIGKILL) failed: {source}"),
                }
                .diagnostic()
            })
        }
        #[cfg(not(unix))]
        {
            let _ = (pid, tool);
            Err(ExecError::Kill {
                tool: tool.to_owned(),
                detail: "process groups are unavailable on this platform".to_owned(),
            }
            .diagnostic())
        }
    }
}

impl ToolDriver for RealDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        self.spawn(req)?.wait()
    }

    fn spawn(&self, req: &ToolRequest) -> Result<RunningTool, Diagnostic> {
        let tool = req.argv.first().map_or("", String::as_str);
        if req.argv.is_empty() || tool.is_empty() {
            return Err(ExecError::invalid_request(format!(
                "argv must name a tool; got {} segments",
                req.argv.len()
            ))
            .diagnostic());
        }

        // The scheduler token spans the invocation: acquired here, stored
        // in the handle, dropped when the handle is consumed.
        let job_token: Option<Box<dyn JobToken>> = self.job_hook.as_ref().map(|hook| hook(req));

        let mut command = Command::new(tool);
        command
            .args(req.argv.iter().skip(1))
            .current_dir(&req.cwd)
            .env_clear()
            .envs(&req.env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.stdin(if req.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        // The child becomes its own group leader, so the timeout kill can
        // reach grandchildren (swiftc frontends and friends) via the group
        // id; the pid is the group id by construction.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }

        let mut child = command.spawn().map_err(|source| {
            if source.kind() == io::ErrorKind::NotFound {
                ExecError::tool_missing(
                    tool,
                    format!("could not spawn from cwd {}: {source}", req.cwd.display()),
                )
                .diagnostic()
            } else {
                ExecError::Spawn {
                    tool: tool.to_owned(),
                    source,
                }
                .diagnostic()
            }
        })?;

        let started = Instant::now();
        let stdout = child.stdout.take().map(|stream| {
            let cap = req.limits.cap_stdout();
            let spill = Self::spill_path(&req.limits, &req.tag, "stdout");
            std::thread::spawn(move || Self::capture(stream, cap, spill.as_deref()))
        });
        let stderr = child.stderr.take().map(|stream| {
            let cap = req.limits.cap_stderr();
            let spill = Self::spill_path(&req.limits, &req.tag, "stderr");
            std::thread::spawn(move || Self::capture(stream, cap, spill.as_deref()))
        });
        let stdin_writer = req.stdin.clone().map(|bytes| {
            let mut pipe = child.stdin.take().expect("stdin was piped");
            std::thread::spawn(move || {
                // A child that exits before reading its stdin is the
                // common benign case: broken pipes are not errors.
                match pipe.write_all(&bytes) {
                    Ok(()) => None,
                    Err(source) if source.kind() == io::ErrorKind::BrokenPipe => None,
                    Err(source) => Some(source),
                }
            })
        });

        Ok(RunningTool::live(Box::new(LiveChild {
            child,
            tool: tool.to_owned(),
            stdout,
            stderr,
            stdin_writer,
            timeout: req.timeout,
            started,
            job_token,
        })))
    }
}

/// The live child owned by a [`RunningTool`] until `wait` consumes it.
struct LiveChild {
    child: Child,
    tool: String,
    stdout: Option<JoinHandle<Result<Vec<u8>, Captured>>>,
    stderr: Option<JoinHandle<Result<Vec<u8>, Captured>>>,
    stdin_writer: Option<JoinHandle<Option<io::Error>>>,
    timeout: Option<Duration>,
    started: Instant,
    job_token: Option<Box<dyn JobToken>>,
}

impl Drop for LiveChild {
    fn drop(&mut self) {
        // The scheduler token releases exactly here (HM-13 jobserver seam):
        // dropping `job_token` is the release point, whether the handle was
        // consumed by `wait` or dropped unwaited on an error path.
        self.job_token.take();
    }
}

impl RunningChild for LiveChild {
    fn id(&self) -> Option<u32> {
        Some(self.child.id())
    }

    fn kill_group(&self) -> Result<(), Diagnostic> {
        let pid = self.child.id();
        RealDriver::kill_group_unix(pid, &self.tool)
    }

    fn wait(mut self: Box<Self>) -> Result<ToolResponse, Diagnostic> {
        let tool = self.tool.clone();
        let deadline = self.timeout.map(|timeout| self.started + timeout);
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        // Kill the whole group (A2), reap the leader, and
                        // report the typed timeout diagnostic; the partial
                        // captures are dropped with the invocation.
                        self.kill_group()?;
                        let _reaped = self.child.wait();
                        let _ = RealDriver::join_capture(self.stdout.take(), "stdout", &tool);
                        let _ = RealDriver::join_capture(self.stderr.take(), "stderr", &tool);
                        return Err(ExecError::Timeout {
                            secs: self.timeout.map_or(0.0, |timeout| timeout.as_secs_f64()),
                            tool: tool.clone(),
                        }
                        .diagnostic()
                        .with_context("tool", tool));
                    }
                    std::thread::sleep(WAIT_POLL);
                }
                Err(source) => {
                    return Err(ExecError::Wait { tool, source }.diagnostic());
                }
            }
        };
        let dur = self.started.elapsed();
        let stdin_error = self
            .stdin_writer
            .take()
            .and_then(|thread| thread.join().ok())
            .flatten();
        if let Some(source) = stdin_error {
            return Err(ExecError::Stdin { tool, source }.diagnostic());
        }
        let stdout = RealDriver::join_capture(self.stdout.take(), "stdout", &tool)?;
        let stderr = RealDriver::join_capture(self.stderr.take(), "stderr", &tool)?;
        Ok(ToolResponse {
            exit: status.code().unwrap_or(-1),
            signal: status_signal(status),
            stdout,
            stderr,
            dur,
        })
    }
}

/// The terminating signal of a Unix exit status, if any.
fn status_signal(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        status.signal()
    }
    #[cfg(not(unix))]
    {
        None
    }
}
