//! The `hbr-model` lowering (milestones/HM-21.md, docs/ARCHITECTURE.md
//! §A.6 Model contract): a parsed [`PackageManifest`] plus honored
//! [`PackageResolved`] pins lower into [`Target`]s.
//!
//! Mapping decisions (documented for reviewers):
//! - `.target` → [`Product::StaticLib`] (`SwiftPM` libraries are static by
//!   default), `.library(type: .dynamic)` → [`Product::DynamicLib`],
//!   `.executableTarget` → [`Product::Application`] (the phase-1 product
//!   the bundle stage wraps), `.testTarget` → [`Product::TestBundle`];
//! - the HM-21 target kinds map to the closest phase-1 product:
//!   `.macro` and `.plugin` → [`Product::Bundle`] (loadable
//!   `MH_BUNDLE` plugins), `.binaryTarget` → [`Product::XCFramework`]
//!   (prebuilt artifacts are consumed, not rebuilt), `.systemLibrary` →
//!   [`Product::StaticLib`];
//! - platform/`min_os` come from the `.macos` platform declaration
//!   (`v13` → `"13.0"`, `v13_1` → `"13.1"`), defaulting to the §A.11
//!   `"13.0"`; non-macOS platform declarations are tolerated in the
//!   manifest but not lowered (phase 1 is macOS-only);
//! - remote dependencies must be pinned (`HBR-0502` otherwise); local
//!   path dependencies need no pin;
//! - dependencies lower as names and are sorted for determinism;
//!   `.product(name:, package:)` edges are validated against the declared
//!   package dependencies, `.target/.byName` against the declared targets;
//! - resource declarations ride into [`Target::resources`] in declaration
//!   order; declared `sources:` directories ride into [`Target::sources`]
//!   and `publicHeadersPath:` into [`Target::headers`] — declared data is
//!   carried forward, while undeclared (implicit on-disk) source lists
//!   stay empty because materializing file lists is the compile stage's
//!   job (HM-24), which reads the target path from the manifest this
//!   crate hands forward. The HM-21 settings arrays stay on the
//!   declaration: settings lowering into the model stack is HM-23.
//! - `provenance` stays `None` and `phases` empty (the HM-18 fence: HM-35+
//!   own spans).

use std::collections::{BTreeMap, BTreeSet};

use hbr_model::{Dependency, DependencyKind, Platform, Product, Target};

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{PackageManifest, TargetDependency, TargetKind};
use crate::resolved::{PackageResolved, identity_for_url};

/// The phase-1 default deployment target (§7 `min_os`).
const DEFAULT_MIN_OS: &str = "13.0";

/// Lowers a parsed package manifest into the canonical model.
///
/// # Errors
///
/// [`SwiftpmError::UnpinnedRemote`] (`HBR-0502`) when a remote dependency
/// lacks a pin (A2: fail closed), [`SwiftpmError::TargetGraphInvalid`]
/// (`HBR-0506`) for duplicate target names, dangling dependency edges or
/// unknown platform version tokens.
pub fn lower_package(
    manifest: &PackageManifest,
    resolved: Option<&PackageResolved>,
) -> SwiftpmResult<Vec<Target>> {
    check_pins(manifest, resolved)?;

    let target_names: BTreeSet<&str> = manifest
        .targets
        .iter()
        .map(|target| target.name.as_str())
        .collect();
    if target_names.len() != manifest.targets.len() {
        return Err(SwiftpmError::TargetGraphInvalid {
            detail: "two targets share a name".to_owned(),
        });
    }
    let product_names: BTreeSet<&str> = manifest
        .products
        .iter()
        .map(|product| product.name.as_str())
        .collect();
    let dependency_identities: BTreeSet<String> = manifest
        .dependencies
        .iter()
        .map(|dependency| {
            dependency.name.clone().unwrap_or_else(|| {
                dependency
                    .url
                    .as_deref()
                    .map(identity_for_url)
                    .unwrap_or_default()
            })
        })
        .collect();

    let mut targets = Vec::with_capacity(manifest.targets.len());
    for decl in &manifest.targets {
        let mut deps = Vec::with_capacity(decl.dependencies.len());
        for dependency in &decl.dependencies {
            deps.push(validate_dependency(
                dependency,
                &target_names,
                &product_names,
                &dependency_identities,
            )?);
        }
        deps.sort();
        deps.dedup();

        targets.push(Target {
            name: decl.name.clone(),
            product: product_for_kind(&decl.kind),
            platforms: vec![Platform::MacOs],
            min_os: min_os_for(manifest)?,
            sources: decl.sources.clone(),
            resources: decl
                .resources
                .iter()
                .map(|resource| resource.path.clone())
                .collect(),
            headers: decl.public_headers_path.iter().cloned().collect(),
            deps,
            settings: BTreeMap::new(),
            phases: Vec::new(),
            provenance: None,
        });
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(targets)
}

/// A2: every remote dependency must be pinned; local paths are exempt.
fn check_pins(manifest: &PackageManifest, resolved: Option<&PackageResolved>) -> SwiftpmResult<()> {
    for dependency in &manifest.dependencies {
        if !dependency.is_remote() {
            continue;
        }
        let url = dependency
            .url
            .as_deref()
            .ok_or_else(|| SwiftpmError::TargetGraphInvalid {
                detail: "a remote dependency has no url".to_owned(),
            })?;
        let identity = dependency
            .name
            .clone()
            .unwrap_or_else(|| identity_for_url(url));
        // A pin is only honored when it carries state (a revision or a
        // version); an empty-state pin is no pin at all.
        let pinned = resolved.and_then(|resolved| resolved.pin_for(&identity));
        let honored = pinned.is_some_and(|pin| pin.revision.is_some() || pin.version.is_some());
        if !honored {
            return Err(SwiftpmError::UnpinnedRemote {
                detail: format!("{identity} has no usable pin in Package.resolved"),
            });
        }
    }
    Ok(())
}

/// Validates one dependency edge and returns the name it lowers to.
fn validate_dependency(
    dependency: &TargetDependency,
    target_names: &BTreeSet<&str>,
    product_names: &BTreeSet<&str>,
    dependency_identities: &BTreeSet<String>,
) -> SwiftpmResult<Dependency> {
    let name = dependency.name().to_owned();
    let kind = match dependency {
        TargetDependency::Target(dep_name) => {
            if target_names.contains(dep_name.as_str()) {
                Some(DependencyKind::Target)
            } else {
                None
            }
        }
        TargetDependency::ByName(dep_name) => {
            if target_names.contains(dep_name.as_str()) {
                Some(DependencyKind::Target)
            } else if product_names.contains(dep_name.as_str()) {
                Some(DependencyKind::Product)
            } else {
                None
            }
        }
        TargetDependency::Product { package, .. } => {
            if dependency_identities.contains(package.as_str())
                || product_names.contains(name.as_str())
            {
                Some(DependencyKind::Product)
            } else {
                None
            }
        }
    };
    if let Some(kind) = kind {
        Ok(Dependency::from_kind(kind, name))
    } else {
        Err(SwiftpmError::TargetGraphInvalid {
            detail: format!(
                "dependency {name:?} does not resolve to a declared target, product or package \
                 dependency"
            ),
        })
    }
}

/// The §5.6 product for a `SwiftPM` target kind (HM-21: the seven kinds).
fn product_for_kind(kind: &TargetKind) -> Product {
    match kind {
        TargetKind::Library { dynamic } if *dynamic => Product::DynamicLib,
        TargetKind::Library { .. } | TargetKind::SystemLibrary => Product::StaticLib,
        TargetKind::Executable => Product::Application,
        TargetKind::Test => Product::TestBundle,
        TargetKind::Macro | TargetKind::Plugin { .. } => Product::Bundle,
        TargetKind::Binary { .. } => Product::XCFramework,
    }
}

/// The `min_os` from the `.macos` platform declaration, converted from the
/// `SwiftPM` version token (`v13` → `"13.0"`).
fn min_os_for(manifest: &PackageManifest) -> SwiftpmResult<String> {
    let Some(platform) = manifest.platforms.iter().find(|p| p.name == "macos") else {
        return Ok(DEFAULT_MIN_OS.to_owned());
    };
    match &platform.version {
        None => Ok(DEFAULT_MIN_OS.to_owned()),
        Some(token) => version_token_to_min_os(token),
    }
}

/// Converts `.v13` / `.v13_1` tokens to deployment strings.
fn version_token_to_min_os(token: &str) -> SwiftpmResult<String> {
    let rest = token
        .strip_prefix('v')
        .ok_or_else(|| SwiftpmError::TargetGraphInvalid {
            detail: format!("platform version token {token:?} is not a `v<major>[_<minor>]` token"),
        })?;
    let (major, minor) = match rest.split_once('_') {
        Some((major, minor)) => (major, Some(minor)),
        None => (rest, None),
    };
    if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SwiftpmError::TargetGraphInvalid {
            detail: format!("platform version token {token:?} has an invalid major version"),
        });
    }
    let Some(minor) = minor else {
        return Ok(format!("{major}.0"));
    };
    if minor.is_empty() || !minor.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SwiftpmError::TargetGraphInvalid {
            detail: format!("platform version token {token:?} has an invalid minor version"),
        });
    }
    Ok(format!("{major}.{minor}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tokens_convert_to_deployment_strings() {
        assert_eq!(version_token_to_min_os("v13"), Ok("13.0".to_owned()));
        assert_eq!(version_token_to_min_os("v13_1"), Ok("13.1".to_owned()));
        assert_eq!(version_token_to_min_os("v10_15"), Ok("10.15".to_owned()));
        assert!(version_token_to_min_os("banana").is_err());
    }

    #[test]
    fn target_kinds_map_to_products() {
        assert_eq!(
            product_for_kind(&TargetKind::Executable),
            Product::Application
        );
        assert_eq!(product_for_kind(&TargetKind::Test), Product::TestBundle);
        assert_eq!(
            product_for_kind(&TargetKind::Library { dynamic: true }),
            Product::DynamicLib
        );
        assert_eq!(
            product_for_kind(&TargetKind::Library { dynamic: false }),
            Product::StaticLib
        );
        assert_eq!(product_for_kind(&TargetKind::Macro), Product::Bundle);
        assert_eq!(
            product_for_kind(&TargetKind::Plugin {
                capability: crate::manifest::PluginCapability::BuildTool
            }),
            Product::Bundle
        );
        assert_eq!(
            product_for_kind(&TargetKind::Binary {
                location: crate::manifest::BinaryLocation::Path("a.xcframework".to_owned())
            }),
            Product::XCFramework
        );
        assert_eq!(
            product_for_kind(&TargetKind::SystemLibrary),
            Product::StaticLib
        );
    }
}
