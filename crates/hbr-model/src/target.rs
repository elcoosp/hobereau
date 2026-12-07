//! The canonical [`Target`] record and its ordered build phases (HM-18;
//! the archived v1 §5.6 sketch's single-platform, string-dep record is
//! superseded: the v2 target carries `platforms`, `headers`, typed
//! [`Dependency`] edges, ordered [`BuildPhase`]s and
//! [`ImportProvenance`]).

use std::collections::BTreeMap;

use crate::dependency::Dependency;
use crate::product::{Platform, Product};
use crate::provenance::ImportProvenance;

/// The kind of one ordered build phase (HM-18 scope: "ordered phases").
/// The set covers the phase-1 lowering surface; resource compilers and
/// copy destinations arrive with HM-72+ and extend it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PhaseKind {
    /// Compile sources (the primary phase).
    Sources,
    /// Copy headers (public/private header maps).
    Headers,
    /// Copy resources into the bundle.
    Resources,
    /// Embed frameworks and libraries.
    Frameworks,
    /// A generic copy-files phase.
    CopyFiles,
}

impl PhaseKind {
    /// The canonical lowercase name (`"sources"`, `"resources"`, …).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            PhaseKind::Sources => "sources",
            PhaseKind::Headers => "headers",
            PhaseKind::Resources => "resources",
            PhaseKind::Frameworks => "frameworks",
            PhaseKind::CopyFiles => "copy-files",
        }
    }
}

impl std::fmt::Display for PhaseKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One ordered build phase: a kind and the ordered inputs the importer
/// produced. Phase order is semantic (the graph lowers phases in order),
/// so the Vec is never re-sorted by dumps or validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildPhase {
    /// The phase kind.
    pub kind: PhaseKind,
    /// The ordered inputs (repo-relative paths or phase-specific names).
    pub inputs: Vec<String>,
}

impl BuildPhase {
    /// A phase of `kind` over ordered `inputs`.
    #[must_use]
    pub fn new(kind: PhaseKind, inputs: Vec<String>) -> Self {
        BuildPhase { kind, inputs }
    }
}

/// One buildable target of the canonical IR (HM-18). Importers
/// (`pbxproj`, swiftpm, `hobereau.toml`) lower INTO this record; the
/// graph, compile, link and bundle crates consume ONLY it, so no importer
/// types leak past `hbr-model` (HM-18 A1).
///
/// `sources`, `resources` and `headers` hold repo-relative, `/`-separated
/// paths in importer order (order is semantic, never re-sorted);
/// `deps` carries typed edges ([`Dependency`]) whose local resolution
/// validation checks; `settings` is the target's own layer of the
/// settings stack ([`crate::SettingsStack`] composes the layers);
/// `phases` carries the importer's ordered build phases; `provenance`
/// records where the target was lowered from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The human-readable target name (`HelloApp`), unique within its
    /// project (validation enforces it).
    pub name: String,
    /// What the target builds — one of the nine products.
    pub product: Product,
    /// The platforms the target builds for (phase 1: macOS only; HM-66
    /// widens the set).
    pub platforms: Vec<Platform>,
    /// The minimum deployment OS version (`"13.0"`).
    pub min_os: String,
    /// Repo-relative source file paths, in the order the importer produced
    /// them (document order for `pbxproj`, declaration order for swiftpm).
    pub sources: Vec<String>,
    /// Repo-relative resource paths lowered from resource build phases or
    /// `SwiftPM` `resources:` declarations.
    pub resources: Vec<String>,
    /// Repo-relative header paths (bridging headers, public headers).
    pub headers: Vec<String>,
    /// Typed dependency edges ([`crate::DependencyKind::Target`] edges must
    /// resolve within the project — validation enforces it).
    pub deps: Vec<Dependency>,
    /// The target's own build settings, keyed by setting name.
    pub settings: BTreeMap<String, String>,
    /// The ordered build phases, in importer order.
    pub phases: Vec<BuildPhase>,
    /// Where the target was lowered from ([`ImportProvenance`]).
    pub provenance: Option<ImportProvenance>,
}

impl Target {
    /// A target with the required identity, product and sources; the
    /// remaining fields default to the phase-1 macOS, no-edge shape.
    #[must_use]
    pub fn new(name: impl Into<String>, product: Product, sources: Vec<String>) -> Self {
        Target {
            name: name.into(),
            product,
            platforms: vec![Platform::MacOs],
            min_os: "13.0".to_owned(),
            sources,
            resources: Vec::new(),
            headers: Vec::new(),
            deps: Vec::new(),
            settings: BTreeMap::new(),
            phases: Vec::new(),
            provenance: None,
        }
    }

    /// Sets the target's platforms.
    #[must_use]
    pub fn with_platforms(mut self, platforms: Vec<Platform>) -> Self {
        self.platforms = platforms;
        self
    }

    /// Sets the minimum deployment OS version.
    #[must_use]
    pub fn with_min_os(mut self, min_os: impl Into<String>) -> Self {
        self.min_os = min_os.into();
        self
    }

    /// Sets the target's headers.
    #[must_use]
    pub fn with_headers(mut self, headers: Vec<String>) -> Self {
        self.headers = headers;
        self
    }

    /// Appends one dependency edge.
    #[must_use]
    pub fn with_dep(mut self, dep: Dependency) -> Self {
        self.deps.push(dep);
        self
    }

    /// Appends one ordered build phase.
    #[must_use]
    pub fn with_phase(mut self, phase: BuildPhase) -> Self {
        self.phases.push(phase);
        self
    }

    /// Sets the target's build settings.
    #[must_use]
    pub fn with_settings(mut self, settings: BTreeMap<String, String>) -> Self {
        self.settings = settings;
        self
    }

    /// Sets the target's provenance.
    #[must_use]
    pub fn with_provenance(mut self, provenance: ImportProvenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// The first platform of the target, for the phase-1 consumers that
    /// still take one platform ([`Platform::MacOs`] is the only one until
    /// HM-66). Validation requires a non-empty `platforms`, so `None`
    /// means an unvalidated target.
    #[must_use]
    pub fn primary_platform(&self) -> Option<Platform> {
        self.platforms.first().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_defaults_are_explicit_records() {
        let target = Target::new("Solo", Product::StaticLib, Vec::new());
        assert_eq!(target.settings.len(), 0);
        assert_eq!(target.product.to_string(), "StaticLib");
        assert_eq!(target.platforms, vec![Platform::MacOs]);
        assert_eq!(target.min_os, "13.0");
    }
}
