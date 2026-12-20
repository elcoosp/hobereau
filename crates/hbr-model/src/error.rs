//! The `hbr-model` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0401`…`HBR-0419` and the model's second block `HBR-3201`…,
//! docs/ARCHITECTURE.md A.10).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-0401`: the `hobereau.toml` manifest is invalid.
    pub const MANIFEST: u16 = 401;
    /// `HBR-0402`: settings expansion failed (unknown variable,
    /// unterminated reference, expansion depth exceeded).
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
    /// `HBR-0413`: an unsupported settings modifier (HM-19).
    pub const SETTINGS_MODIFIER_UNKNOWN: u16 = 413;
    /// `HBR-0414`: a settings expansion cycle, named by its path (HM-19).
    pub const SETTINGS_CYCLE: u16 = 414;
    /// `HBR-0415`: an invalid conditional settings key (HM-19).
    pub const SETTINGS_CONDITION_INVALID: u16 = 415;
    /// `HBR-0416`: an unknown configuration key (HM-20 warning).
    pub const CONFIG_UNKNOWN_KEY: u16 = 416;
    /// `HBR-0417`: an invalid configuration value or reserved-table
    /// content (HM-20).
    pub const CONFIG_INVALID_VALUE: u16 = 417;
    /// `HBR-0418`: an unsupported config schema version (HM-20).
    pub const CONFIG_SCHEMA_VERSION: u16 = 418;
    /// `HBR-0419`: a shell script phase or build rule is not trusted, so
    /// its execution is refused (HM-37; the trust model arrives with
    /// HM-52).
    pub const SCRIPT_UNTRUSTED: u16 = 419;
    /// `HBR-3201`: a (platform, arch) combination no destination admits
    /// (HM-66 A4; the second model block, allocated 3201..3299 per the
    /// HM-35/HM-44 second-block precedent).
    pub const PLATFORM_ARCH_UNSUPPORTED: u16 = 3201;
    /// `HBR-3202`: a destination environment the platform does not admit
    /// (a macOS simulator, a Catalyst device — HM-66).
    pub const DESTINATION_ENVIRONMENT_UNSUPPORTED: u16 = 3202;
    /// `HBR-3203`: an architecture outside the four-arch set (HM-66).
    pub const UNKNOWN_ARCH: u16 = 3203;
    /// `HBR-3204`: a product type hobereau deliberately refuses — kernel
    /// extensions and `DriverKit` drivers (HM-70 A3; the FENCE).
    pub const PRODUCT_TYPE_UNSUPPORTED: u16 = 3204;
    /// `HBR-3205`: a credential file carries a permissive mode (HM-79
    /// A3; the model's 04xx block is exhausted through 0419, so the
    /// credential diagnostics continue the second block per the
    /// HM-35/HM-44/HM-66 precedent).
    pub const CREDENTIAL_MODE_REFUSED: u16 = 3205;
    /// `HBR-3206`: a credential source is missing or unreadable (HM-79).
    pub const CREDENTIAL_UNREADABLE: u16 = 3206;
    /// `HBR-3207`: a requested target names no declared target of the
    /// project (HM-122 A1; the scale closure selector's typed refusal —
    /// the 04xx block is exhausted through 0419, so the scale
    /// diagnostics continue the second block per the
    /// HM-35/HM-44/HM-66/HM-79 precedent).
    pub const SCALE_TARGET_UNKNOWN: u16 = 3207;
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
    /// A `$(VAR)` / `$(VAR:modifier)` reference failed to expand (unknown
    /// variable, unterminated reference, expansion depth exceeded).
    #[error("settings expansion failed: {detail}")]
    SettingsExpansion {
        /// The failing reference and why it failed.
        detail: String,
    },
    /// A settings modifier outside the HM-19 documented set (HM-19 A2:
    /// fail closed, never a silent skip).
    #[error("unknown settings modifier: {detail}")]
    SettingsModifierUnknown {
        /// The failing reference and the unsupported modifier.
        detail: String,
    },
    /// A settings expansion cycle, reported with its path (HM-19 A5).
    #[error("settings expansion cycle: {path}")]
    SettingsCycle {
        /// The cycle path (`A -> B -> A`).
        path: String,
    },
    /// A conditional settings key outside the HM-19 condition syntax (an
    /// unknown parameter or a malformed bracket).
    #[error("conditional setting is invalid: {detail}")]
    SettingsConditionInvalid {
        /// The offending key and why it is invalid.
        detail: String,
    },
    /// A configuration value that cannot be coerced to the schema type,
    /// or content inside a reserved table (HM-20).
    #[error("config value is invalid: {detail}")]
    ConfigInvalidValue {
        /// The offending key and why the value is invalid.
        detail: String,
    },
    /// A configuration document whose `schema_version` is newer than
    /// this build understands (HM-20).
    #[error("config schema version is unsupported: {detail}")]
    ConfigSchemaVersion {
        /// The offending version and the supported one.
        detail: String,
    },
    /// A product name outside the closed §5.6 set (A3: never a silent
    /// skip).
    #[error("unknown product type: {detail}")]
    UnknownProduct {
        /// The offending product name.
        detail: String,
    },
    /// A product type hobereau deliberately refuses — kernel extensions
    /// and `DriverKit` drivers (the A.1 non-goals; the HM-70 FENCE). The
    /// refusal names the type (HM-70 A3), never reading like a typo.
    #[error("unsupported product type: {detail}")]
    ProductTypeUnsupported {
        /// The offending spelling and the type's Apple name.
        detail: String,
    },
    /// A credential file carries a permissive mode: any group/other or
    /// executable bit set (HM-79 A3).
    #[error("credential file mode is permissive: {origin} carries mode {mode}")]
    CredentialModeRefused {
        /// The credential source description.
        origin: String,
        /// The offending mode, octal.
        mode: String,
    },
    /// A credential source is missing or unreadable (HM-79).
    #[error("credential source is unreadable: {origin}: {detail}")]
    CredentialUnreadable {
        /// The credential source description.
        origin: String,
        /// The underlying error text.
        detail: String,
    },
    /// A requested target names no declared target of the project (HM-122
    /// A1: the closure selector refuses unknown requests — never an empty
    /// closure).
    #[error("requested target is unknown: {detail}")]
    ScaleTargetUnknown {
        /// The requested target name.
        detail: String,
    },
    /// A platform outside the platform set (HM-66 widened the set from
    /// the phase-1 macOS-only fence; unknown names still fail closed).
    #[error("unknown platform: {detail}")]
    UnknownPlatform {
        /// The offending platform name.
        detail: String,
    },
    /// An architecture outside the four-arch set (HM-66).
    #[error("unknown architecture: {detail}")]
    UnknownArch {
        /// The offending architecture name.
        detail: String,
    },
    /// A (platform, arch) combination no destination admits (HM-66 A4:
    /// a typed diagnostic, never a late link failure).
    #[error("the {arch} architecture is not supported on {platform}: {detail}")]
    PlatformArchUnsupported {
        /// The platform of the refused combination.
        platform: String,
        /// The refused architecture.
        arch: String,
        /// The detail (which destination refused and why).
        detail: String,
    },
    /// A destination environment the platform does not admit — a macOS
    /// simulator, a Catalyst device (HM-66).
    #[error("destination environment is unsupported: {detail}")]
    DestinationEnvironmentUnsupported {
        /// The refused pair and the admitted environments.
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
    /// A shell script phase or build rule refuses to execute because no
    /// trust decision cleared it (HM-37 A2: "rejected with an HBR code
    /// unless trusted (HM-52)"; nothing trusts a script before the
    /// `hbr-trust` milestone).
    #[error("script is not trusted: {detail}")]
    ScriptUntrusted {
        /// Which script record refused, and why.
        detail: String,
    },
}

impl ModelError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0401` manifest, `HBR-0402` settings expansion, `HBR-0403`
    /// unknown product, `HBR-0404` unknown platform, `HBR-0409`
    /// dependency cycle, `HBR-0410` duplicate name, `HBR-0411` sources
    /// missing, `HBR-0412` dependency unknown, `HBR-0413` unknown
    /// settings modifier, `HBR-0414` settings cycle, `HBR-0415`
    /// invalid conditional setting, `HBR-0416` unknown config key
    /// (warning), `HBR-0417` invalid config value, `HBR-0418`
    /// unsupported config schema version, `HBR-0419` untrusted script.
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
            ModelError::UnknownProduct { detail } => (
                codes::UNKNOWN_PRODUCT,
                format!("unknown product type: {detail}"),
                "use one of Application, Framework, StaticLib, DynamicLib, Bundle, \
                 AppExtension, TestBundle, CommandLineTool or XCFramework; unknown product \
                 types fail closed"
                    .to_owned(),
            ),
            ModelError::ProductTypeUnsupported { detail } => (
                codes::PRODUCT_TYPE_UNSUPPORTED,
                format!("unsupported product type: {detail}"),
                "hobereau builds no kernel extensions (kext) or DriverKit drivers (dext) — \
                 the A.1 non-goals and the HM-70 FENCE; drop the target from the workspace \
                 or keep it building with the Apple toolchain"
                    .to_owned(),
            ),
            ModelError::UnknownPlatform { detail } => (
                codes::UNKNOWN_PLATFORM,
                format!("unknown platform: {detail}"),
                "use one of macos, ios, tvos, watchos, visionos or catalyst; unknown \
                 platforms fail closed"
                    .to_owned(),
            ),
            ModelError::UnknownArch { detail } => (
                codes::UNKNOWN_ARCH,
                format!("unknown architecture: {detail}"),
                "use one of arm64, arm64e, x86_64 or arm64_32; unknown architectures fail \
                 closed, never a silent skip"
                    .to_owned(),
            ),
            ModelError::PlatformArchUnsupported {
                platform,
                arch,
                detail,
            } => (
                codes::PLATFORM_ARCH_UNSUPPORTED,
                format!("the {arch} architecture is not supported on {platform}: {detail}"),
                "pick an architecture the destination admits (see SUPPORTED archs per \
                 platform) or drop the arch from ARCHS; unsupported combinations refuse \
                 typed, never as a late link failure"
                    .to_owned(),
            ),
            ModelError::DestinationEnvironmentUnsupported { detail } => (
                codes::DESTINATION_ENVIRONMENT_UNSUPPORTED,
                format!("destination environment is unsupported: {detail}"),
                "use an environment the platform admits (macOS and Catalyst have no \
                 simulator; watchOS/visionOS/iOS/tvOS carry device and simulator)"
                    .to_owned(),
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
            ModelError::ScriptUntrusted { detail } => (
                codes::SCRIPT_UNTRUSTED,
                format!("script is not trusted: {detail}"),
                "remove the script phase or build rule, or wait for the trust model (HM-52): \
                 scripts execute only after a recorded trust decision clears them"
                    .to_owned(),
            ),
            ModelError::CredentialModeRefused { origin, mode } => (
                codes::CREDENTIAL_MODE_REFUSED,
                format!("credential file mode is permissive: {origin} carries mode {mode}"),
                "restrict the credential file to the owner only (chmod 0600 on the named file) and re-run; group, other and executable bits refuse the read"
                    .to_owned(),
            ),
            ModelError::CredentialUnreadable { origin, detail } => (
                codes::CREDENTIAL_UNREADABLE,
                format!("credential source is unreadable: {origin}: {detail}"),
                "create the credential source and make it readable by the owner only; file sources must exist with mode 0600"
                    .to_owned(),
            ),
            ModelError::ScaleTargetUnknown { detail } => (
                codes::SCALE_TARGET_UNKNOWN,
                format!("requested target is unknown: {detail}"),
                "request a target the manifest declares; list the declared targets with `hobereau list`"
                    .to_owned(),
            ),
            // Only the settings/config variants reach the helper.
            _ => settings_diagnostic(self),
        };
        Diagnostic::new(Code::new(code), message, remediation).with_context("origin", "hbr-model")
    }
}

/// The settings-expansion and configuration diagnostics (`HBR-0402`,
/// `HBR-0413`..`HBR-0418`) — split from [`ModelError::diagnostic`] to
/// keep every function under the workspace's function-length bound.
fn settings_diagnostic(error: &ModelError) -> (u16, String, String) {
    match error {
        ModelError::SettingsExpansion { detail } => (
            codes::SETTINGS_EXPANSION,
            format!("settings expansion failed: {detail}"),
            "use $(VAR) or $(VAR:modifier) referencing a variable defined on the settings \
             stack; unknown variables and unterminated references fail closed"
                .to_owned(),
        ),
        ModelError::SettingsModifierUnknown { detail } => (
            codes::SETTINGS_MODIFIER_UNKNOWN,
            format!("unknown settings modifier: {detail}"),
            "use one of the documented modifiers: identifier, c99extidentifier, \
             rfc1034identifier, lower, upper, base, dir, file, suffix, standardizepath, \
             quote or default=value; unknown modifiers fail closed"
                .to_owned(),
        ),
        ModelError::SettingsCycle { path } => (
            codes::SETTINGS_CYCLE,
            format!("settings expansion cycle: {path}"),
            "break the self-referencing setting; the message names the cycle path and \
             $(inherited) pulls the lower-layer value explicitly"
                .to_owned(),
        ),
        ModelError::SettingsConditionInvalid { detail } => (
            codes::SETTINGS_CONDITION_INVALID,
            format!("conditional setting is invalid: {detail}"),
            "write conditions as key[sdk=pattern][arch=pattern] with fnmatch-style patterns; \
             only the sdk and arch parameters are supported until the platform model widens \
             with HM-66"
                .to_owned(),
        ),
        ModelError::ConfigInvalidValue { detail } => (
            codes::CONFIG_INVALID_VALUE,
            format!("config value is invalid: {detail}"),
            "fix the value type or content per the schema (booleans are true/false, jobs is a \
             non-negative integer); reserved tables stay empty until their milestone lands"
                .to_owned(),
        ),
        ModelError::ConfigSchemaVersion { detail } => (
            codes::CONFIG_SCHEMA_VERSION,
            format!("config schema version is unsupported: {detail}"),
            "pin schema_version = 1 or upgrade hobereau; the migration framework reports the \
             current version and its steps"
                .to_owned(),
        ),
        // Only the settings/config variants reach this helper.
        _ => unreachable!(),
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
            (
                ModelError::ScriptUntrusted {
                    detail: "the shell script phase \"Gen\" is not trusted".to_owned(),
                },
                "HBR-0419",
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

    /// The settings-expansion and configuration variants (the arms the
    /// `settings_diagnostic` helper owns).
    #[test]
    fn settings_variants_map_to_their_registered_codes() {
        let cases = [
            (
                ModelError::SettingsExpansion {
                    detail: "$(A:B) unterminated".to_owned(),
                },
                "HBR-0402",
            ),
            (
                ModelError::SettingsModifierUnknown {
                    detail: "$(A:not-a-modifier)".to_owned(),
                },
                "HBR-0413",
            ),
            (
                ModelError::SettingsCycle {
                    path: "A -> B -> A".to_owned(),
                },
                "HBR-0414",
            ),
            (
                ModelError::SettingsConditionInvalid {
                    detail: "FLAGS[bogus=x]".to_owned(),
                },
                "HBR-0415",
            ),
            (
                ModelError::ConfigInvalidValue {
                    detail: "build.jobs = \"many\"".to_owned(),
                },
                "HBR-0417",
            ),
            (
                ModelError::ConfigSchemaVersion {
                    detail: "99 > 1".to_owned(),
                },
                "HBR-0418",
            ),
            (
                ModelError::ProductTypeUnsupported {
                    detail: "productType \"com.apple.product-type.kernel-extension\" \
                             is a kext"
                        .to_owned(),
                },
                "HBR-3204",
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
