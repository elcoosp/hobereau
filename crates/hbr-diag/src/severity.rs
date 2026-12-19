//! The [`Severity`] levels (milestones/HM-06.md scope: "Severity {Error,
//! Warning, Note, Help}").

use serde::{Deserialize, Serialize};
use std::fmt;

/// How severe one diagnostic is. Errors fail the run; warnings, notes and
/// help decorate it.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The operation failed; the exit code is 1.
    #[default]
    Error,
    /// Suspicious but the operation continued.
    Warning,
    /// Informational context.
    Note,
    /// A hint for the user.
    Help,
}

impl Severity {
    /// The SARIF 2.1.0 `level` string; SARIF has no `help` level, so
    /// [`Severity::Help`] renders as `note`.
    #[must_use]
    pub const fn sarif_level(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note | Severity::Help => "note",
        }
    }

    /// The LSP/BSP numeric severity (1 error … 4 hint; the 0-based range
    /// conversion is handled by the span, not the severity).
    #[must_use]
    pub const fn lsp_severity(self) -> u8 {
        match self {
            Severity::Error => 1,
            Severity::Warning => 2,
            Severity::Note => 3,
            Severity::Help => 4,
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Severity::Error => write!(f, "error"),
            Severity::Warning => write!(f, "warning"),
            Severity::Note => write!(f, "note"),
            Severity::Help => write!(f, "help"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_error_and_display_is_lowercase() {
        assert_eq!(Severity::default(), Severity::Error);
        assert_eq!(Severity::Warning.to_string(), "warning");
    }
}
