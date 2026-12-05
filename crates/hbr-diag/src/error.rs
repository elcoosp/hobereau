//! The crate error type and the error → [`Diagnostic`] mapping pattern.

use crate::code::Code;
use crate::diagnostic::Diagnostic;

/// Errors raised inside `hbr-diag` itself. This is the reference
/// implementation of the §8 convention: every crate error is a
/// `thiserror` enum implementing `fn diagnostic(&self) -> Diagnostic`.
#[derive(Debug, thiserror::Error)]
pub enum DiagError {
    /// The append-only registry failed validation (parse error, duplicate
    /// code, out-of-range code, missing field).
    #[error("diagnostic registry is invalid: {0}")]
    Registry(String),
    /// A diagnostic code string is malformed (not `HBR-XXXX`).
    #[error("diagnostic code is invalid: {0}")]
    Code(String),
}

impl DiagError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// - [`DiagError::Registry`] → `HBR-0001`
    /// - [`DiagError::Code`] → `HBR-0002`
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            DiagError::Registry(detail) => Diagnostic::new(
                Code::new(1),
                format!("diagnostic registry is invalid: {detail}"),
                "fix crates/hbr-diag/registry.toml; entries must be unique, strictly ascending \
                 HBR-4-digit codes inside the owning crate's range",
            )
            .with_context("detail", detail.clone())
            .with_context("origin", "hbr-diag"),
            DiagError::Code(detail) => Diagnostic::new(
                Code::new(2),
                format!("diagnostic code is invalid: {detail}"),
                "use an HBR-4-digit code that is registered in crates/hbr-diag/registry.toml",
            )
            .with_context("detail", detail.clone())
            .with_context("origin", "hbr-diag"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn registry_error_maps_to_hbr_0001() {
        let error = DiagError::Registry("duplicate code HBR-0009".to_owned());
        let diag = error.diagnostic();
        assert_eq!(diag.code(), Code::from_str("HBR-0001").unwrap());
        assert_eq!(
            diag.message(),
            "diagnostic registry is invalid: duplicate code HBR-0009"
        );
        assert_eq!(
            diag.context().get("detail").map(String::as_str),
            Some("duplicate code HBR-0009")
        );
    }

    #[test]
    fn code_error_maps_to_hbr_0002() {
        let error = DiagError::Code("missing HBR- prefix: 0002".to_owned());
        let diag = error.diagnostic();
        assert_eq!(diag.code(), Code::from_str("HBR-0002").unwrap());
        assert_eq!(
            diag.message(),
            "diagnostic code is invalid: missing HBR- prefix: 0002"
        );
    }

    #[test]
    fn display_matches_thiserror_template() {
        assert_eq!(
            DiagError::Registry("bad".to_owned()).to_string(),
            "diagnostic registry is invalid: bad"
        );
    }
}
