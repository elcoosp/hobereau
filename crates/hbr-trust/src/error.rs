//! The `hbr-trust` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2801`…`HBR-2808`, the append-only registry's `hbr-trust` block,
//! HM-52).

use hbr_diag::{Code, Diagnostic};
/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-2801`: a script record is denied by the trust mode (HM-52 A1).
    pub const SCRIPT_DENIED: u16 = 2801;
    /// `HBR-2802`: a sandboxed script attempted a denied operation.
    pub const SCRIPT_VIOLATION: u16 = 2802;
    /// `HBR-2803`: a script run failed through the driver seam.
    pub const SCRIPT_FAILED: u16 = 2803;
    /// `HBR-2804`: cached script outputs could not be replayed.
    pub const SCRIPT_REPLAY_FAILED: u16 = 2804;
    /// `HBR-2805`: the trust store file does not parse (HM-52 A4).
    pub const TRUST_STORE_CORRUPT: u16 = 2805;
    /// `HBR-2806`: a sandbox profile is refused (non-hermetic declared IO).
    pub const PROFILE_REFUSED: u16 = 2806;
    /// `HBR-2807`: an unknown `scripts.mode` value.
    pub const TRUST_MODE_INVALID: u16 = 2807;
    /// `HBR-2808`: a declared input is unreadable at run time.
    pub const SCRIPT_INPUT_UNREADABLE: u16 = 2808;
}

/// Errors raised by `hbr-trust` while deciding, sandboxing, caching and
/// trusting scripts. Every variant maps to a registered HBR code via
/// [`TrustError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TrustError {
    /// A script record is denied under the current [`crate::mode::TrustMode`]
    /// (`crate::mode::TrustMode::Deny` by default, or an unlisted digest in
    /// trusted mode). The detail names the record and the setting that
    /// enables execution (HM-52 A1).
    #[error("script {phase} is denied by default; set {setting} to a permissive mode to enable it")]
    ScriptDenied {
        /// The denied record's name (`"the shell script phase \"Gen\""`,
        /// `"an unnamed shell script phase"`, `"the build rule \"Gen\""`).
        phase: String,
        /// The setting that enables execution (`scripts.mode`).
        setting: String,
    },
    /// A sandboxed script attempted an operation the profile denies. The
    /// detail carries the denied path where obtainable from the captured
    /// stderr, honestly reporting when it is not.
    #[error("sandboxed script {phase} violated the sandbox: {detail}")]
    ScriptViolation {
        /// The violating record's name.
        phase: String,
        /// The denied operation: the path when the run's stderr names one,
        /// `denied path not reported` otherwise.
        detail: String,
    },
    /// A script run failed through the [`hbr_exec::ToolDriver`] seam: a
    /// non-zero exit, a signal death or a spawn-level refusal.
    #[error("script {phase} failed (exit {exit}): {detail}")]
    ScriptFailed {
        /// The failing record's name.
        phase: String,
        /// The observed exit status (`-1` when no exit code was observed).
        exit: i32,
        /// The captured stderr tail or the driver's refusal text.
        detail: String,
    },
    /// A cache hit's recorded outputs could not be replayed onto the
    /// worktree (HM-52 A2's repair convention: the entry is unusable).
    #[error("cached script outputs could not be replayed: {detail}")]
    ScriptReplayFailed {
        /// What failed to materialize.
        detail: String,
    },
    /// The trust store file exists but does not parse as the documented
    /// TOML shape (HM-52 A4).
    #[error("trust store is corrupt: {detail}")]
    TrustStoreCorrupt {
        /// What failed to parse.
        detail: String,
    },
    /// A sandbox profile cannot be generated for the record: a declared
    /// path is absolute, escapes the worktree root, or the phase carries
    /// `.xcfilelist` members whose expansion is not phase-1 scope.
    #[error("sandbox profile refused: {detail}")]
    ProfileRefused {
        /// The refusal reason.
        detail: String,
    },
    /// The configured `scripts.mode` value is not one of the three
    /// documented modes. Fail closed: the caller must treat unknown modes
    /// as [`crate::mode::TrustMode::Deny`] until the value is fixed.
    #[error("scripts.mode value {value} is not one of deny|declared|trusted")]
    TrustModeInvalid {
        /// The unknown value.
        value: String,
    },
    /// A declared input does not exist (or is unreadable) when the phase
    /// runs: the action cannot be keyed by its declared input digests.
    #[error("declared input {path} of script {phase} is unreadable: {detail}")]
    ScriptInputUnreadable {
        /// The unread input, as declared.
        path: String,
        /// The failing record's name.
        phase: String,
        /// The underlying error text.
        detail: String,
    },
}

impl TrustError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-2801` script denied, `HBR-2802` sandbox violation,
    /// `HBR-2803` script failed, `HBR-2804` replay failed,
    /// `HBR-2805` trust store corrupt, `HBR-2806` profile refused,
    /// `HBR-2807` trust mode invalid, `HBR-2808` declared input
    /// unreadable.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            TrustError::ScriptDenied { phase, setting } => (
                codes::SCRIPT_DENIED,
                format!(
                    "script {phase} is denied by default; set {setting} to a permissive mode to enable it"
                ),
                "set scripts.mode = \"declared\" in hobereau.toml to run scripts sandboxed \
                 with their declared inputs and outputs, or scripts.mode = \"trusted\" to \
                 allowlist individual scripts by digest; deny stays the fail-closed default",
            ),
            TrustError::ScriptViolation { phase, detail } => (
                codes::SCRIPT_VIOLATION,
                format!("sandboxed script {phase} violated the sandbox: {detail}"),
                "declare the accessed path in the phase's inputPaths or outputPaths so the \
                 sandbox allows it; check the captured stderr for the denied path",
            ),
            TrustError::ScriptFailed {
                phase,
                exit,
                detail,
            } => (
                codes::SCRIPT_FAILED,
                format!("script {phase} failed (exit {exit}): {detail}"),
                "read the captured stdout and stderr of the run; fix the script or mark the \
                 failing tool inputs as declared",
            ),
            TrustError::ScriptReplayFailed { detail } => (
                codes::SCRIPT_REPLAY_FAILED,
                format!("cached script outputs could not be replayed: {detail}"),
                "the action cache entry is unusable; rerun the phase so it re-executes and \
                 re-records its outputs",
            ),
            TrustError::TrustStoreCorrupt { detail } => (
                codes::TRUST_STORE_CORRUPT,
                format!("trust store is corrupt: {detail}"),
                "fix or delete the trust store file; trusted entries are keyed by script \
                 digest and are re-added by trusting the script again",
            ),
            TrustError::ProfileRefused { detail } => (
                codes::PROFILE_REFUSED,
                format!("sandbox profile refused: {detail}"),
                "declared inputs and outputs must be repo-relative paths inside the \
                 worktree; expand .xcfilelist files into explicit inputPaths and \
                 outputPaths or use trusted mode",
            ),
            TrustError::TrustModeInvalid { value } => (
                codes::TRUST_MODE_INVALID,
                format!("scripts.mode value {value} is not one of deny|declared|trusted"),
                "set scripts.mode to deny, declared or trusted in hobereau.toml",
            ),
            TrustError::ScriptInputUnreadable {
                path,
                phase,
                detail,
            } => (
                codes::SCRIPT_INPUT_UNREADABLE,
                format!("declared input {path} of script {phase} is unreadable: {detail}"),
                "the declared input must exist when the phase runs; check the phase's \
                 inputPaths against the worktree",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The result alias for `hbr-trust` operations.
pub type TrustResult<T> = Result<T, TrustError>;
