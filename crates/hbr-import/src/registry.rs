//! The unsupported-feature registry (HM-54 A2's "planned milestone and
//! workaround" data and the milestone's shared-with-docs registry):
//! one static table, JSON-dumpable for HM-117's generated docs, with a
//! freshness ratchet tying every entry's planned milestone to its
//! milestone file (`tests/registry_freshness.rs`).

use serde_json::{Value, json};

/// How a feature's finding affects a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The feature is unsupported today; the build fails or the feature
    /// is refused until the planned milestone lands (P2: never silently
    /// skipped).
    Blocked,
    /// The feature is supported but fails closed until it is explicitly
    /// enabled in the manifest (the A.13/D11 trust model).
    Gated,
}

impl Severity {
    /// The canonical lowercase name (`"blocked"`, `"gated"`), stable in
    /// the report JSON (A3 determinism).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blocked => "blocked",
            Self::Gated => "gated",
        }
    }
}

/// One entry of the unsupported-feature registry: the feature, its
/// diagnostic code, its severity, the planned milestone that fixes it and
/// the workaround until then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureEntry {
    /// The stable feature id (`"plugin-target"`), kebab-case.
    pub feature: &'static str,
    /// The registry code the finding carries (`2901`).
    pub code: u16,
    /// The rendered code label (`"HBR-2901"`).
    pub code_label: &'static str,
    /// The registry entry name (`"swift_plugin_target"`).
    pub name: &'static str,
    /// The severity.
    pub severity: Severity,
    /// The planned milestone id (`"HM-53"`) that fixes the feature.
    pub milestone: &'static str,
    /// The workaround until the milestone lands (a lowercase verb, no
    /// absolute paths, §8).
    pub workaround: &'static str,
}

/// The registry, in ascending code order. Gated features reuse the
/// owning crates' codes (HBR-2801 for script phases, HBR-3101 for macro
/// targets) — codes are never minted twice (§8 append-only registry).
pub const REGISTRY: &[FeatureEntry] = &[
    FeatureEntry {
        feature: "script-phase",
        code: 2801,
        code_label: "HBR-2801",
        name: "script_denied",
        severity: Severity::Gated,
        milestone: "HM-52",
        workaround: "set scripts.mode = \"declared\" (sandboxed, cached) or \"trusted\" \
             (digest allowlist) in hobereau.toml",
    },
    FeatureEntry {
        feature: "plugin-target",
        code: 2901,
        code_label: "HBR-2901",
        name: "swift_plugin_target",
        severity: Severity::Blocked,
        milestone: "HM-53",
        workaround: "run the plugin's tool manually before the build, or drop the plugin \
             target until HM-53 lands",
    },
    FeatureEntry {
        feature: "non-macos-platform",
        code: 2902,
        code_label: "HBR-2902",
        name: "non_macos_platform",
        severity: Severity::Blocked,
        milestone: "HM-66",
        workaround: "target macos only until HM-66 expands the platform model to the iOS \
             family",
    },
    FeatureEntry {
        feature: "asset-catalog",
        code: 2903,
        code_label: "HBR-2903",
        name: "asset_catalog",
        severity: Severity::Blocked,
        milestone: "HM-73",
        workaround: "precompile the asset catalog with actool outside hobereau and \
             reference the compiled output until HM-73 lands",
    },
    FeatureEntry {
        feature: "code-signing-identity",
        code: 2904,
        code_label: "HBR-2904",
        name: "signing_settings",
        severity: Severity::Blocked,
        milestone: "HM-85",
        workaround: "build unsigned or seal ad-hoc until HM-85 lands, then move the \
             signing settings into the [signing] manifest table",
    },
    FeatureEntry {
        feature: "storyboard-xib",
        code: 2907,
        code_label: "HBR-2907",
        name: "storyboard_xib",
        severity: Severity::Blocked,
        milestone: "HM-75",
        workaround: "precompile the storyboard or xib with ibtool outside hobereau and \
             reference the compiled output until HM-75 lands",
    },
    FeatureEntry {
        feature: "macro-target",
        code: 3101,
        code_label: "HBR-3101",
        name: "macro_package_untrusted",
        severity: Severity::Gated,
        milestone: "HM-44",
        workaround: "add the package name to the [macros] trusted list in hobereau.toml",
    },
];

/// Looks up the registry entry carrying `code`.
#[must_use]
pub fn entry_for_code(code: u16) -> Option<&'static FeatureEntry> {
    REGISTRY.iter().find(|entry| entry.code == code)
}

/// The registry as the JSON data HM-117's docs site is generated from
/// (the "data shared with docs" deliverable): an ascending-code array of
/// objects with fixed key order (A3 determinism).
#[must_use]
pub fn registry_json() -> Value {
    Value::Array(
        REGISTRY
            .iter()
            .map(|entry| {
                json!({
                    "feature": entry.feature,
                    "code": entry.code_label,
                    "name": entry.name,
                    "severity": entry.severity.as_str(),
                    "milestone": entry.milestone,
                    "workaround": entry.workaround,
                })
            })
            .collect(),
    )
}
