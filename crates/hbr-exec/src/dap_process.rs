//! The DAP process seam (HM-90): the sanctioned spawn site for the
//! long-running `lldb-dap` bridge. HM-07 A1 keeps every
//! `std::process::Command` site inside this crate; the DAP bridge is the
//! second live-child shape (besides [`crate::real::RealDriver`]'s
//! run-to-completion capture) — the adapter drives the child's piped
//! stdio byte-wise, so the site lives here with its own process-group
//! contract (the child rides its own group, the adapter kills it on
//! drop via [`DapProcess::kill_group`]).

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use hbr_diag::{Code, Diagnostic};

/// A live, piped-stdio child the DAP adapter drives byte-wise.
pub struct DapProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
    buffer: Vec<u8>,
}

impl DapProcess {
    /// Spawns the debugger over piped stdio (`argv[0]` is the binary;
    /// the request itself is invalid when the argv is empty —
    /// `HBR-1011`'s shape carried by this seam's diagnostics).
    ///
    /// # Errors
    ///
    /// The `HBR-1006`-family diagnostic when the binary is missing or
    /// the kernel refuses the spawn (the toolchain lane is the only
    /// host that carries `lldb-dap`).
    pub fn spawn(argv: &[String]) -> Result<Self, Diagnostic> {
        if argv.is_empty() {
            return Err(Diagnostic::new(
                Code::new(1009),
                "the DAP debugger argv is empty".to_owned(),
                "plan the argv with the debugger binary first (the adapter's argv0 \
                 rides the toolchain lane)"
                    .to_owned(),
            ));
        }
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|error| {
            Diagnostic::new(
                Code::new(1006),
                format!("{} failed to spawn: {error}", argv[0]),
                "the DAP bridge delegates to the toolchain's debugger binary; run the \
             flow on a host whose toolchain carries it"
                    .to_owned(),
            )
        })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        Ok(Self {
            child,
            stdin,
            stdout,
            buffer: Vec::new(),
        })
    }

    /// Writes one framed message body to the debugger's stdin.
    ///
    /// # Errors
    ///
    /// The `HBR-1006`-family diagnostic when the pipe refuses (the child
    /// exited or closed its stdin).
    pub fn send(&mut self, frame: &[u8]) -> Result<(), Diagnostic> {
        let stdin = self.stdin.as_mut().ok_or_else(|| {
            Diagnostic::new(
                Code::new(1006),
                "the debugger's stdin is closed".to_owned(),
                "the child exited or closed its stdin; rerun the debug session".to_owned(),
            )
        })?;
        stdin.write_all(frame).map_err(|error| {
            Diagnostic::new(
                Code::new(1006),
                format!("the debugger's stdin does not write: {error}"),
                "the child exited mid-session; rerun the debug session".to_owned(),
            )
        })
    }

    /// Reads the next complete `Content-Length` frame from the
    /// debugger's stdout (blocking), or `None` when the child closed the
    /// stream.
    ///
    /// # Errors
    ///
    /// The `HBR-1006`-family diagnostic when the stream does not read.
    pub fn recv_frame(&mut self) -> Result<Option<Vec<u8>>, Diagnostic> {
        let stdout = self.stdout.as_mut().ok_or_else(|| {
            Diagnostic::new(
                Code::new(1006),
                "the debugger's stdout is closed".to_owned(),
                "the child exited or closed its stdout; rerun the debug session".to_owned(),
            )
        })?;
        loop {
            if let Some(position) = self.buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&self.buffer[..position]).to_string();
                let length: Option<usize> = header.lines().find_map(|line| {
                    let (name, value) = line.split_once(": ")?;
                    (name == "Content-Length").then(|| value.trim().parse().ok())?
                });
                let Some(length) = length else {
                    return Err(Diagnostic::new(
                        Code::new(1009),
                        "the frame header carries no Content-Length".to_owned(),
                        "the base protocol frames every message with a Content-Length \
                         header; verify the peer's bytes"
                            .to_owned(),
                    ));
                };
                let body_start = position + 4;
                if self.buffer.len() < body_start + length {
                    continue_fill(stdout, &mut self.buffer)?;
                    continue;
                }
                let body = self.buffer[body_start..body_start + length].to_vec();
                self.buffer.drain(..body_start + length);
                return Ok(Some(body));
            }
            if !continue_fill(stdout, &mut self.buffer)? {
                return Ok(None);
            }
        }
    }

    /// Kills the child's process group (the detach contract).
    ///
    /// # Errors
    ///
    /// The `HBR-1010`-family diagnostic when the kernel refuses.
    pub fn kill_group(&self) -> Result<(), Diagnostic> {
        crate::real::kill_process_group(self.child.id())
    }
}

/// Reads one chunk into `buffer`; returns `false` at end of stream.
fn continue_fill(stdout: &mut ChildStdout, buffer: &mut Vec<u8>) -> Result<bool, Diagnostic> {
    let mut chunk = [0u8; 4096];
    let read = stdout.read(&mut chunk).map_err(|error| {
        Diagnostic::new(
            Code::new(1006),
            format!("the debugger's stdout does not read: {error}"),
            "the child exited mid-frame; rerun the debug session".to_owned(),
        )
    })?;
    if read == 0 {
        return Ok(false);
    }
    buffer.extend_from_slice(&chunk[..read]);
    Ok(true)
}
