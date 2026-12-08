//! The `hbr-cli` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0901`…`HBR-0906`, the append-only registry 09xx block, HM-30).
//! Diagnostics raised by the workspace crates ride through unchanged in
//! [`CliError::Failure`] — the registry code is theirs. `HBR-0903`
//! (verify mirror) stays registered from the pre-HM-30 surface; the
//! verify command lands with HM-31 and will consume it again — codes are
//! never removed or reused.

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0901`: the `hobereau.toml` manifest is missing or invalid.
    pub const MANIFEST_INVALID: u16 = 901;
    /// `HBR-0902`: the build orchestration failed (package lowering,
    /// source materialization, request assembly).
    pub const ORCHESTRATION: u16 = 902;
    /// `HBR-0904`: the clean command failed to remove repo state.
    pub const CLEAN_FAILED: u16 = 904;
    /// `HBR-0905`: the CLI usage is invalid (exit code 2).
    pub const USAGE: u16 = 905;
    /// `HBR-0906`: a cache command (stats/gc/verify) failed.
    pub const CACHE_FAILED: u16 = 906;
}

/// Errors raised by the `hobereau` CLI while wiring the workspace crates.
/// Every variant maps to a registered HBR code via [`CliError::diagnostic`]
/// (A.10 convention).
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// The `hobereau.toml` manifest is invalid (`HBR-0901`).
    #[error("hobereau.toml is invalid: {detail}")]
    ManifestInvalid {
        /// What the manifest loader rejected.
        detail: String,
    },
    /// The build orchestration failed (`HBR-0902`): package lowering,
    /// source materialization, toolchain probing or request assembly.
    #[error("build orchestration failed: {detail}")]
    Orchestration {
        /// What the wiring could not do.
        detail: String,
    },
    /// The clean command failed (`HBR-0904`).
    #[error("clean failed: {detail}")]
    CleanFailed {
        /// What could not be removed.
        detail: String,
    },
    /// The CLI usage is invalid (`HBR-0905`, exit code 2).
    #[error("usage error: {detail}")]
    Usage {
        /// The invalid usage.
        detail: String,
    },
    /// A cache command (stats/gc/verify) failed (`HBR-0906`).
    #[error("cache operation failed: {detail}")]
    CacheFailed {
        /// What the cache operation could not do.
        detail: String,
    },
    /// A workspace crate reported a [`Diagnostic`] (its own registered
    /// code rides through): the command failed, exit code 1.
    #[error("{}", .0.message())]
    Failure(Diagnostic),
}

impl CliError {
    /// Maps this error into its registered [`Diagnostic`].
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            CliError::ManifestInvalid { detail } => plain(
                codes::MANIFEST_INVALID,
                format!("hobereau.toml is invalid: {detail}"),
                "fix the manifest per the phase-1 schema ([project] with name, platforms, \
                 min_os; optional [toolchain], [link], [cache], [build] sections)",
                detail.clone(),
            ),
            CliError::Orchestration { detail } => plain(
                codes::ORCHESTRATION,
                format!("build orchestration failed: {detail}"),
                "check the Package.swift subset (HM-21), the target source layout and the \
                 toolchain probe (HBR_DEVELOPER_DIR); the underlying diagnostic names the \
                 stage",
                detail.clone(),
            ),
            CliError::CleanFailed { detail } => plain(
                codes::CLEAN_FAILED,
                format!("clean failed: {detail}"),
                "remove <repo>/build and <repo>/.hobereau manually if the removal keeps \
                 failing; the global cache is never touched by clean",
                detail.clone(),
            ),
            CliError::Usage { detail } => plain(
                codes::USAGE,
                format!("usage error: {detail}"),
                "run `hobereau <command> --help` for the exact surface: doctor | plan | \
                 build | clean | cache (stats | gc | verify) with --repo, --json, --dry-run, \
                 --jobs, --linker, --verify-cas, --verbose",
                detail.clone(),
            ),
            CliError::CacheFailed { detail } => plain(
                codes::CACHE_FAILED,
                format!("cache operation failed: {detail}"),
                "check the cache directory for permissions and disk space; `hobereau cache \
                 verify` quarantines corrupt blobs and `hobereau cache gc` sweeps blobs no \
                 repo state or action-cache manifest references",
                detail.clone(),
            ),
            // Foreign diagnostics keep their own registered code.
            CliError::Failure(diagnostic) => diagnostic.clone(),
        }
    }

    /// The exit code this error maps to (A.11): failure `1`, usage `2`.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            CliError::Usage { .. } => 2,
            _ => 1,
        }
    }
}

/// Builds a CLI diagnostic with the origin/detail context convention.
fn plain(code: u16, message: String, remediation: &str, detail: String) -> Diagnostic {
    Diagnostic::new(Code::new(code), message, remediation)
        .with_context("origin", "hbr-cli")
        .with_context("detail", detail)
}

/// Convenience alias for `hbr-cli` results.
pub type CliResult<T> = Result<T, CliError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(CliError, &str); 6] = [
            (
                CliError::ManifestInvalid {
                    detail: "no [project]".to_owned(),
                },
                "HBR-0901",
            ),
            (
                CliError::Orchestration {
                    detail: "no sources".to_owned(),
                },
                "HBR-0902",
            ),
            (
                CliError::CleanFailed {
                    detail: "busy".to_owned(),
                },
                "HBR-0904",
            ),
            (
                CliError::Usage {
                    detail: "bad flag".to_owned(),
                },
                "HBR-0905",
            ),
            (
                CliError::CacheFailed {
                    detail: "store unreadable".to_owned(),
                },
                "HBR-0906",
            ),
            (
                CliError::Failure(Diagnostic::new(
                    Code::new(601),
                    "source unreadable",
                    "check the file",
                )),
                "HBR-0601",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
        assert_eq!(
            CliError::Usage {
                detail: String::new()
            }
            .exit_code(),
            2
        );
        assert_eq!(
            CliError::Orchestration {
                detail: String::new()
            }
            .exit_code(),
            1
        );
    }
}
