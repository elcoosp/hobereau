//! The `hbr-events` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1101`…`HBR-1109`, docs/ARCHITECTURE.md A.10).

use std::io;
use std::path::PathBuf;

use hbr_diag::{Code, Diagnostic};

/// The diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-1101`: journal open failed.
    pub const JOURNAL_OPEN: u16 = 1101;
    /// `HBR-1102`: journal write failed.
    pub const JOURNAL_WRITE: u16 = 1102;
    /// `HBR-1103`: journal line is not a valid entry.
    pub const JOURNAL_INVALID_LINE: u16 = 1103;
    /// `HBR-1104`: event payload does not match its kind.
    pub const EVENT_INVALID: u16 = 1104;
    /// `HBR-1105`: build id is not journal-file-safe.
    pub const BUILD_ID_INVALID: u16 = 1105;
    /// `HBR-1106`: redactor registration is invalid.
    pub const REDACTOR_INVALID: u16 = 1106;
    /// `HBR-1107`: trace document failed Trace Event Format validation.
    pub const TRACE_INVALID: u16 = 1107;
    /// `HBR-1108`: the journal cannot yield a coherent profile.
    pub const PROFILE_INVALID: u16 = 1108;
    /// `HBR-1109`: a compiler timing artifact is structurally broken.
    pub const ATTRIBUTION_INVALID: u16 = 1109;
    /// `HBR-1110`: a key preimage rendering is not a valid explain
    /// object (HM-109).
    pub const PREIMAGE_INVALID: u16 = 1110;
}

/// Remediation hints for the registry codes this crate emits, kept in
/// registry order (`HBR-1101`…`HBR-1107`).
mod remediations {
    /// `HBR-1101`
    pub const JOURNAL_OPEN: &str =
        "check cache directory permissions and free space for the journals directory";
    /// `HBR-1102`
    pub const JOURNAL_WRITE: &str =
        "check cache directory permissions and free space for the journals directory";
    /// `HBR-1103`
    pub const JOURNAL_INVALID_LINE: &str =
        "journals are append-only NDJSON; keep the damaged file for inspection and rebuild";
    /// `HBR-1104`
    pub const EVENT_INVALID: &str =
        "build events through the typed Event constructors so every field matches its kind";
    /// `HBR-1105`
    pub const BUILD_ID_INVALID: &str = "use ids of lowercase letters, digits, hyphens and \
                                       underscores with no path separators";
    /// `HBR-1106`
    pub const REDACTOR_INVALID: &str =
        "register non-empty secrets; the empty string would redact every output line";
    /// `HBR-1107`
    pub const TRACE_INVALID: &str = "export traces through the hbr-events Perfetto exporter so \
                                    every event carries name, cat, ph, ts, pid and tid";
    pub const PROFILE_INVALID: &str = "check the journal's action events: the recorded graph \
                                       must be acyclic and every action must belong to one \
                                       build";
    pub const ATTRIBUTION_INVALID: &str = "pass the raw compiler artifact: clang -ftime-trace JSON \
                                           (trace events) or a swiftc -stats-output-dir JSON \
                                           file; the readers are tolerant of unknown records \
                                           but not of malformed JSON";
    pub const PREIMAGE_INVALID: &str = "emit preimages through Event::KeyPreimage so the payload \
                                        is the KeyPreimage::explain object; a malformed \
                                        rendering is never diffed, it refuses";
}

/// Errors raised by `hbr-events` operations. Every variant maps to a
/// registered HBR code via [`EventsError::diagnostic`] (A.10 convention).
#[derive(Debug, thiserror::Error)]
pub enum EventsError {
    /// Creating the journals directory or opening the journal file failed.
    #[error("journal open failed: {path}")]
    JournalOpen {
        /// The journal file path.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// Writing or flushing one journal line failed.
    #[error("journal write failed: {path}")]
    JournalWrite {
        /// The journal file path.
        path: PathBuf,
        /// The underlying OS error.
        source: io::Error,
    },
    /// A journal line is not a valid entry: not JSON, not an object, or a
    /// schema-level envelope problem (missing `schema`/`ts_ms`/`build_id`
    /// or an unsupported schema version).
    #[error("journal line is not a valid entry: {detail}")]
    JournalInvalidLine {
        /// What is wrong, including the line number when known.
        detail: String,
    },
    /// An event payload does not match its kind: a required field is
    /// missing, has the wrong JSON type, or the tier string is unknown.
    #[error("event payload does not match its kind: {detail}")]
    EventInvalid {
        /// What is wrong and which field is involved.
        detail: String,
    },
    /// A build id violates the journal-file-safe contract.
    #[error("build id is not journal-file-safe: {detail}")]
    BuildIdInvalid {
        /// What is wrong with the id text.
        detail: String,
    },
    /// A redactor registration is invalid (the empty secret).
    #[error("redactor registration is invalid: {detail}")]
    RedactorInvalid {
        /// What is wrong with the registration.
        detail: String,
    },
    /// A journal cannot yield a coherent profile: a cycle in the
    /// recorded graph, or a journal with no build events (`HBR-1108`).
    #[error("the journal cannot yield a coherent profile: {detail}")]
    ProfileInvalid {
        /// What is structurally wrong with the recorded graph.
        detail: String,
    },
    /// A compiler timing artifact is structurally broken (not JSON, or
    /// not the documented envelope) — `HBR-1109`; unknown records are
    /// skipped and counted, never fatal.
    #[error("compiler timing artifact cannot be ingested: {detail}")]
    AttributionInvalid {
        /// What is wrong with the artifact's structure.
        detail: String,
    },
    /// A trace document failed Trace Event Format validation: a trace event
    /// is missing a required field or carries an unsupported `ph`.
    #[error("trace document is not a valid Trace Event Format document: {detail}")]
    TraceInvalid {
        /// What is wrong and which trace event is involved.
        detail: String,
    },
    /// A `key_preimage` event's payload is not a valid preimage
    /// rendering: not an object, or missing (`HBR-1110`, HM-109). A
    /// malformed rendering is never diffed — the cache-miss doctor fails
    /// closed on it.
    #[error("key preimage rendering is invalid: {detail}")]
    PreimageInvalid {
        /// What is wrong with the payload.
        detail: String,
    },
}

impl EventsError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-1101` journal open, `HBR-1102` journal write, `HBR-1103`
    /// invalid journal line, `HBR-1104` invalid event payload, `HBR-1105`
    /// invalid build id, `HBR-1106` invalid redactor registration,
    /// `HBR-1107` invalid trace document.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, remediation, message, context): (u16, &str, String, Vec<(&str, String)>) =
            match self {
                EventsError::JournalOpen { path, source } => (
                    codes::JOURNAL_OPEN,
                    remediations::JOURNAL_OPEN,
                    format!("journal open failed: {}", path.display()),
                    vec![
                        ("path", path.display().to_string()),
                        ("source", source.to_string()),
                    ],
                ),
                EventsError::JournalWrite { path, source } => (
                    codes::JOURNAL_WRITE,
                    remediations::JOURNAL_WRITE,
                    format!("journal write failed: {}", path.display()),
                    vec![
                        ("path", path.display().to_string()),
                        ("source", source.to_string()),
                    ],
                ),
                EventsError::JournalInvalidLine { detail } => (
                    codes::JOURNAL_INVALID_LINE,
                    remediations::JOURNAL_INVALID_LINE,
                    format!("journal line is not a valid entry: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::EventInvalid { detail } => (
                    codes::EVENT_INVALID,
                    remediations::EVENT_INVALID,
                    format!("event payload does not match its kind: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::BuildIdInvalid { detail } => (
                    codes::BUILD_ID_INVALID,
                    remediations::BUILD_ID_INVALID,
                    format!("build id is not journal-file-safe: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::RedactorInvalid { detail } => (
                    codes::REDACTOR_INVALID,
                    remediations::REDACTOR_INVALID,
                    format!("redactor registration is invalid: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::TraceInvalid { detail } => (
                    codes::TRACE_INVALID,
                    remediations::TRACE_INVALID,
                    format!("trace document is not a valid Trace Event Format document: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::ProfileInvalid { detail } => (
                    codes::PROFILE_INVALID,
                    remediations::PROFILE_INVALID,
                    format!("the journal cannot yield a coherent profile: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::AttributionInvalid { detail } => (
                    codes::ATTRIBUTION_INVALID,
                    remediations::ATTRIBUTION_INVALID,
                    format!("compiler timing artifact cannot be ingested: {detail}"),
                    vec![("detail", detail.clone())],
                ),
                EventsError::PreimageInvalid { detail } => (
                    codes::PREIMAGE_INVALID,
                    remediations::PREIMAGE_INVALID,
                    format!("key preimage rendering is invalid: {detail}"),
                    vec![("detail", detail.clone())],
                ),
            };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-events");
        for (key, value) in context {
            diagnostic = diagnostic.with_context(key, value);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-events` results.
pub type EventsResult<T> = Result<T, EventsError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases: [(EventsError, &str); 7] = [
            (
                EventsError::JournalOpen {
                    path: PathBuf::from("j.ndjson"),
                    source: io::Error::other("x"),
                },
                "HBR-1101",
            ),
            (
                EventsError::JournalWrite {
                    path: PathBuf::from("j.ndjson"),
                    source: io::Error::other("x"),
                },
                "HBR-1102",
            ),
            (
                EventsError::JournalInvalidLine {
                    detail: "line 3".to_owned(),
                },
                "HBR-1103",
            ),
            (
                EventsError::EventInvalid {
                    detail: "missing action_id".to_owned(),
                },
                "HBR-1104",
            ),
            (
                EventsError::BuildIdInvalid {
                    detail: "empty".to_owned(),
                },
                "HBR-1105",
            ),
            (
                EventsError::RedactorInvalid {
                    detail: "empty secret".to_owned(),
                },
                "HBR-1106",
            ),
            (
                EventsError::TraceInvalid {
                    detail: "missing ph".to_owned(),
                },
                "HBR-1107",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
            assert_ne!(error.diagnostic().remediation(), "");
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-events")
            );
        }
    }
}
