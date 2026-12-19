//! The notarization log reader (HM-85 A2): the JSON document the
//! `developerLogUrl` serves after a submission completes. Apple's guide:
//! "Always check the log file, even if notarization succeeds, because it
//! might contain warnings that you can fix prior to your next
//! submission." A log that reports a `Rejected` or `Invalid`
//! notarization carries the issues the notary service found; every issue
//! becomes its own HBR diagnostic carrying the issue's path, message,
//! severity and doc URL — the same fields the A2 pin names — and the
//! `ticketContents` entries ride the staple scope (the ticket's
//! contents, HM-85 A4).
//!
//! Plan pin, quoted verbatim from `milestones/HM-85.md`:
//!
//! > **A2** "Invalid notarization logs become HBR diagnostics per issue
//! > (path, message, severity, doc URL)."
//!
//! The reader is deliberately tolerant of members it does not know
//! (Apple extends the log between formats; `logFormatVersion` carries
//! the version) and strict about the shape it maps: the `issues` array,
//! the documented `error`/`warning` severities and the per-issue
//! message must read, or the body refuses typed (`HBR-1511`).

use hbr_diag::{Code, Diagnostic, Severity};
use serde_json::Value;

use crate::error::{DistError, DistResult, codes};

/// The per-issue diagnostic code (`HBR-1510`, `notary_log_issue`,
/// append-only registry; the constant rides the crate's codes module).
const NOTARY_LOG_ISSUE: u16 = codes::NOTARY_LOG_ISSUE;

/// The severity of one notarization issue (the documented `error` and
/// `warning` strings of the log's issues).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotaryIssueSeverity {
    /// `error`: the notary service refused the submission over this.
    Error,
    /// `warning`: the submission may carry, but the log asks to fix it.
    Warning,
}

impl NotaryIssueSeverity {
    /// The wire text of the severity.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    /// The hbr-diag severity the issue maps to (the notary service's
    /// own error/warning split).
    #[must_use]
    pub fn as_severity(self) -> Severity {
        match self {
            Self::Error => Severity::Error,
            Self::Warning => Severity::Warning,
        }
    }
}

/// One notarization issue: the fields the A2 pin names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotaryIssue {
    /// The severity the log reports.
    pub severity: NotaryIssueSeverity,
    /// The path within the archive the issue names, when the issue
    /// carries one.
    pub path: Option<String>,
    /// The issue message (the notary service's own text).
    pub message: String,
    /// The doc URL Apple publishes for the issue class, when present.
    pub doc_url: Option<String>,
}

/// One `ticketContents` entry: what the staple ticket lists for the
/// notarized archive (the staple scope, HM-85 A4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotaryTicketEntry {
    /// The path within the archive the ticket lists.
    pub path: String,
    /// The digest algorithm the ticket records, when present.
    pub digest_algorithm: Option<String>,
    /// The code-directory hash the ticket records, when present.
    pub cdhash: Option<String>,
    /// The architecture the entry seals (`x86_64`, `arm64`, …), `None`
    /// for the bundle entry.
    pub arch: Option<String>,
}

/// A parsed notarization log: the members the reader maps, plus the
/// tolerance for the members it does not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotaryLog {
    /// The log format version (`logFormatVersion`), when present.
    pub log_format_version: Option<u64>,
    /// The notarization outcome the log reports (`status`), when
    /// present.
    pub status: Option<String>,
    /// The archive file name the log echoes, when present.
    pub archive_filename: Option<String>,
    /// The SHA-256 the log echoes, when present.
    pub sha256: Option<String>,
    /// The issues the log enumerates (empty for a clean log).
    pub issues: Vec<NotaryIssue>,
    /// The ticket contents the log lists (the staple scope).
    pub ticket_contents: Vec<NotaryTicketEntry>,
}

/// Parses a notarization log body into the typed log.
///
/// # Errors
///
/// [`DistError::NotaryLogUnreadable`] when the body is not JSON, the
/// `issues` member is not an array, an issue lacks its message or
/// severity, or a severity is outside the documented set.
pub fn parse_notary_log(body: &str) -> DistResult<NotaryLog> {
    let value: Value = serde_json::from_str(body)
        .map_err(|detail| unreadable(&format!("the log body does not parse: {detail}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| unreadable("the log body is not a JSON object"))?;
    let mut log = NotaryLog {
        log_format_version: object.get("logFormatVersion").and_then(Value::as_u64),
        status: string_opt(object, "status"),
        archive_filename: string_opt(object, "archiveFilename"),
        sha256: string_opt(object, "sha256"),
        issues: Vec::new(),
        ticket_contents: Vec::new(),
    };
    if let Some(issues) = object.get("issues") {
        let issues = issues
            .as_array()
            .ok_or_else(|| unreadable("the issues member is not an array"))?;
        for issue in issues {
            let fields = issue
                .as_object()
                .ok_or_else(|| unreadable("an issues entry is not an object"))?;
            let severity_wire = fields
                .get("severity")
                .and_then(Value::as_str)
                .ok_or_else(|| unreadable("an issue carries no severity string"))?;
            let severity = match severity_wire {
                "error" => NotaryIssueSeverity::Error,
                "warning" => NotaryIssueSeverity::Warning,
                other => {
                    return Err(unreadable(&format!(
                        "the issue severity {other:?} is outside the documented \
                         error/warning set"
                    )));
                }
            };
            let message = fields
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| unreadable("an issue carries no message string"))?;
            log.issues.push(NotaryIssue {
                severity,
                path: string_opt(fields, "path"),
                message,
                doc_url: string_opt(fields, "docUrl"),
            });
        }
    }
    if let Some(contents) = object.get("ticketContents") {
        let contents = contents
            .as_array()
            .ok_or_else(|| unreadable("the ticketContents member is not an array"))?;
        for entry in contents {
            let fields = entry
                .as_object()
                .ok_or_else(|| unreadable("a ticketContents entry is not an object"))?;
            log.ticket_contents.push(NotaryTicketEntry {
                path: fields
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| unreadable("a ticketContents entry carries no path"))?,
                digest_algorithm: string_opt(fields, "digestAlgorithm"),
                cdhash: string_opt(fields, "cdhash"),
                arch: string_opt(fields, "arch"),
            });
        }
    }
    Ok(log)
}

/// Maps every issue the log reports into its own HBR diagnostic
/// (`HBR-1510`): the message carries the issue's path, message,
/// severity and doc URL; the diagnostic severity rides the issue's own
/// severity; the remediation is the shared fix-and-resubmit guidance.
#[must_use]
pub fn issue_diagnostics(log: &NotaryLog) -> Vec<Diagnostic> {
    log.issues
        .iter()
        .map(|issue| {
            let mut parts = Vec::new();
            if let Some(path) = &issue.path {
                parts.push(format!("path {path}"));
            }
            parts.push(format!("severity {}", issue.severity.as_str()));
            parts.push(format!("message {:?}", issue.message));
            if let Some(doc_url) = &issue.doc_url {
                parts.push(format!("doc URL {doc_url}"));
            }
            Diagnostic::new(
                Code::new(NOTARY_LOG_ISSUE),
                format!(
                    "the notarization log reports an issue: {}",
                    parts.join(", ")
                ),
                "fix every issue the notary service reports and submit again; the \
                 issue's doc URL is Apple's guidance for this issue class, and the \
                 codesign --verify --strict check reproduces the local half before \
                 the next submission",
            )
            .with_severity(issue.severity.as_severity())
        })
        .collect()
}

/// The shared refusal: the log body is not the documented shape.
fn unreadable(detail: &str) -> DistError {
    DistError::NotaryLogUnreadable {
        detail: detail.to_owned(),
    }
}

/// Reads an optional string member (`None` when absent or not a
/// string).
fn string_opt(object: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{NotaryIssueSeverity, parse_notary_log};

    #[test]
    fn the_severity_wire_round_trips_the_documented_strings() {
        assert_eq!(NotaryIssueSeverity::Error.as_str(), "error");
        assert_eq!(NotaryIssueSeverity::Warning.as_str(), "warning");
    }

    #[test]
    fn a_log_without_members_reads_as_the_empty_log() {
        let log = parse_notary_log("{}").expect("the empty log parses");
        assert_eq!(log.issues, [] as [super::NotaryIssue; 0]);
        assert_eq!(log.ticket_contents, [] as [super::NotaryTicketEntry; 0]);
    }
}
