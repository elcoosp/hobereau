//! The `hbr-exec` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1006`…`HBR-1015`, append-only registry blocks for hbr-exec).

use std::io;
use std::path::PathBuf;

use hbr_diag::codes;
use hbr_diag::{Code, Diagnostic};

// The diagnostic codes for this crate are the codegen constants generated
// from crates/hbr-diag/registry.toml (HM-06 A1: adding a code requires
// editing only the registry; `cargo xtask codegen` regenerates constants).

/// Errors raised by `hbr-exec` operations. Every variant maps to a
/// registered HBR code via [`ExecError::diagnostic`] (§8 convention).
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    /// A request cannot name a tool (empty argv or empty program).
    #[error("tool request is invalid: {detail}")]
    InvalidRequest {
        /// What made the request invalid.
        detail: String,
    },
    /// The spawn syscall failed for a reason other than a missing binary.
    #[error("tool spawn failed: {tool}")]
    Spawn {
        /// The tool that was being spawned.
        tool: String,
        /// The underlying OS error.
        #[source]
        source: io::Error,
    },
    /// The tool binary does not exist (spawn returned `NotFound`).
    #[error("required tool not found: {tool}")]
    ToolMissing {
        /// The missing tool.
        tool: String,
        /// What exactly was attempted.
        detail: String,
    },
    /// The child exceeded its timeout and was killed together with its
    /// whole process group (HM-07 A2).
    #[error(
        "tool exceeded its timeout and was killed with its process group: {tool} after {secs}s"
    )]
    Timeout {
        /// The tool that hung.
        tool: String,
        /// The configured timeout in seconds.
        secs: f64,
    },
    /// A `HBR_*` key was refused while building the tool environment
    /// (HM-07 scope: "HBR_* never leaks").
    #[error("environment variable is refused by the policy: {key}")]
    EnvPolicyViolation {
        /// The refused key.
        key: String,
    },
    /// Overflow bytes could not be spilled past an output cap.
    #[error("output spill write failed: {path}")]
    SpillWrite {
        /// The spill file that failed.
        path: PathBuf,
        /// The underlying OS error.
        #[source]
        source: io::Error,
    },
    /// Writing the request stdin to the child failed (the child died
    /// before reading is the common benign case and is not an error).
    #[error("writing the request stdin failed: {tool}")]
    Stdin {
        /// The tool whose stdin pipe failed.
        tool: String,
        /// The underlying OS error.
        #[source]
        source: io::Error,
    },
    /// Capturing a stream or the exit status failed while the child ran.
    #[error("capturing tool output failed: {stream}")]
    Capture {
        /// Which stream failed (`stdout`, `stderr`).
        stream: String,
        /// The underlying OS error.
        #[source]
        source: io::Error,
    },
    /// The whole-group kill failed on a live child.
    #[error("killing the tool process group failed: {tool}")]
    Kill {
        /// The tool that could not be killed.
        tool: String,
        /// What exactly was attempted.
        detail: String,
    },
    /// Waiting for the reaped child failed.
    #[error("waiting for the tool child failed: {tool}")]
    Wait {
        /// The tool that could not be reaped.
        tool: String,
        /// The underlying OS error.
        #[source]
        source: io::Error,
    },
}

impl ExecError {
    /// Builds the invalid-request error.
    #[must_use]
    pub fn invalid_request(detail: impl Into<String>) -> Self {
        ExecError::InvalidRequest {
            detail: detail.into(),
        }
    }

    /// Builds the missing-tool error.
    #[must_use]
    pub fn tool_missing(tool: impl Into<String>, detail: impl Into<String>) -> Self {
        ExecError::ToolMissing {
            tool: tool.into(),
            detail: detail.into(),
        }
    }

    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`, the
    /// hbr-exec block `HBR-1006..1099`): `HBR-1006` invalid request,
    /// `HBR-1007` spawn failed, `HBR-1008` tool missing, `HBR-1009`
    /// timeout group killed, `HBR-1010` env policy violation, `HBR-1011`
    /// spill write failed, `HBR-1012` stdin failed, `HBR-1013` capture
    /// failed, `HBR-1014` kill failed, `HBR-1015` wait failed.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            ExecError::InvalidRequest { detail } => (
                codes::EXEC_INVALID_REQUEST,
                format!("tool request is invalid: {detail}"),
                "build the ToolRequest with a non-empty argv whose first segment names the tool",
            ),
            ExecError::Spawn { tool, .. } => (
                codes::EXEC_SPAWN_FAILED,
                format!("tool spawn failed: {tool}"),
                "check that the tool directory exists and the binary is executable under the \
                 constructed PATH",
            ),
            ExecError::ToolMissing { tool, .. } => (
                codes::EXEC_TOOL_MISSING,
                format!("required tool not found: {tool}"),
                "run hobereau doctor for the per-check report; install or point DEVELOPER_DIR at \
                 the toolchain providing the tool",
            ),
            ExecError::Timeout { tool, secs } => (
                codes::EXEC_TIMEOUT_GROUP_KILLED,
                format!(
                    "tool exceeded its timeout and was killed with its process group: {tool} \
                     after {secs}s"
                ),
                "raise the request timeout or inspect the tool log for the step that hung",
            ),
            ExecError::EnvPolicyViolation { key } => (
                codes::EXEC_ENV_POLICY_VIOLATION,
                format!("environment variable is refused by the policy: {key}"),
                "keep build-relevant values inside the whitelist fields; HBR_* keys never enter \
                 a tool environment",
            ),
            ExecError::SpillWrite { path, .. } => (
                codes::EXEC_SPILL_WRITE_FAILED,
                format!("output spill write failed: {}", path.display()),
                "check that the spill directory is writable and has free space",
            ),
            ExecError::Stdin { tool, .. } => (
                codes::EXEC_STDIN_FAILED,
                format!("writing the request stdin failed: {tool}"),
                "check that the tool reads its stdin before exiting; report a bug if a healthy \
                 tool hits this",
            ),
            ExecError::Capture { stream, .. } => (
                codes::EXEC_CAPTURE_FAILED,
                format!("capturing tool output failed: {stream}"),
                "report a bug with the tool log; the capture pipe must stay open while the child \
                 runs",
            ),
            ExecError::Kill { tool, .. } => (
                codes::EXEC_KILL_FAILED,
                format!("killing the tool process group failed: {tool}"),
                "check the process still exists; report a bug if the group kill fails on a live \
                 child",
            ),
            ExecError::Wait { tool, .. } => (
                codes::EXEC_WAIT_FAILED,
                format!("waiting for the tool child failed: {tool}"),
                "report a bug with the tool log; a reaped child must yield an exit status",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation).with_context("origin", "hbr-exec")
    }
}
