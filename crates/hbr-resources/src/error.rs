//! The `hbr-resources` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1301`…`HBR-1316`, docs/ARCHITECTURE.md §A.10, HM-72).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry
/// (the `HBR-13xx` block HM-72's front matter allocates).
mod codes {
    /// `HBR-1301`: a [`ResourceRule`](crate::ResourceRule) is structurally
    /// invalid (empty match suffix, no outputs, unnamed tool engine).
    pub const RULE_INVALID: u16 = 1301;
    /// `HBR-1302`: a rule input is missing or unreadable.
    pub const INPUT_MISSING: u16 = 1302;
    /// `HBR-1303`: an XML plist input fails the subset reader (byte
    /// position carried in the detail).
    pub const PLIST_INVALID: u16 = 1303;
    /// `HBR-1304`: the binary plist writer refused the value tree (a key
    /// that is not a string, or a value outside the supported subset).
    pub const PLIST_COMPILE_FAILED: u16 = 1304;
    /// `HBR-1305`: an old-style `.strings` source has a syntax error
    /// (line carried in the detail).
    pub const STRINGS_INVALID: u16 = 1305;
    /// `HBR-1306`: a `.stringsdict` input does not carry the plural-entry
    /// structure the format requires.
    pub const STRINGSDICT_INVALID: u16 = 1306;
    /// `HBR-1307`: an `.xcstrings` input is not a JSON object with the
    /// expected top-level shape (`sourceLanguage`, `strings`, version).
    pub const CATALOG_INVALID: u16 = 1307;
    /// `HBR-1308`: one localization of one catalog key is malformed
    /// (unknown stringUnit state, unknown plural category, empty value,
    /// `stringUnit` and `variations` mixed).
    pub const CATALOG_LOCALIZATION_INVALID: u16 = 1308;
    /// `HBR-1309` (A3): the development region's strings table is missing
    /// keys that another locale carries — the diagnostic lists every
    /// missing key.
    pub const DEVELOPMENT_REGION_STRINGS_MISSING: u16 = 1309;
    /// `HBR-1310`: an `.xcprivacy` input is structurally invalid.
    pub const PRIVACY_INVALID: u16 = 1310;
    /// `HBR-1311`: a required-reason code is not in the accessed-API
    /// category's accepted reason set.
    pub const PRIVACY_REASON_UNKNOWN: u16 = 1311;
    /// `HBR-1312`: writing a compiled output failed.
    pub const OUTPUT_WRITE_FAILED: u16 = 1312;
    /// `HBR-1313`: the cached resource consult (action manifest or its
    /// blobs) is unusable and the consult cannot proceed.
    pub const CACHE_UNUSABLE: u16 = 1313;
    /// `HBR-1314`: an input digest hex does not parse into a typed
    /// [`Digest`](hbr_cas::Digest) when the action key is built.
    pub const KEY_INVALID: u16 = 1314;
    /// `HBR-1315`: a `Tool`-engine rule was asked to compile — delegation
    /// is fail-closed before the HM-73+ wrappers land (HM-72 FENCE).
    pub const ENGINE_UNSUPPORTED: u16 = 1315;
    /// `HBR-1316`: a device variation key is not a known Apple device
    /// modifier (`iphone`/`ipad`/`mac`/`tv`/`watch`).
    pub const DEVICE_VARIATION_UNKNOWN: u16 = 1316;
}

/// The resource-stage error: every variant maps to a registered
/// `HBR-13xx` diagnostic.
#[derive(Debug, thiserror::Error)]
pub enum ResourceError {
    /// A [`ResourceRule`](crate::ResourceRule) is structurally invalid.
    #[error("resource rule is invalid: {rule}: {detail}")]
    RuleInvalid {
        /// The rule's match suffix (or `<unnamed>` when even that is
        /// missing).
        rule: String,
        /// What is wrong with the rule.
        detail: String,
    },
    /// A rule input is missing or unreadable.
    #[error("resource input is missing or unreadable: {path}: {detail}")]
    InputMissing {
        /// The repo-relative input token.
        path: String,
        /// The read failure.
        detail: String,
    },
    /// An XML plist input fails the subset reader.
    #[error("xml plist is invalid: {path}: {detail}")]
    PlistInvalid {
        /// The input path.
        path: String,
        /// The reader refusal, with the byte position.
        detail: String,
    },
    /// The binary plist writer refused the value tree.
    #[error("binary plist compile refused: {detail}")]
    PlistCompileFailed {
        /// The writer refusal.
        detail: String,
    },
    /// An old-style `.strings` source has a syntax error.
    #[error(".strings syntax error: {path}:{line}: {detail}")]
    StringsInvalid {
        /// The input path.
        path: String,
        /// The 1-based line the error is at.
        line: usize,
        /// The syntax problem.
        detail: String,
    },
    /// A `.stringsdict` input does not carry the plural-entry structure.
    #[error(".stringsdict is invalid: {path}: {detail}")]
    StringsdictInvalid {
        /// The input path.
        path: String,
        /// The structural refusal.
        detail: String,
    },
    /// An `.xcstrings` input is not a string catalog of the expected
    /// shape.
    #[error(".xcstrings is invalid: {path}: {detail}")]
    CatalogInvalid {
        /// The input path.
        path: String,
        /// The structural refusal.
        detail: String,
    },
    /// One localization of one catalog key is malformed.
    #[error(".xcstrings localization is invalid: {path}: {locale}/{key}: {detail}")]
    CatalogLocalizationInvalid {
        /// The input path.
        path: String,
        /// The locale code.
        locale: String,
        /// The catalog key.
        key: String,
        /// What is wrong with the localization.
        detail: String,
    },
    /// The development region's strings table is missing keys another
    /// locale carries (A3: one diagnostic listing every missing key).
    #[error(
        "development region {development_region} is missing strings keys: {}",
        missing_keys.join(", ")
    )]
    DevelopmentRegionStringsMissing {
        /// The development language code.
        development_region: String,
        /// Every missing key, sorted.
        missing_keys: Vec<String>,
    },
    /// An `.xcprivacy` input is structurally invalid.
    #[error(".xcprivacy is invalid: {path}: {detail}")]
    PrivacyInvalid {
        /// The input path.
        path: String,
        /// The structural refusal.
        detail: String,
    },
    /// A required-reason code is not in the category's accepted set.
    #[error(".xcprivacy declares unknown required-reason code {reason} for {category}")]
    PrivacyReasonUnknown {
        /// The accessed-API category constant.
        category: String,
        /// The unknown reason code.
        reason: String,
    },
    /// Writing a compiled output failed.
    #[error("resource output write failed: {path}: {detail}")]
    OutputWriteFailed {
        /// The output path.
        path: String,
        /// The write failure.
        detail: String,
    },
    /// The cached resource compile is unusable.
    #[error("cached resource consult is unusable: {detail}")]
    CacheUnusable {
        /// The store/cache failure.
        detail: String,
    },
    /// An input digest hex does not parse when the action key is built.
    #[error("resource action key is invalid: {detail}")]
    KeyInvalid {
        /// The digest parse failure.
        detail: String,
    },
    /// A `Tool`-engine rule was asked to compile (fail-closed, FENCE).
    #[error("resource engine is not available natively: {engine}: {detail}")]
    EngineUnsupported {
        /// The tool the rule names.
        engine: String,
        /// Why the refusal exists.
        detail: String,
    },
    /// A device variation key is not a known Apple device modifier.
    #[error(".xcstrings device variation is unknown: {path}: {device}")]
    DeviceVariationUnknown {
        /// The input path.
        path: String,
        /// The unknown device key.
        device: String,
    },
}

/// The resource-stage result alias.
pub type ResourceResult<T> = Result<T, ResourceError>;

/// One mapped diagnostic: the code, the message, the remediation text and
/// the detail context.
type Mapping = (u16, String, &'static str, String);

impl ResourceError {
    /// Maps every variant onto its registered diagnostic (`HBR-13xx`,
    /// docs/ARCHITECTURE.md §A.10).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = Self::compiler_diagnostic(self)
            .or_else(|| Self::catalog_diagnostic(self))
            .or_else(|| Self::consult_diagnostic(self))
            .unwrap_or_else(|| unreachable!("every variant maps to a registered code"));
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-resources")
            .with_context("detail", detail)
    }

    /// The rule-consult and plist/strings compiler arms
    /// (`HBR-1301`…`HBR-1306`).
    fn compiler_diagnostic(error: &Self) -> Option<Mapping> {
        let (code, message, remediation, detail) = match error {
            Self::RuleInvalid { rule, detail } => (
                codes::RULE_INVALID,
                format!("resource rule is invalid: {rule}: {detail}"),
                "declare every rule with a non-empty match suffix (the longest declared \
                 suffix wins), at least one output and, for a delegated engine, the tool \
                 name the delegation would run",
                format!("{rule}: {detail}"),
            ),
            Self::InputMissing { path, detail } => (
                codes::INPUT_MISSING,
                format!("resource input is missing or unreadable: {path}: {detail}"),
                "check that every input named by the rule consult exists under the \
                 workspace root and is readable; the compile never invents inputs",
                format!("{path}: {detail}"),
            ),
            Self::PlistInvalid { path, detail } => (
                codes::PLIST_INVALID,
                format!("xml plist is invalid: {path}: {detail}"),
                "write the plist inside the supported XML subset (a top-level dict or \
                 array of string, integer, real, boolean, data and date values); the \
                 detail carries the byte position of the first offending input",
                format!("{path}: {detail}"),
            ),
            Self::PlistCompileFailed { detail } => (
                codes::PLIST_COMPILE_FAILED,
                format!("binary plist compile refused: {detail}"),
                "give every dictionary a string key and keep the value tree inside the \
                 supported subset (string, integer, real, boolean, data, date, array, \
                 dict); the writer is deterministic, so equal inputs compile to equal \
                 bytes",
                detail.clone(),
            ),
            Self::StringsInvalid { path, line, detail } => (
                codes::STRINGS_INVALID,
                format!(".strings syntax error: {path}:{line}: {detail}"),
                "write each entry as a quoted key, '=', a quoted value and a ';' \
                 separator, with // and /* */ comments allowed; escapes are \\n, \\t, \
                 \\r, \\\\, \\\" and octal or \\UXXXX code points",
                format!("{path}:{line}: {detail}"),
            ),
            Self::StringsdictInvalid { path, detail } => (
                codes::STRINGSDICT_INVALID,
                format!(".stringsdict is invalid: {path}: {detail}"),
                "give every plural entry an NSStringLocalizedFormatKey, an \
                 NSStringFormatSpecTypeKey of NSStringPluralRuleType, an \
                 NSStringFormatValueTypeKey and at least one plural category (zero, one, \
                 two, few, many, other)",
                format!("{path}: {detail}"),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }

    /// The string-catalog and privacy arms (`HBR-1307`…`HBR-1311`,
    /// `HBR-1316`).
    fn catalog_diagnostic(error: &Self) -> Option<Mapping> {
        let (code, message, remediation, detail) = match error {
            Self::CatalogInvalid { path, detail } => (
                codes::CATALOG_INVALID,
                format!(".xcstrings is invalid: {path}: {detail}"),
                "write a JSON object with a sourceLanguage, a strings dictionary keyed \
                 by the source string and a version of 1.0; unknown top-level keys fail \
                 closed",
                format!("{path}: {detail}"),
            ),
            Self::CatalogLocalizationInvalid {
                path,
                locale,
                key,
                detail,
            } => (
                codes::CATALOG_LOCALIZATION_INVALID,
                format!(".xcstrings localization is invalid: {path}: {locale}/{key}: {detail}"),
                "give each localization either a stringUnit or a variations object — \
                 never both — with a stringUnit state of new, translated or \
                 needs_review and a non-empty value, and plural categories limited to \
                 zero, one, two, few, many and other",
                format!("{path}: {locale}/{key}: {detail}"),
            ),
            Self::DevelopmentRegionStringsMissing {
                development_region,
                missing_keys,
            } => (
                codes::DEVELOPMENT_REGION_STRINGS_MISSING,
                format!(
                    "development region {development_region} is missing strings keys: {}",
                    missing_keys.join(", ")
                ),
                "add the listed keys to the development language's localizations (its \
                 .strings source, catalog source language or development-region .lproj \
                 table) so the runtime fallback resolves every key the other locales \
                 carry",
                format!("{development_region}: {}", missing_keys.join(", ")),
            ),
            Self::PrivacyInvalid { path, detail } => (
                codes::PRIVACY_INVALID,
                format!(".xcprivacy is invalid: {path}: {detail}"),
                "declare all four top-level keys (NSPrivacyTracking, \
                 NSPrivacyTrackingDomains, NSPrivacyCollectedDataTypes, \
                 NSPrivacyAccessedAPITypes) with an accessed-API entry carrying \
                 NSPrivacyAccessedAPIType and a non-empty NSPrivacyAccessedAPITypeReasons \
                 array",
                format!("{path}: {detail}"),
            ),
            Self::PrivacyReasonUnknown { category, reason } => (
                codes::PRIVACY_REASON_UNKNOWN,
                format!(
                    ".xcprivacy declares unknown required-reason code {reason} for \
                     {category}"
                ),
                "declare only reason codes from Apple's required-reason table for the \
                 named category (the accepted set lives in the hbr-resources privacy \
                 module); an unknown code is refused, never silently accepted",
                format!("{category}: {reason}"),
            ),
            Self::DeviceVariationUnknown { path, device } => (
                codes::DEVICE_VARIATION_UNKNOWN,
                format!(".xcstrings device variation is unknown: {path}: {device}"),
                "use one of the Apple device modifiers iphone, ipad, mac, tv or watch \
                 for the variations.device keys; unknown devices fail closed",
                format!("{path}: {device}"),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }

    /// The consult and action-factory arms (`HBR-1312`…`HBR-1315`).
    fn consult_diagnostic(error: &Self) -> Option<Mapping> {
        let (code, message, remediation, detail) = match error {
            Self::OutputWriteFailed { path, detail } => (
                codes::OUTPUT_WRITE_FAILED,
                format!("resource output write failed: {path}: {detail}"),
                "check that the output directory's parent chain exists and is writable; \
                 the compile creates the leaf directories it needs and never writes \
                 outside the declared output root",
                format!("{path}: {detail}"),
            ),
            Self::CacheUnusable { detail } => (
                codes::CACHE_UNUSABLE,
                format!("cached resource consult is unusable: {detail}"),
                "check that the action cache and content store directories are readable \
                 and writable; an unreadable stored manifest degrades the consult to an \
                 honest miss and is replaced by the re-compile's put",
                detail.clone(),
            ),
            Self::KeyInvalid { detail } => (
                codes::KEY_INVALID,
                format!("resource action key is invalid: {detail}"),
                "feed the key builder content digests from blake3 in the lowercase hex \
                 form the CAS stores them under",
                detail.clone(),
            ),
            Self::EngineUnsupported { engine, detail } => (
                codes::ENGINE_UNSUPPORTED,
                format!("resource engine is not available natively: {engine}: {detail}"),
                "either replace the rule's delegated engine with a native one or wait \
                 for the delegation milestone that wires the named tool; a tool-engine \
                 rule refuses to compile rather than silently faking a tool run",
                format!("{engine}: {detail}"),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }
}
