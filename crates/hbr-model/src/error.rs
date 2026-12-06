//! The `hbr-model` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0401`…`HBR-0404`, docs/ARCHITECTURE.md §8).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0401`: the `hobereau.toml` manifest is invalid.
    pub const MANIFEST: u16 = 401;
    /// `HBR-0402`: settings expansion failed (unknown variable, unsupported
    /// modifier, unterminated reference).
    pub const SETTINGS_EXPANSION: u16 = 402;
    /// `HBR-0403`: unknown product type.
    pub const UNKNOWN_PRODUCT: u16 = 403;
    /// `HBR-0404`: unknown platform.
    pub const UNKNOWN_PLATFORM: u16 = 404;
}

/// Errors raised by `hbr-model` lowering and expansion. Every variant maps
/// to a registered HBR code via [`ModelError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    /// The `hobereau.toml` manifest failed to parse or violated the §7
    /// phase-1 schema.
    #[error("manifest is invalid: {detail}")]
    Manifest {
        /// What was wrong and where.
        detail: String,
    },
    /// A `$(VAR)` / `$(VAR:identifier)` reference failed to expand
    /// (unknown variable, unsupported modifier, unterminated reference).
    #[error("settings expansion failed: {detail}")]
    SettingsExpansion {
        /// The failing reference and why it failed.
        detail: String,
    },
    /// A product name outside the closed §5.6 set (A3: never a silent
    /// skip).
    #[error("unknown product type: {detail}")]
    UnknownProduct {
        /// The offending product name.
        detail: String,
    },
    /// A platform outside the phase-1 set (macOS only, §1 non-goals).
    #[error("unknown platform: {detail}")]
    UnknownPlatform {
        /// The offending platform name.
        detail: String,
    },
}

impl ModelError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0401` manifest, `HBR-0402` settings expansion, `HBR-0403`
    /// unknown product, `HBR-0404` unknown platform.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            ModelError::Manifest { detail } => (
                codes::MANIFEST,
                format!("manifest is invalid: {detail}"),
                "fix hobereau.toml per docs/ARCHITECTURE.md §7; [project] requires name, \
                 platforms and min_os",
                detail,
            ),
            ModelError::SettingsExpansion { detail } => (
                codes::SETTINGS_EXPANSION,
                format!("settings expansion failed: {detail}"),
                "use $(VAR) or $(VAR:identifier) referencing a variable defined on the settings \
                 stack; unsupported modifiers fail closed",
                detail,
            ),
            ModelError::UnknownProduct { detail } => (
                codes::UNKNOWN_PRODUCT,
                format!("unknown product type: {detail}"),
                "use one of Application, Framework, StaticLib, DynamicLib, Bundle, \
                 AppExtension, TestBundle (§5.6); unknown product types fail closed",
                detail,
            ),
            ModelError::UnknownPlatform { detail } => (
                codes::UNKNOWN_PLATFORM,
                format!("unknown platform: {detail}"),
                "phase 1 targets macOS only (docs/ARCHITECTURE.md §1 non-goals)",
                detail,
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-model")
            .with_context("detail", detail.clone())
    }
}

/// Convenience alias for `hbr-model` results.
pub type ModelResult<T> = Result<T, ModelError>;

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                ModelError::Manifest {
                    detail: "missing name".to_owned(),
                },
                "HBR-0401",
            ),
            (
                ModelError::SettingsExpansion {
                    detail: "$(A:B) unsupported".to_owned(),
                },
                "HBR-0402",
            ),
            (
                ModelError::UnknownProduct {
                    detail: "SharedLibrary".to_owned(),
                },
                "HBR-0403",
            ),
            (
                ModelError::UnknownPlatform {
                    detail: "iphoneos".to_owned(),
                },
                "HBR-0404",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code")
            );
            assert!(
                !error.diagnostic().remediation().is_empty(),
                "remediation present for {code}"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-model")
            );
        }
    }

    #[test]
    fn display_matches_thiserror_template() {
        let error = ModelError::UnknownProduct {
            detail: "nope".to_owned(),
        };
        assert_eq!(error.to_string(), "unknown product type: nope");
    }
}
