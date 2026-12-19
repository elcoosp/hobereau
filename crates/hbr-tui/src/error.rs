//! The `hbr-tui` error type and its mapping into [`Diagnostic`]s
//! (`HBR-2301`..`HBR-2305` from HM-104; the codes are appended to the
//! registry's hbr-tui block, never reused).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-2301`: the journal feed does not read (schema, path or bytes).
    pub const JOURNAL_UNREADABLE: u16 = 2301;
    /// `HBR-2302`: the terminal session failed (backend or draw error).
    pub const TERMINAL_FAILED: u16 = 2302;
    /// `HBR-2303`: the daemon attach failed (socket connect or reply).
    pub const ATTACH_FAILED: u16 = 2303;
    /// `HBR-2304`: the replay speed is not a positive finite number.
    pub const SPEED_INVALID: u16 = 2304;
    /// `HBR-2305`: the progress mode is unknown (refused, never dropped).
    pub const MODE_INVALID: u16 = 2305;
    /// `HBR-2306`: the SDK tbd export index does not read.
    pub const TBD_INDEX_UNREADABLE: u16 = 2306;
    /// `HBR-2307`: the warnings baseline does not read.
    pub const BASELINE_UNREADABLE: u16 = 2307;
}

/// Everything the dashboard surface can refuse, mapped into the
/// registry's `HBR-23xx` block on [`TuiError::diagnostic`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TuiError {
    /// A journal feed (a recorded file or a live path) does not read as
    /// schema-1 NDJSON event lines.
    #[error("the tui journal feed does not read: {detail}")]
    JournalUnreadable {
        /// The read or parse failure text.
        detail: String,
    },
    /// The terminal backend failed to open or to draw a frame.
    #[error("the terminal session failed: {detail}")]
    TerminalFailed {
        /// The backend failure text.
        detail: String,
    },
    /// The `--attach` connect against the running hobereaud failed.
    #[error("the daemon attach failed: {detail}")]
    AttachFailed {
        /// The socket and protocol failure text.
        detail: String,
    },
    /// The replay speed is zero, negative or not finite.
    #[error("the replay speed is not a positive number: {speed}")]
    SpeedInvalid {
        /// The rejected speed, as written.
        speed: String,
    },
    /// The requested progress mode is not one of the five documented
    /// modes (P2: unknown values are refused with a fix, never dropped).
    #[error("the progress mode is unknown: {text}")]
    ModeInvalid {
        /// The rejected mode, as written.
        text: String,
    },
    /// The recorded .tbd export index does not read as tapi-tbd-v3/v4.
    #[error("the SDK tbd export index does not read: {detail}")]
    TbdIndexUnreadable {
        /// The parse failure text.
        detail: String,
    },
    /// The warnings baseline document does not read as schema-valid
    /// NDJSON.
    #[error("the warnings baseline does not read: {detail}")]
    BaselineUnreadable {
        /// The parse failure text.
        detail: String,
    },
}

impl TuiError {
    /// Maps the error into the registry's diagnostic block: code,
    /// message and a remediation that starts with a lowercase verb and
    /// never contains an absolute path (C.3).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            TuiError::JournalUnreadable { detail } => (
                codes::JOURNAL_UNREADABLE,
                format!("the tui journal feed does not read: {detail}"),
                "check the journal path; the dashboard replays schema-1 NDJSON journal \
                 lines (cache dirs keep them under journals/)",
            ),
            TuiError::TerminalFailed { detail } => (
                codes::TERMINAL_FAILED,
                format!("the terminal session failed: {detail}"),
                "run --progress plain (or --progress json|ninja) when no interactive \
                 terminal is available",
            ),
            TuiError::AttachFailed { detail } => (
                codes::ATTACH_FAILED,
                format!("the daemon attach failed: {detail}"),
                "start the daemon first (hobereau daemon start), verify the socket \
                 directory, or replay a recorded journal with tui --replay <journal>",
            ),
            TuiError::SpeedInvalid { speed } => (
                codes::SPEED_INVALID,
                format!("the replay speed is not a positive number: {speed}"),
                "pass a positive --speed multiplier, for example --speed 10 for a 10x \
                 replay",
            ),
            TuiError::ModeInvalid { text } => (
                codes::MODE_INVALID,
                format!("the progress mode is unknown: {text}"),
                "choose one of the documented modes: auto, tui, plain, json, ninja",
            ),
            TuiError::TbdIndexUnreadable { detail } => (
                codes::TBD_INDEX_UNREADABLE,
                format!("the SDK tbd export index does not read: {detail}"),
                "check the recorded .tbd stub against the tapi-tbd-v3/v4 shape                  (install-name plus exports lists); the suggestions read the                  index, never download SDK content",
            ),
            TuiError::BaselineUnreadable { detail } => (
                codes::BASELINE_UNREADABLE,
                format!("the warnings baseline does not read: {detail}"),
                "regenerate the baseline with the ratchet's render                  (warnings-baseline-v1 NDJSON keys) and commit it; a stale                  baseline never blocks, only new warnings do",
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}
