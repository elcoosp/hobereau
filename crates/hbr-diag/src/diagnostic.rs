//! The [`Diagnostic`] type: code + message + remediation + context.

use std::collections::BTreeMap;
use std::fmt;

use crate::code::Code;

/// A typed diagnostic: a stable [`Code`], a rendered message, a remediation
/// hint, and structured context (docs/ARCHITECTURE.md §8: "code + context +
/// remediation"). Every crate error maps into a `Diagnostic` via its
/// `fn diagnostic(&self) -> Diagnostic` implementation.
///
/// Context is a `BTreeMap` so renders are deterministic (sorted keys).
#[derive(Clone, PartialEq, Eq)]
pub struct Diagnostic {
    code: Code,
    message: String,
    remediation: String,
    context: BTreeMap<String, String>,
}

impl Diagnostic {
    /// Creates a diagnostic from a registered [`Code`], a rendered message
    /// and a remediation hint.
    #[must_use]
    pub fn new(code: Code, message: impl Into<String>, remediation: impl Into<String>) -> Self {
        Diagnostic {
            code,
            message: message.into(),
            remediation: remediation.into(),
            context: BTreeMap::new(),
        }
    }

    /// Adds one structured context entry (builder style). Keys must be added
    /// once; a repeated key overwrites the earlier value.
    #[must_use]
    pub fn with_context(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.context.insert(key.into(), value.into());
        self
    }

    /// The stable code identifying this diagnostic.
    #[must_use]
    pub const fn code(&self) -> Code {
        self.code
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
    fn context_overwrites_repeated_keys() {
        let diag = Diagnostic::new(
            Code::from_str("HBR-0002").unwrap(),
            "message",
            "remediation",
        )
        .with_context("key", "first")
        .with_context("key", "second");
        assert_eq!(
            diag.context().get("key").map(String::as_str),
            Some("second")
        );
    }
}
