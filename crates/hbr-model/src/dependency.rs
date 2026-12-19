//! Typed dependencies of the canonical IR (HM-18 scope: "Dependency kinds
//! (target, product, framework, sdk-lib, xcframework, package)"). Legacy
//! v1 targets carried bare name strings; the v2 `Target` carries
//! [`Dependency`] records so the graph, the bundle stage and the resolver
//! can treat a local target edge, an SDK library and a package product
//! differently without re-parsing names. HM-66 adds the per-edge platform
//! filter (A3: include and exclude per target platform).

use std::fmt;

use crate::platform::Platform;

/// The kind of one dependency edge (HM-18 scope). The set matches the
/// plan's six kinds; new kinds arrive with the milestones that consume
/// them (package resolution: HM-22; `XCFramework`s: HM-50/HM-69).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DependencyKind {
    /// Another target of the same project (a local graph edge).
    Target,
    /// A product of another package or project.
    Product,
    /// A system or vendored framework.
    Framework,
    /// A library shipped by the SDK (`libz`, `libsqlite3`, …).
    SdkLib,
    /// An `XCFramework` on disk or in a binary target.
    Xcframework,
    /// A `SwiftPM` package product (resolved by HM-22).
    Package,
}

impl DependencyKind {
    /// The canonical lowercase name (`"target"`, `"sdk-lib"`, …).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            DependencyKind::Target => "target",
            DependencyKind::Product => "product",
            DependencyKind::Framework => "framework",
            DependencyKind::SdkLib => "sdk-lib",
            DependencyKind::Xcframework => "xcframework",
            DependencyKind::Package => "package",
        }
    }

    /// Parses a canonical dependency-kind name (HM-66 A3: the fixture
    /// and importer lowering door). Unknown names fail closed — the
    /// detail names the offending kind, never a silent skip.
    ///
    /// # Errors
    ///
    /// [`crate::error::ModelError::UnknownPlatform`] with the kind name
    /// as detail (the model's fail-closed convention; the kind set is
    /// closed).
    pub fn from_name(name: &str) -> Result<Self, crate::error::ModelError> {
        match name {
            "target" => Ok(DependencyKind::Target),
            "product" => Ok(DependencyKind::Product),
            "framework" => Ok(DependencyKind::Framework),
            "sdk-lib" => Ok(DependencyKind::SdkLib),
            "xcframework" => Ok(DependencyKind::Xcframework),
            "package" => Ok(DependencyKind::Package),
            other => Err(crate::error::ModelError::UnknownPlatform {
                detail: format!("{other:?} is not a dependency-kind name"),
            }),
        }
    }
}

impl fmt::Display for DependencyKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One dependency edge of a [`crate::Target`]: what it names and of which
/// kind. Only [`DependencyKind::Target`] edges resolve against the
/// project's own targets during validation; every other kind names an
/// external artifact the consuming milestone resolves.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dependency {
    /// The dependency name (target name, framework name, package
    /// identity, …).
    pub name: String,
    /// The dependency kind.
    pub kind: DependencyKind,
    /// The edge's platform filter (HM-66 A3): `None` means the edge
    /// applies to every platform; `Some(list)` means it applies only to
    /// the listed platforms (`platformFilters` in the pbxproj surface).
    pub platforms: Option<Vec<Platform>>,
}

impl Dependency {
    /// A local target dependency (the most common edge).
    #[must_use]
    pub fn target(name: impl Into<String>) -> Self {
        Dependency {
            name: name.into(),
            kind: DependencyKind::Target,
            platforms: None,
        }
    }

    /// A dependency of an explicit kind.
    #[must_use]
    pub fn from_kind(kind: DependencyKind, name: impl Into<String>) -> Self {
        Dependency {
            name: name.into(),
            kind,
            platforms: None,
        }
    }

    /// A dependency of an explicit kind, filtered to `platforms` (HM-66
    /// A3): the edge applies only to targets building for one of the
    /// listed platforms.
    #[must_use]
    pub fn filtered(
        kind: DependencyKind,
        name: impl Into<String>,
        platforms: Vec<Platform>,
    ) -> Self {
        Dependency {
            name: name.into(),
            kind,
            platforms: Some(platforms),
        }
    }

    /// Lowers a `platformFilters` name list into the typed filter (the
    /// importer door; HM-66 A3): an absent or empty list lowers to no
    /// filter, every name must resolve through
    /// [`Platform::from_name`] — unknown names fail closed with
    /// `HBR-0404`, never a silent skip.
    ///
    /// # Errors
    ///
    /// [`crate::error::ModelError::UnknownPlatform`] for a name outside
    /// the platform set.
    pub fn platform_filter(
        names: &[&str],
    ) -> Result<Option<Vec<Platform>>, crate::error::ModelError> {
        if names.is_empty() {
            return Ok(None);
        }
        names
            .iter()
            .map(|name| Platform::from_name(name))
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    /// True when the edge applies to a target building for `platform`
    /// (HM-66 A3): an unfiltered edge applies everywhere; a filtered edge
    /// includes the platforms it names and excludes every other.
    #[must_use]
    pub fn applies_to(&self, platform: Platform) -> bool {
        match &self.platforms {
            None => true,
            Some(platforms) => platforms.contains(&platform),
        }
    }
}

impl fmt::Display for Dependency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.kind)
    }
}
