//! Typed dependencies of the canonical IR (HM-18 scope: "Dependency kinds
//! (target, product, framework, sdk-lib, xcframework, package)"). Legacy
//! v1 targets carried bare name strings; the v2 `Target` carries
//! [`Dependency`] records so the graph, the bundle stage and the resolver
//! can treat a local target edge, an SDK library and a package product
//! differently without re-parsing names.

use std::fmt;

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
}

impl Dependency {
    /// A local target dependency (the most common edge).
    #[must_use]
    pub fn target(name: impl Into<String>) -> Self {
        Dependency {
            name: name.into(),
            kind: DependencyKind::Target,
        }
    }

    /// A dependency of an explicit kind.
    #[must_use]
    pub fn from_kind(kind: DependencyKind, name: impl Into<String>) -> Self {
        Dependency {
            name: name.into(),
            kind,
        }
    }
}

impl fmt::Display for Dependency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.kind)
    }
}
