//! The [`Diagnostic`] type: code + severity + message + remediation +
//! context + labels + notes + optional fix + related diagnostics
//! (docs/ARCHITECTURE.md A.10; milestones/HM-06.md).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::code::Code;
use crate::severity::Severity;
use crate::span::{Fix, Label, Span, TextEdit};

/// A typed diagnostic: a stable [`Code`], a [`Severity`], a rendered
/// message, a remediation hint, structured context, source labels, notes,
/// an optional fix and related diagnostics. Every crate error maps into a
/// `Diagnostic` via its `fn diagnostic(&self) -> Diagnostic` implementation.
///
/// Context is a `BTreeMap` so renders are deterministic (sorted keys). The
/// serde shape is the append-only diagnostics JSON schema v1: existing
/// fields never change meaning, new fields are additive.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    code: Code,
    severity: Severity,
    message: String,
    remediation: String,
    context: BTreeMap<String, String>,
    labels: Vec<Label>,
    notes: Vec<String>,
    fix: Option<Fix>,
    related: Vec<Diagnostic>,
}

impl Diagnostic {
    /// Creates an error-severity diagnostic from a registered [`Code`], a
    /// rendered message and a remediation hint.
    #[must_use]
    pub fn new(code: Code, message: impl Into<String>, remediation: impl Into<String>) -> Self {
        Diagnostic {
            code,
            severity: Severity::Error,
            message: message.into(),
            remediation: remediation.into(),
            context: BTreeMap::new(),
            labels: Vec::new(),
            notes: Vec::new(),
            fix: None,
            related: Vec::new(),
        }
    }

    /// Adds one structured context entry (builder style). Keys must be added
    /// once; a repeated key overwrites the earlier value.
    #[must_use]
    pub fn with_context(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.context.insert(key.into(), value.into());
        self
    }

    /// Sets the severity (builder style). New diagnostics default to
    /// [`Severity::Error`].
    #[must_use]
    pub fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// Adds one source label (builder style); `primary` marks the label the
    /// snippets underline.
    #[must_use]
    pub fn with_label(mut self, span: Span, message: impl Into<String>, primary: bool) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary,
        });
        self
    }

    /// Adds one free-form note line (builder style).
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Attaches a suggested fix: a title plus one replacement per span
    /// (builder style). A second call replaces the fix.
    #[must_use]
    pub fn with_fix(
        mut self,
        title: impl Into<String>,
        span: Span,
        replacement: impl Into<String>,
    ) -> Self {
        self.fix = Some(Fix {
            title: title.into(),
            edits: vec![TextEdit {
                span,
                replacement: replacement.into(),
            }],
        });
        self
    }

    /// Attaches one related diagnostic (builder style).
    #[must_use]
    pub fn with_related(mut self, related: Diagnostic) -> Self {
        self.related.push(related);
        self
    }

    /// The stable code identifying this diagnostic.
    #[must_use]
    pub const fn code(&self) -> Code {
        self.code
    }

    /// The severity of this diagnostic.
    #[must_use]
    pub const fn severity(&self) -> Severity {
        self.severity
    }

    /// The rendered message (template placeholders already substituted).
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The remediation hint telling the user how to fix the condition.
    #[must_use]
    pub fn remediation(&self) -> &str {
        &self.remediation
    }

    /// The structured context (sorted by key).
    #[must_use]
    pub const fn context(&self) -> &BTreeMap<String, String> {
        &self.context
    }

    /// The source labels, in the order they were added.
    #[must_use]
    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    /// The free-form notes, in the order they were added.
    #[must_use]
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// The optional suggested fix.
    #[must_use]
    pub const fn fix(&self) -> Option<&Fix> {
        self.fix.as_ref()
    }

    /// The related diagnostics, in the order they were added.
    #[must_use]
    pub fn related(&self) -> &[Diagnostic] {
        &self.related
    }

    /// The redacted copy of this diagnostic (HM-79 A2): every string
    /// field — message, remediation, context values, notes, label
    /// messages, the fix title and its replacements, and the related
    /// diagnostics recursively — passes through `scrub`. The code,
    /// severity and spans are structural and pass through unchanged.
    #[must_use]
    pub fn redacted(&self, scrub: &dyn Fn(&str) -> String) -> Diagnostic {
        Diagnostic {
            code: self.code,
            severity: self.severity,
            message: scrub(&self.message),
            remediation: scrub(&self.remediation),
            context: self
                .context
                .iter()
                .map(|(key, value)| (key.clone(), scrub(value)))
                .collect(),
            labels: self
                .labels
                .iter()
                .map(|label| Label {
                    span: label.span.clone(),
                    message: scrub(&label.message),
                    primary: label.primary,
                })
                .collect(),
            notes: self.notes.iter().map(|note| scrub(note)).collect(),
            fix: self.fix.as_ref().map(|fix| Fix {
                title: scrub(&fix.title),
                edits: fix
                    .edits
                    .iter()
                    .map(|edit| TextEdit {
                        span: edit.span.clone(),
                        replacement: scrub(&edit.replacement),
                    })
                    .collect(),
            }),
            related: self
                .related
                .iter()
                .map(|related| related.redacted(scrub))
                .collect(),
        }
    }
}

impl fmt::Debug for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;
    use crate::code::Code;

    #[test]
    fn new_defaults_to_error_severity() {
        let diagnostic = Diagnostic::new(Code::from_str("HBR-0001").unwrap(), "m", "r");
        assert_eq!(diagnostic.severity(), Severity::Error);
        assert_eq!(diagnostic.labels(), [] as [Label; 0]);
        assert_eq!(diagnostic.notes(), [] as [String; 0]);
        assert!(diagnostic.fix().is_none());
        assert_eq!(diagnostic.related(), [] as [Diagnostic; 0]);
    }
}
