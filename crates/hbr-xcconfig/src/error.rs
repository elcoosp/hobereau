//! The `hbr-xcconfig` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1201`…`HBR-1204`, the `HBR-12xx` block allocated by HM-34 per
//! the ROADMAP A.5 crate table). Every variant carries a [`Span`] — HM-34
//! A3: "Every error carries a source span."

use hbr_diag::{Code, Diagnostic, Severity, Span};
use serde::Serialize;

/// The 1-based diagnostic codes for this crate, per the append-only
/// registry (`crates/hbr-diag/registry.toml`).
mod codes {
    /// `HBR-1201`: syntax error (bad directive, missing `=`, unterminated
    /// string or condition, unexpected character).
    pub const SYNTAX: u16 = 1201;
    /// `HBR-1202`: a non-optional `#include` could not be resolved to an
    /// existing file.
    pub const INCLUDE_NOT_FOUND: u16 = 1202;
    /// `HBR-1203`: an `#include` would close a cycle; the inclusion is
    /// skipped and the cycle is reported (warning severity).
    pub const INCLUDE_CYCLE: u16 = 1203;
    /// `HBR-1204`: a file (root or included) exists but cannot be read.
    pub const UNREADABLE: u16 = 1204;
}

/// Errors raised while parsing and resolving `.xcconfig` files. Every
/// variant maps to a registered HBR code via [`XcconfigError::diagnostic`]
/// (§A.10 convention) and carries the [`Span`] of the offending source
/// text (HM-34 A3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, thiserror::Error)]
pub enum XcconfigError {
    /// A line does not parse: an unsupported directive, a missing `=`, an
    /// unterminated include string or condition, an unexpected character.
    /// Parsing recovers at the next line (the Swift Build parser is
    /// lenient the same way), so one file can carry several of these.
    #[error("xcconfig syntax error: {message}")]
    Syntax {
        /// What failed, in the registry message template's `{detail}` slot.
        message: String,
        /// The span of the offending line or token.
        span: Span,
    },
    /// A non-optional `#include` resolved to no existing file (the
    /// optional `#include?` form skips missing files silently instead).
    #[error("could not find included file: {request}")]
    IncludeNotFound {
        /// The quoted request as written in the directive.
        request: String,
        /// The candidate paths that were tried, in order.
        searched: Vec<String>,
        /// The span of the directive that asked for the file.
        span: Span,
    },
    /// An `#include` would close a cycle (`a includes b includes a`). The
    /// inclusion is skipped and the cycle is named (the Swift Build
    /// loader behavior, reported as a warning, not an error).
    #[error("include cycle skipped: {}", cycle.join(" -> "))]
    IncludeCycle {
        /// The cycle path, from the first occurrence of the repeated file
        /// through the directive that closes the cycle (inclusive).
        cycle: Vec<String>,
        /// The span of the directive that closes the cycle.
        span: Span,
    },
    /// A file exists but cannot be read (permissions, a directory, invalid
    /// UTF-8). For an included file the span is the directive; for a root
    /// file there is no directive, so the span anchors at the file start
    /// (`1:1`).
    #[error("xcconfig file is unreadable: {path} ({detail})")]
    Unreadable {
        /// The file that could not be read.
        path: String,
        /// The underlying I/O or decoding failure.
        detail: String,
        /// The directive that referenced the file, or the file start.
        span: Span,
    },
}

impl XcconfigError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-1201` syntax, `HBR-1202` missing include, `HBR-1203` cycle
    /// (warning), `HBR-1204` unreadable. Every diagnostic carries exactly
    /// one primary label with the variant's span (HM-34 A3).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, label, span) = match self {
            XcconfigError::Syntax { message, span } => (
                codes::SYNTAX,
                format!("xcconfig syntax error: {message}"),
                "fix the line at the reported span; assignments are \
                 KEY[conditions] = value and directives are #include and \
                 #include? with quoted paths",
                "the syntax error",
                span,
            ),
            XcconfigError::IncludeNotFound {
                request,
                searched,
                span,
            } => (
                codes::INCLUDE_NOT_FOUND,
                format!(
                    "could not find included file: {request} (searched {})",
                    searched.join(", ")
                ),
                "check the quoted path against the including file's \
                 directory, or the DEVELOPER_DIR form for paths under \
                 <DEVELOPER_DIR>, or use the optional #include? form",
                "the include that could not be resolved",
                span,
            ),
            XcconfigError::IncludeCycle { cycle, span } => (
                codes::INCLUDE_CYCLE,
                format!("include cycle skipped: {}", cycle.join(" -> ")),
                "remove the include that closes the cycle; the whole cycle \
                 path is named in the message",
                "the include that closes the cycle",
                span,
            ),
            XcconfigError::Unreadable { path, detail, span } => (
                codes::UNREADABLE,
                format!("xcconfig file is unreadable: {path} ({detail})"),
                "check that the file is a readable regular file with UTF-8 \
                 content",
                "the file that could not be read",
                span,
            ),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-xcconfig")
            .with_label(span.clone(), label, true);
        if matches!(self, XcconfigError::IncludeCycle { .. }) {
            diagnostic = diagnostic.with_severity(Severity::Warning);
        }
        diagnostic
    }
}

/// Convenience alias for `hbr-xcconfig` results.
pub type XcconfigResult<T> = Result<T, XcconfigError>;

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                XcconfigError::Syntax {
                    message: "unexpected character '?'".to_owned(),
                    span: Span::new("a.xcconfig", 1, 1, 1, 2),
                },
                "HBR-1201",
                Severity::Error,
            ),
            (
                XcconfigError::IncludeNotFound {
                    request: "missing.xcconfig".to_owned(),
                    searched: vec!["missing.xcconfig".to_owned()],
                    span: Span::new("root.xcconfig", 3, 1, 3, 20),
                },
                "HBR-1202",
                Severity::Error,
            ),
            (
                XcconfigError::IncludeCycle {
                    cycle: vec!["a.xcconfig".to_owned(), "b.xcconfig".to_owned()],
                    span: Span::new("b.xcconfig", 1, 1, 1, 22),
                },
                "HBR-1203",
                Severity::Warning,
            ),
            (
                XcconfigError::Unreadable {
                    path: "gone.xcconfig".to_owned(),
                    detail: "is a directory".to_owned(),
                    span: Span::new("gone.xcconfig", 1, 1, 1, 1),
                },
                "HBR-1204",
                Severity::Error,
            ),
        ];
        for (error, code, severity) in cases {
            let diagnostic = error.diagnostic();
            assert_eq!(
                diagnostic.code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(diagnostic.severity(), severity, "{code} severity");
            assert_eq!(
                diagnostic.context().get("origin").map(String::as_str),
                Some("hbr-xcconfig")
            );
            // HM-34 A3: exactly one primary label, pointing at the span
            // the variant carries.
            let primary = diagnostic
                .labels()
                .iter()
                .filter(|label| label.primary)
                .count();
            assert_eq!(primary, 1, "{code} carries one primary label");
        }
    }

    #[test]
    fn the_cycle_message_names_the_path() {
        let error = XcconfigError::IncludeCycle {
            cycle: vec!["a.xcconfig".to_owned(), "b.xcconfig".to_owned()],
            span: Span::new("b.xcconfig", 1, 1, 1, 2),
        };
        assert_eq!(
            error.to_string(),
            "include cycle skipped: a.xcconfig -> b.xcconfig"
        );
    }
}
