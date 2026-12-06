//! The `RealDriver` (docs/ARCHITECTURE.md §5.4, §12 HM-06): the only crate
//! besides hbr-fs' reflink helper allowed to call `std::process::Command`.
//! It spawns the requested argv with the request's scrubbed env and cwd and
//! captures the exit status plus both streams.

use std::process::Command;

use hbr_diag::{Code, Diagnostic};
use hbr_fixtures::{ToolDriver, ToolRequest, ToolResponse};

use crate::error::codes;

/// The process-spawning driver. Trusts `req.env` to come from the §6
/// scrubber ([`crate::env::ToolEnv`]) and additionally clears the inherited
/// environment before applying it, so nothing leaks by accident.
#[derive(Debug, Default)]
pub struct RealDriver;

impl RealDriver {
    /// Creates the driver.
    #[must_use]
    pub const fn new() -> Self {
        RealDriver
    }

    fn unavailable(tool: &str, detail: String) -> Diagnostic {
        let error_text = detail;
        Diagnostic::new(
            Code::new(codes::MISSING_TOOL),
            format!("required tool is unavailable: {tool}"),
            "check that the tool exists under the active toolchain's usr/bin; run hobereau \
             doctor for the per-check report",
        )
        .with_context("origin", "hbr-toolchain")
        .with_context("tool", tool)
        .with_context("detail", error_text)
    }
}

impl ToolDriver for RealDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let tool = req.argv.first().map_or("<none>", String::as_str);
        let mut command = Command::new(tool);
        command
            .args(req.argv.iter().skip(1))
            .current_dir(&req.cwd)
            .env_clear()
            .envs(&req.env);
        let output = command.output().map_err(|source| {
            Self::unavailable(
                tool,
                format!("could not spawn from cwd {}: {source}", req.cwd.display()),
            )
        })?;
        Ok(ToolResponse {
            // Killed-by-signal children have no exit code; -1 marks that
            // observationally without inventing a success.
            exit: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }
}
