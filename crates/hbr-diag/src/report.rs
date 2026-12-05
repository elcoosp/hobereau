//! The [`Report`] collector: many diagnostics, one exit-worthy bundle.

use crate::diagnostic::Diagnostic;

/// A collected set of diagnostics for one operation (one command, one
/// build). `hbr-cli` renders a `Report` at the end of a run; intermediate
/// crates collect into it instead of returning early on the first issue.
#[derive(Debug, Clone, Default)]
pub struct Report {
    diagnostics: Vec<Diagnostic>,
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
        assert!(!report.is_empty());
        assert_eq!(report.diagnostics()[0].message(), "first");
        assert_eq!(report.diagnostics()[1].message(), "second");
    }

    #[test]
    fn fresh_report_is_empty() {
        let report = Report::default();
        assert!(report.is_empty());
        assert_eq!(report.len(), 0);
    }
}
