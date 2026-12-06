//! The canonical [`Target`] record (docs/ARCHITECTURE.md §5.6).

use std::collections::BTreeMap;

use crate::product::{Platform, Product};

/// One buildable target of the canonical IR (§5.6). Importers (`pbxproj`,
/// swiftpm, `hobereau.toml`) lower INTO this record; the graph, compile,
/// link and bundle crates consume ONLY it, so no importer types leak past
/// `hbr-model`.
///
/// `sources` and `resources` hold repo-relative, `/`-separated paths
/// (`hbr-fs` re-validates them into `PathToken`s when actions are keyed);
/// `deps` names dependency targets; `settings` is the target's own layer of
/// the settings stack (§5.6 [`crate::SettingsStack`] composes the layers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The human-readable target name (`HelloApp`).
    pub name: String,
    /// What the target builds — one of the seven §5.6 products.
    pub product: Product,
    /// The platform the target builds for (phase 1: macOS only).
    pub platform: Platform,
    /// The minimum deployment OS version (`"13.0"`).
    pub min_os: String,
    /// Repo-relative source file paths, in the order the importer produced
    /// them (document order for `pbxproj`, declaration order for swiftpm).
    pub sources: Vec<String>,
    /// Repo-relative resource paths lowered from resource build phases or
    /// `SwiftPM` `resources:` declarations. HM-08 A3 requires resource
    /// bundles in the lowered graph; the field is additive to the §5.6
    /// sketch, populated only by importers.
    pub resources: Vec<String>,
    /// Names of dependency targets (local graph edges only).
    pub deps: Vec<String>,
    /// The target's own build settings, keyed by setting name.
    pub settings: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_defaults_are_explicit_records() {
        let target = Target {
            name: "Solo".to_owned(),
            product: Product::StaticLib,
            platform: Platform::MacOs,
            min_os: "13.0".to_owned(),
            sources: Vec::new(),
            resources: Vec::new(),
            deps: Vec::new(),
            settings: BTreeMap::new(),
        };
        assert_eq!(target.settings.len(), 0);
        assert_eq!(target.product.to_string(), "StaticLib");
    }
}
