//! The canonical [`Target`] record and its ordered build phases (HM-18;
//! the archived v1 §5.6 sketch's single-platform, string-dep record is
//! superseded: the v2 target carries `platforms`, `headers`, typed
//! [`Dependency`] edges, ordered [`BuildPhase`]s, typed build rules and
//! [`ImportProvenance`]; HM-37 adds the phase payloads and the rules).

use std::collections::BTreeMap;

use crate::dependency::Dependency;
use crate::phase::{PhasePayload, ScriptRule};
use crate::platform::Platform;
use crate::product::Product;
use crate::provenance::ImportProvenance;

/// The kind of one ordered build phase (HM-18 scope: "ordered phases").
/// The set covers the phase-1 lowering surface plus HM-37's script
/// phases; resource compilers and richer copy destinations arrive with
/// HM-72+ and extend it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PhaseKind {
    /// Compile sources (the primary phase).
    Sources,
    /// Copy headers (public/private/project header maps).
    Headers,
    /// Copy resources into the bundle.
    Resources,
    /// Embed frameworks and libraries.
    Frameworks,
    /// A generic copy-files phase.
    CopyFiles,
    /// A shell script phase (typed by HM-37; execution gated to HM-52).
    Script,
}

impl PhaseKind {
    /// The canonical lowercase name (`"sources"`, `"copy-files"`, …).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            PhaseKind::Sources => "sources",
            PhaseKind::Headers => "headers",
            PhaseKind::Resources => "resources",
            PhaseKind::Frameworks => "frameworks",
            PhaseKind::CopyFiles => "copy-files",
            PhaseKind::Script => "script",
        }
    }
}

impl std::fmt::Display for PhaseKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One ordered build phase: a kind, the ordered inputs the importer
/// produced and the typed [`PhasePayload`] detail (HM-37). Phase order is
/// semantic (Xcode executes phases in document order), so the Vec is
/// never re-sorted by dumps or validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildPhase {
    /// The phase kind.
    pub kind: PhaseKind,
    /// The ordered inputs (repo-relative paths or phase-specific names).
    pub inputs: Vec<String>,
    /// The typed detail beyond kind and inputs: per-file settings, a
    /// copy destination or a script record ([`PhasePayload::Plain`] for
    /// phases that carry only inputs).
    pub payload: PhasePayload,
}

impl BuildPhase {
    /// A plain phase of `kind` over ordered `inputs` (no payload detail).
    #[must_use]
    pub fn new(kind: PhaseKind, inputs: Vec<String>) -> Self {
        BuildPhase {
            kind,
            inputs,
            payload: PhasePayload::Plain,
        }
    }

    /// A phase of `kind` over ordered `inputs` with per-file settings
    /// keyed by the resolved input path (sources, headers, frameworks).
    #[must_use]
    pub fn with_files(
        kind: PhaseKind,
        inputs: Vec<String>,
        files: BTreeMap<String, crate::phase::FileSettings>,
    ) -> Self {
        BuildPhase {
            kind,
            inputs,
            payload: PhasePayload::Files(files),
        }
    }

    /// A copy-files phase over ordered `inputs` with its bundle-relative
    /// destination (HM-37 A4).
    #[must_use]
    pub fn copy_files(inputs: Vec<String>, destination: crate::phase::CopyDestination) -> Self {
        BuildPhase {
            kind: PhaseKind::CopyFiles,
            inputs,
            payload: PhasePayload::Copy(destination),
        }
    }

    /// A shell script phase carrying its typed record (HM-37 A2).
    #[must_use]
    pub fn script(script: crate::phase::ScriptPhase) -> Self {
        BuildPhase {
            kind: PhaseKind::Script,
            inputs: Vec::new(),
            payload: PhasePayload::Script(script),
        }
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
    /// The target's build rules (`PBXBuildRule` objects), lowered into
    /// typed untrusted records by HM-37 (execution gated to HM-52).
    pub build_rules: Vec<ScriptRule>,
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
            build_rules: Vec::new(),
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

    /// Appends one build rule (HM-37; untrusted until HM-52).
    #[must_use]
    pub fn with_build_rule(mut self, rule: ScriptRule) -> Self {
        self.build_rules.push(rule);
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

    /// The supported-platform set of the target (HM-71 A2): the declared
    /// platforms in order, duplicates collapsed, plus the Catalyst
    /// expansion — `SUPPORTS_MACCATALYST=YES` on a target carrying an
    /// iOS product appends [`Platform::Catalyst`], one product per
    /// supported platform. The multi-platform planners (compile, bundle)
    /// consult exactly this set, never a fresh branch on the settings.
    #[must_use]
    pub fn multi_platform_set(&self) -> Vec<Platform> {
        let mut set = Vec::new();
        for platform in &self.platforms {
            if !set.contains(platform) {
                set.push(*platform);
            }
        }
        let supports_maccatalyst = self
            .settings
            .get("SUPPORTS_MACCATALYST")
            .map(String::as_str)
            == Some("YES");
        if supports_maccatalyst
            && set.contains(&Platform::Ios)
            && !set.contains(&Platform::Catalyst)
        {
            set.push(Platform::Catalyst);
        }
        set
    }

    /// The Designed-for-iPad detection (HM-71 scope): an iOS target
    /// whose supported set carries NO Catalyst expansion ships the iOS
    /// product macOS can run — the iOS product doubles as the macOS
    /// product. `false` for a Catalyst-expanded target (a dedicated
    /// macOS product ships instead) and for non-iOS targets.
    #[must_use]
    pub fn designed_for_ipad(&self) -> bool {
        self.platforms.contains(&Platform::Ios)
            && !self.multi_platform_set().contains(&Platform::Catalyst)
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
