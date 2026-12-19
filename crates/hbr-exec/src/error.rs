//! The `hbr-exec` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1006`…`HBR-1012`, docs/ARCHITECTURE.md §8). The constants come
//! from the generated `hbr_diag::codes` module (HM-06 codegen): adding a
//! code requires editing only the append-only registry.

use std::path::PathBuf;

use hbr_diag::{Code, Diagnostic};

/// Errors raised by `hbr-exec` operations. Every variant maps to a
/// registered HBR code via [`ExecError::diagnostic`] (§8 convention).
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    /// The tool binary could not be spawned (missing, unreadable, or the
    /// exec itself failed).
    #[error("required tool failed to spawn: {tool}")]
    Spawn {
        /// The tool name (`argv[0]`).
        tool: String,
        /// What exactly was attempted and what the OS reported.
        detail: String,
    },
    /// The run exceeded its timeout; the whole process group was killed
    /// before this diagnostic was returned.
    #[error("tool exceeded its timeout: {tool}")]
    Timeout {
        /// The tool name (`argv[0]`).
        tool: String,
        /// The timeout that fired and what was killed.
        detail: String,
    },
    /// Writing a spilled full stream to the configured `spill_dir` failed.
    #[error("output spill write failed: {path}")]
    Spill {
        /// The spill file that could not be written.
        path: PathBuf,
        /// What exactly failed.
        detail: String,
    },
    /// Writing the stdin payload to the child failed (the child usually
    /// exited before reading all of it).
    #[error("tool stdin write failed: {tool}")]
    Stdin {
        /// The tool name (`argv[0]`).
        tool: String,
        /// What exactly failed.
        detail: String,
    },
    /// Killing a timed-out child's process group failed.
    #[error("process group kill failed for pid {pid}")]
    GroupKill {
        /// The process group id (the direct child's pid) that survived.
        pid: u32,
        /// What exactly the OS reported.
        detail: String,
    },
    /// The request itself is invalid (empty argv) and no spawn was
    /// attempted.
    #[error("tool request is invalid: {detail}")]
    InvalidRequest {
        /// What makes the request unusable.
        detail: String,
    },
    /// A recorded build manifest (HM-40, ADR-0018: the llbuild manifest
    /// inside the build description bundle) does not parse into tool
    /// invocations — a non-JSON document, a missing `commands` section,
    /// or a `shell` command without a non-empty string `args` array.
    #[error("build manifest is invalid: {detail}")]
    ManifestInvalid {
        /// What exactly failed and where.
        detail: String,
    },
}

impl ExecError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-1006` spawn, `HBR-1007` timeout, `HBR-1008` spill,
    /// `HBR-1009` stdin, `HBR-1010` group kill, `HBR-1011` invalid
    /// request, `HBR-1012` manifest invalid.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            ExecError::Spawn { tool, detail } => (
                hbr_diag::codes::EXEC_SPAWN,
                format!("required tool failed to spawn: {tool}"),
                "check that the tool exists under the active toolchain's usr/bin; run hobereau \
                 doctor for the per-check report",
                format!("tool {tool}: {detail}"),
            ),
            ExecError::Timeout { tool, detail } => (
                hbr_diag::codes::EXEC_TIMEOUT,
                format!("tool exceeded its timeout: {tool}"),
                "raise the request timeout for slow tools, or fix the tool hang; the whole \
                 process group was killed",
                format!("tool {tool}: {detail}"),
            ),
            ExecError::Spill { path, detail } => (
                hbr_diag::codes::EXEC_SPILL,
                format!("output spill write failed: {}", path.display()),
                "check that the configured spill directory exists and is writable under the \
                 cache tmp root",
                format!("path {}: {detail}", path.display()),
            ),
            ExecError::Stdin { tool, detail } => (
                hbr_diag::codes::EXEC_STDIN,
                format!("tool stdin write failed: {tool}"),
                "check that the tool reads stdin before exiting, or drop the stdin payload \
                 from the request",
                format!("tool {tool}: {detail}"),
            ),
            ExecError::GroupKill { pid, detail } => (
                hbr_diag::codes::EXEC_GROUP_KILL,
                format!("process group kill failed for pid {pid}"),
                "report a bug: the timed-out process group could not be signalled and may \
                 still be running",
                detail.clone(),
            ),
            ExecError::InvalidRequest { detail } => (
                hbr_diag::codes::EXEC_INVALID_REQUEST,
                format!("tool request is invalid: {detail}"),
                "build requests through the ToolRequest constructor so argv is never empty",
                detail.clone(),
            ),
            ExecError::ManifestInvalid { detail } => (
                hbr_diag::codes::EXEC_MANIFEST_INVALID,
                format!("build manifest is invalid: {detail}"),
                "regenerate the capture with `cargo xtask argv-oracle refresh` on a macOS host \
                 with Xcode (ADR-0018); the recorded manifest must carry the llbuild commands \
                 section with string args arrays",
                detail.clone(),
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-exec")
            .with_context("detail", detail)
    }
}
