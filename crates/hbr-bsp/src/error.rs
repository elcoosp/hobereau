//! The `hbr-bsp` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2101`..`HBR-2110` from HM-106; the codes are appended to the
//! registry's hbr-bsp block, never reused).

use hbr_diag::{Code, Diagnostic};

/// The crate's result alias.
pub type BspResult<T> = Result<T, BspError>;

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-2101`: the workspace root carries no importable project.
    pub const WORKSPACE_UNSUPPORTED: u16 = 2101;
    /// `HBR-2102`: the named build target is not in the workspace.
    pub const TARGET_UNKNOWN: u16 = 2102;
    /// `HBR-2103`: the file maps to no build target.
    pub const SOURCE_UNKNOWN: u16 = 2103;
    /// `HBR-2104`: the build-settings synthesis failed.
    pub const OPTIONS_PLAN_FAILED: u16 = 2104;
    /// `HBR-2105`: the request is malformed (unknown method or params).
    pub const PROTOCOL_INVALID: u16 = 2105;
    /// `HBR-2106`: the discovery-file write failed.
    pub const DISCOVERY_WRITE_FAILED: u16 = 2106;
    /// `HBR-2107`: the compilation database is invalid.
    pub const COMPDB_INVALID: u16 = 2107;
    /// `HBR-2108`: the journal feed does not read.
    pub const JOURNAL_UNREADABLE: u16 = 2108;
    /// `HBR-2109`: the replay diverged from the recording.
    pub const REPLAY_MISMATCH: u16 = 2109;
    /// `HBR-2110`: the daemon-hosted build failed.
    pub const DAEMON_BUILD_FAILED: u16 = 2110;
}

/// Everything the BSP surface can refuse, mapped into the registry's
/// `HBR-21xx` block on [`BspError::diagnostic`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BspError {
    /// The workspace root carries no `Package.swift` and no `.xcodeproj`
    /// — there is nothing the real importers can lower.
    #[error("the workspace root carries no importable project: {detail}")]
    WorkspaceUnsupported {
        /// The detection failure text.
        detail: String,
    },
    /// The request named a build target the workspace does not carry.
    #[error("the named build target is not in the workspace: {detail}")]
    TargetUnknown {
        /// The target URI (or name) as requested.
        detail: String,
    },
    /// The request named a file that maps to no target in the real
    /// importer's target table.
    #[error("the file maps to no build target: {detail}")]
    SourceUnknown {
        /// The file URI as requested.
        detail: String,
    },
    /// The settings expansion or the argv synthesis refused (the
    /// underlying diagnostic rides the detail).
    #[error("the build settings synthesis failed: {detail}")]
    OptionsPlanFailed {
        /// The underlying planning failure text.
        detail: String,
    },
    /// The JSON-RPC request is malformed: an unknown method, missing
    /// params or params outside the documented shapes (P2: refused with a
    /// typed error, never dropped).
    #[error("the request is malformed: {detail}")]
    ProtocolInvalid {
        /// The method and the shape failure text.
        detail: String,
    },
    /// A discovery file (`buildServer.json`, `.bsp/hobereau.json`) could
    /// not be written.
    #[error("the discovery file write failed: {detail}")]
    DiscoveryWriteFailed {
        /// The write failure text.
        detail: String,
    },
    /// The exported compilation database failed its shape validation.
    #[error("the compilation database is invalid: {detail}")]
    CompdbInvalid {
        /// The validation failure text.
        detail: String,
    },
    /// A journal feed does not read as schema-1 NDJSON event lines.
    #[error("the journal feed does not read: {detail}")]
    JournalUnreadable {
        /// The read or parse failure text.
        detail: String,
    },
    /// A recorded session replayed against the live session produced a
    /// response that differs from the recording.
    #[error("the replay diverged from the recording: {detail}")]
    ReplayMismatch {
        /// The first diverging frame and the reason.
        detail: String,
    },
    /// The `buildTarget/compile` edge could not host the build in the
    /// daemon (and the honest fallback is a refusal, never a fake run).
    #[error("the daemon-hosted build failed: {detail}")]
    DaemonBuildFailed {
        /// The daemon/fallback reason.
        detail: String,
    },
}

impl BspError {
    /// Maps the error into the registry's diagnostic block: code, message
    /// and a remediation that starts with a lowercase verb and never
    /// contains an absolute path (C.3).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            BspError::WorkspaceUnsupported { detail } => (
                codes::WORKSPACE_UNSUPPORTED,
                format!("the workspace root carries no importable project: {detail}"),
                "open the server on a directory that carries a Package.swift or an \
                 .xcodeproj, or run `hobereau init` to scaffold one",
            ),
            BspError::TargetUnknown { detail } => (
                codes::TARGET_UNKNOWN,
                format!("the named build target is not in the workspace: {detail}"),
                "refresh the target list with workspace/buildTargets and address one of \
                 the returned URIs",
            ),
            BspError::SourceUnknown { detail } => (
                codes::SOURCE_UNKNOWN,
                format!("the file maps to no build target: {detail}"),
                "check the file lives under a target's source root and matches a known \
                 source extension; the server maps files through the real importer's \
                 target table",
            ),
            BspError::OptionsPlanFailed { detail } => (
                codes::OPTIONS_PLAN_FAILED,
                format!("the build settings synthesis failed: {detail}"),
                "check the target's build settings and the file's target membership; the \
                 synthesis runs the real planning stack, so a planning refusal names the \
                 underlying diagnostic",
            ),
            BspError::ProtocolInvalid { detail } => (
                codes::PROTOCOL_INVALID,
                format!("the request is malformed: {detail}"),
                "send the documented BSP method and parameter shapes; the server answers \
                 JSON-RPC 2.0 error objects with the registry code in the data field",
            ),
            BspError::DiscoveryWriteFailed { detail } => (
                codes::DISCOVERY_WRITE_FAILED,
                format!("the discovery file write failed: {detail}"),
                "check the workspace root is writable; the discovery files land through \
                 the atomic-write seam and never clobber a file a client owns",
            ),
            BspError::CompdbInvalid { detail } => (
                codes::COMPDB_INVALID,
                format!("the compilation database is invalid: {detail}"),
                "regenerate the database with the compdb export; every entry carries the \
                 directory, file and arguments keys and the arguments are the real \
                 factory output",
            ),
            BspError::JournalUnreadable { detail } => (
                codes::JOURNAL_UNREADABLE,
                format!("the journal feed does not read: {detail}"),
                "check the journal path; task progress folds schema-1 NDJSON journal \
                 lines through the real reader",
            ),
            BspError::ReplayMismatch { detail } => (
                codes::REPLAY_MISMATCH,
                format!("the replay diverged from the recording: {detail}"),
                "re-record the session against the current server, or refresh the \
                 fixture with the recording harness; a divergence names the first frame \
                 that differs",
            ),
            BspError::DaemonBuildFailed { detail } => (
                codes::DAEMON_BUILD_FAILED,
                format!("the daemon-hosted build failed: {detail}"),
                "start the daemon first (hobereau daemon start), or run the build \
                 directly with hobereau build; the compile request never fakes a run \
                 the daemon did not host",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every refusal maps to the code the registry block allocated, and
    /// the remediation contract holds (lowercase verb, no absolute path).
    #[test]
    fn diagnostics_carry_the_registry_codes_and_contract() {
        let samples = [
            BspError::WorkspaceUnsupported {
                detail: String::from("no Package.swift, no .xcodeproj"),
            },
            BspError::TargetUnknown {
                detail: String::from("bsp://x/Ghost"),
            },
            BspError::SourceUnknown {
                detail: String::from("file://x/nowhere.swift"),
            },
            BspError::OptionsPlanFailed {
                detail: String::from("setting refused"),
            },
            BspError::ProtocolInvalid {
                detail: String::from("unknown method"),
            },
            BspError::DiscoveryWriteFailed {
                detail: String::from("read-only root"),
            },
            BspError::CompdbInvalid {
                detail: String::from("missing arguments"),
            },
            BspError::JournalUnreadable {
                detail: String::from("schema mismatch"),
            },
            BspError::ReplayMismatch {
                detail: String::from("frame 2"),
            },
            BspError::DaemonBuildFailed {
                detail: String::from("no daemon"),
            },
        ];
        for (index, error) in samples.iter().enumerate() {
            let diagnostic = error.diagnostic();
            let expected = u16::try_from(2101 + index).expect("within the block");
            assert_eq!(
                diagnostic.code().raw(),
                expected,
                "{} maps into its block slot",
                std::any::type_name::<BspError>()
            );
            let remediation = diagnostic.remediation();
            assert!(
                remediation.chars().next().is_some_and(char::is_lowercase),
                "remediation starts with a lowercase verb: {remediation}"
            );
            assert!(
                !remediation.contains(" /"),
                "remediation never carries an absolute path: {remediation}"
            );
        }
    }
}
