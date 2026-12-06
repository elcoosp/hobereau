//! The [`Report`] collector: many diagnostics, one exit-worthy bundle
//! (milestones/HM-06.md: "Report: severity counts, `has_errors`, stable
//! sort, dedup, exit-code helper (0/1/2)").

use std::collections::BTreeMap;

use crate::diagnostic::Diagnostic;
use crate::severity::Severity;

/// A collected set of diagnostics for one operation (one command, one
/// build). `hbr-cli` renders a `Report` at the end of a run; intermediate
/// crates collect into it instead of returning early on the first issue.
#[derive(Debug, Clone, Default)]
pub struct Report {
    diagnostics: Vec<Diagnostic>,
    usage: bool,
}

impl Report {
    /// Creates an empty report.
    #[must_use]
    pub fn new() -> Self {
        Report::default()
    }

    /// Adds a diagnostic to the report.
    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// The collected diagnostics in insertion order.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// `true` when nothing was collected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty()
    }

    /// The number of collected diagnostics.
    #[must_use]
    pub fn len(&self) -> usize {
        self.diagnostics.len()
    }

    /// Severity counts over the deduplicated set.
    #[must_use]
    pub fn counts(&self) -> BTreeMap<Severity, usize> {
        let mut counts = BTreeMap::new();
        for severity in self.deduplicated().iter().map(Diagnostic::severity) {
            *counts.entry(severity).or_insert(0) += 1;
        }
        counts
    }

    /// `true` when at least one error-severity diagnostic is present.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity() == Severity::Error)
    }

    /// Marks the report as a usage failure (`hobereau.toml`/argv problems);
    /// [`Report::exit_code`] then returns 2 regardless of severities.
    pub fn mark_usage(&mut self) {
        self.usage = true;
    }

    /// Whether this report is a usage failure.
    #[must_use]
    pub const fn is_usage(&self) -> bool {
        self.usage
    }

    /// The exit code for this report (docs/ARCHITECTURE.md A.11): 2 for a
    /// usage failure, 1 when any error-severity diagnostic is present, 0
    /// otherwise.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        if self.usage {
            2
        } else {
            u8::from(self.has_errors())
        }
    }

    /// The diagnostics with exact duplicates removed (first occurrence
    /// kept), insertion order otherwise preserved.
    #[must_use]
    pub fn deduplicated(&self) -> Vec<Diagnostic> {
        let mut seen: Vec<&Diagnostic> = Vec::new();
        let mut out = Vec::new();
        for diagnostic in &self.diagnostics {
            if seen.contains(&diagnostic) {
                continue;
            }
            seen.push(diagnostic);
            out.push(diagnostic.clone());
        }
        out
    }

    /// Removes exact duplicates in place (first occurrence kept).
    pub fn dedup(&mut self) {
        self.diagnostics = self.deduplicated();
    }

    /// Sorts the diagnostics by `(code, message)` with a stable sort, so
    /// equal diagnostics keep their insertion order.
    pub fn sort_stable(&mut self) {
        self.diagnostics
            .sort_by(|a, b| (a.code(), a.message()).cmp(&(b.code(), b.message())));
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;
    use crate::code::Code;

    #[test]
    fn report_collects_in_insertion_order() {
        let mut report = Report::new();
        report.push(Diagnostic::new(
            Code::from_str("HBR-0001").unwrap(),
            "first",
            "remediation",
        ));
        report.push(Diagnostic::new(
            Code::from_str("HBR-0002").unwrap(),
            "second",
            "remediation",
        ));
        assert_eq!(report.len(), 2);
        assert_ne!(report.len(), 0);
        assert_eq!(report.diagnostics()[0].message(), "first");
        assert_eq!(report.diagnostics()[1].message(), "second");
    }

    #[test]
    fn fresh_report_is_empty() {
        let report = Report::default();
        assert_eq!(report.len(), 0);
        assert!(
            report.diagnostics().is_empty(),
            "a fresh report holds no diagnostics"
        );
    }
}
