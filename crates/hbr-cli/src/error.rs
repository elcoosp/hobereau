//! The `hbr-cli` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0901`…`HBR-0911`, the append-only registry 09xx block, HM-30,
//! HM-31 and HM-54). Diagnostics raised by the workspace crates ride
//! through unchanged in [`CliError::Failure`] — the registry code is
//! theirs. `HBR-0903` (verify mirror) was registered by the pre-HM-30
//! surface and is consumed again by the HM-31 verify command — codes are
//! never removed or reused.

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0901`: the `hobereau.toml` manifest is missing or invalid.
    pub const MANIFEST_INVALID: u16 = 901;
    /// `HBR-0902`: the build orchestration failed (package lowering,
    /// source materialization, request assembly).
    pub const ORCHESTRATION: u16 = 902;
    /// `HBR-0903`: the verify command's scratch mirror failed to prepare.
    pub const VERIFY_MIRROR: u16 = 903;
    /// `HBR-0904`: the clean command failed to remove repo state.
    pub const CLEAN_FAILED: u16 = 904;
    /// `HBR-0905`: the CLI usage is invalid (exit code 2).
    pub const USAGE: u16 = 905;
    /// `HBR-0906`: a cache command (stats/gc/verify) failed.
    pub const CACHE_FAILED: u16 = 906;
    /// `HBR-0907`: the why query matched no build evidence.
    pub const WHY_UNMATCHED: u16 = 907;
    /// `HBR-0908`: the diff artifacts are unreadable or unsupported.
    pub const DIFF_UNREADABLE: u16 = 908;
    /// `HBR-0909`: explain was asked for an unregistered code.
    pub const EXPLAIN_UNKNOWN_CODE: u16 = 909;
    /// `HBR-0910`: init refuses to overwrite an existing manifest
    /// without `--force` (HM-54 A1).
    pub const INIT_REFUSES_OVERWRITE: u16 = 910;
    /// `HBR-0911`: the profile command cannot read or profile a journal.
    pub const PROFILE_JOURNAL_INVALID: u16 = 911;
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
    /// The verify command's scratch mirror failed to prepare
    /// (`HBR-0903`): the package inputs could not be copied to the fresh
    /// checkout root the mirror build runs in.
    #[error("verify mirror failed: {detail}")]
    VerifyMirror {
        /// What the mirror could not do.
        detail: String,
    },
    /// The why query matched no build evidence (`HBR-0907`): no state
    /// record, journal event or input token carries the queried target,
    /// file or action id.
    #[error("no build evidence matches the query: {query}")]
    WhyUnmatched {
        /// The query that matched nothing.
        query: String,
    },
    /// The diff artifacts are unreadable or unsupported (`HBR-0908`): a
    /// path is missing, a file pair is not Mach-O, or the pair mixes a
    /// file with a directory.
    #[error("diff cannot read the artifacts: {detail}")]
    DiffUnreadable {
        /// What the differ rejected.
        detail: String,
    },
    /// explain was asked for an unregistered code (`HBR-0909`): the text
    /// parses as `HBR-xxxx` but the append-only registry has no entry
    /// under it.
    #[error("no diagnostic is registered under {code}")]
    ExplainUnknownCode {
        /// The code the registry does not carry.
        code: String,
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
    /// `hobereau init` found an existing `hobereau.toml` and `--force`
    /// was not passed (`HBR-0910`, HM-54 A1).
    #[error("hobereau.toml exists at {root}; pass --force to overwrite it")]
    InitRefusesOverwrite {
        /// The init root as the caller passed it.
        root: String,
    },
    /// The profile command cannot read the journal or cannot yield a
    /// coherent profile from it (`HBR-0911`, HM-64).
    #[error("the profile command cannot read the journal at {path}: {detail}")]
    ProfileJournalInvalid {
        /// The journal path the command was given.
        path: String,
        /// What is wrong (the underlying read or analysis error).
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
            CliError::VerifyMirror { detail } => plain(
                codes::VERIFY_MIRROR,
                format!("verify mirror failed: {detail}"),
                "the scratch mirror copies package inputs (Package.swift, sources, resources) \
                 into a fresh root; check disk space and permissions",
                detail.clone(),
            ),
            CliError::WhyUnmatched { query } => plain(
                codes::WHY_UNMATCHED,
                format!("no build evidence matches the query: {query}"),
                "run `hobereau build` first — why reads the per-repo state and the build \
                 journals; query a target name (HelloApp), a repo-relative file \
                 (Sources/HelloApp/Hello.swift) or an action id (swiftc:<module>, \
                 scan:<module>, link:<target>, bundle:<target>)",
                query.clone(),
            ),
            CliError::DiffUnreadable { detail } => plain(
                codes::DIFF_UNREADABLE,
                format!("diff cannot read the artifacts: {detail}"),
                "diff compares two repo-relative files (Mach-O, parsed headers, load \
                 commands, sections and symbols) or two directories (bundle trees); check \
                 both paths exist under the worktree root and form a file pair or a \
                 directory pair",
                detail.clone(),
            ),
            CliError::ExplainUnknownCode { code } => plain(
                codes::EXPLAIN_UNKNOWN_CODE,
                format!("no diagnostic is registered under {code}"),
                "the registered codes live in crates/hbr-diag/registry.toml with their \
                 owning blocks; explain prints the long-form text for every registered \
                 HBR-xxxx code",
                code.clone(),
            ),
            CliError::Usage { detail } => plain(
                codes::USAGE,
                format!("usage error: {detail}"),
                "run `hobereau <command> --help` for the exact surface: doctor | plan | \
                 build | clean | cache (stats | gc | verify) | verify | why | graph | \
                 diff | explain with --repo, --json, --dry-run, --jobs, --linker, \
                 --verify-cas, --verbose",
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
            CliError::InitRefusesOverwrite { root } => plain(
                codes::INIT_REFUSES_OVERWRITE,
                format!("hobereau.toml exists at {root}; pass --force to overwrite it"),
                "rerun with --force to overwrite the existing manifest, or keep it and edit \
                 it by hand; init never rewrites an existing manifest without the flag",
                root.clone(),
            ),
            CliError::ProfileJournalInvalid { path, detail } => plain(
                codes::PROFILE_JOURNAL_INVALID,
                format!("the profile command cannot read the journal at {path}: {detail}"),
                "pass the NDJSON journal a build wrote under .hobereau/journal (or any file \
                 JournalReader::read_all parses); the profile command answers any journal path",
                path.clone(),
            ),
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
        let cases: [(CliError, &str); 9] = [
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
                CliError::VerifyMirror {
                    detail: "copy failed".to_owned(),
                },
                "HBR-0903",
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
                CliError::WhyUnmatched {
                    query: "Nope".to_owned(),
                },
                "HBR-0907",
            ),
            (
                CliError::DiffUnreadable {
                    detail: "not mach-o".to_owned(),
                },
                "HBR-0908",
            ),
            (
                CliError::ExplainUnknownCode {
                    code: "HBR-9999".to_owned(),
                },
                "HBR-0909",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
        assert_eq!(
            CliError::Failure(Diagnostic::new(
                Code::new(601),
                "source unreadable",
                "check the file"
            ))
            .diagnostic()
            .code()
            .to_string(),
            "HBR-0601",
            "foreign diagnostics keep their own registered code"
        );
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
