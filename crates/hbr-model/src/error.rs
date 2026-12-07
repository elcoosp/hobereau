//! The `hbr-model` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0401`…`HBR-0412`, docs/ARCHITECTURE.md A.10).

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
    /// `HBR-0409`: a target dependency cycle (HM-18).
    pub const DEPENDENCY_CYCLE: u16 = 409;
    /// `HBR-0410`: a duplicate project/target name (HM-18).
    pub const DUPLICATE_NAME: u16 = 410;
    /// `HBR-0411`: a target without sources (HM-18).
    pub const SOURCES_MISSING: u16 = 411;
    /// `HBR-0412`: a target-kind dependency naming no local target (HM-18).
    pub const DEPENDENCY_UNKNOWN: u16 = 412;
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
    /// A platform outside the phase-1 set (macOS only until HM-66).
    #[error("unknown platform: {detail}")]
    UnknownPlatform {
        /// The offending platform name.
        detail: String,
    },
    /// A target dependency cycle, reported with its path (HM-18 A4).
    #[error("target dependency cycle: {path}")]
    DependencyCycle {
        /// The cycle path (`App -> Lib -> Tool -> App`).
        path: String,
    },
    /// A duplicate project or target name (HM-18 validation).
    #[error("duplicate name: {detail}")]
    DuplicateName {
        /// What is duplicated and where.
        detail: String,
    },
    /// A target without sources (HM-18 validation).
    #[error("target has no sources: {target}")]
    SourcesMissing {
        /// The offending target name.
        target: String,
    },
    /// A target-kind dependency names no target of its project (HM-18
    /// validation).
    #[error("unknown target dependency: {target} depends on {dependency}")]
    DependencyUnknown {
        /// The depending target.
        target: String,
        /// The missing dependency name.
        dependency: String,
    },
}

impl ModelError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0401` manifest, `HBR-0402` settings expansion, `HBR-0403`
    /// unknown product, `HBR-0404` unknown platform, `HBR-0409`
    /// dependency cycle, `HBR-0410` duplicate name, `HBR-0411` sources
    /// missing, `HBR-0412` dependency unknown.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            ModelError::Manifest { detail } => (
                codes::MANIFEST,
                format!("manifest is invalid: {detail}"),
                "fix hobereau.toml per docs/ARCHITECTURE.md A.11; [project] requires name, \
                 platforms and min_os"
                    .to_owned(),
            ),
            ModelError::SettingsExpansion { detail } => (
                codes::SETTINGS_EXPANSION,
                format!("settings expansion failed: {detail}"),
                "use $(VAR) or $(VAR:identifier) referencing a variable defined on the settings \
                 stack; unsupported modifiers fail closed"
                    .to_owned(),
            ),
            ModelError::UnknownProduct { detail } => (
                codes::UNKNOWN_PRODUCT,
                format!("unknown product type: {detail}"),
                "use one of Application, Framework, StaticLib, DynamicLib, Bundle, \
                 AppExtension, TestBundle, CommandLineTool or XCFramework; unknown product \
                 types fail closed"
                    .to_owned(),
            ),
            ModelError::UnknownPlatform { detail } => (
                codes::UNKNOWN_PLATFORM,
                format!("unknown platform: {detail}"),
                "phase 1 targets macOS only; the platform fence lifts with HM-66".to_owned(),
            ),
            ModelError::DependencyCycle { path } => (
                codes::DEPENDENCY_CYCLE,
                format!("target dependency cycle: {path}"),
                "break the cycle between the named targets; the message carries the path"
                    .to_owned(),
            ),
            ModelError::DuplicateName { detail } => (
                codes::DUPLICATE_NAME,
                format!("duplicate name: {detail}"),
                "rename one of the duplicated projects or targets; names are unique per \
                 workspace (projects) and per project (targets)"
                    .to_owned(),
            ),
            ModelError::SourcesMissing { target } => (
                codes::SOURCES_MISSING,
                format!("target has no sources: {target}"),
                "add source files to the target or remove it; aggregate-only targets arrive \
                 with their own milestones"
                    .to_owned(),
            ),
            ModelError::DependencyUnknown { target, dependency } => (
                codes::DEPENDENCY_UNKNOWN,
                format!("unknown target dependency: {target} depends on {dependency}"),
                "add the named target to the project or change the dependency kind; only \
                 target-kind edges resolve locally"
                    .to_owned(),
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation).with_context("origin", "hbr-model")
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
            (
                ModelError::DependencyCycle {
                    path: "A -> B -> A".to_owned(),
                },
                "HBR-0409",
            ),
            (
                ModelError::DuplicateName {
                    detail: "target \"A\" twice".to_owned(),
                },
                "HBR-0410",
            ),
            (
                ModelError::SourcesMissing {
                    target: "A".to_owned(),
                },
                "HBR-0411",
            ),
            (
                ModelError::DependencyUnknown {
                    target: "A".to_owned(),
                    dependency: "Ghost".to_owned(),
                },
                "HBR-0412",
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
