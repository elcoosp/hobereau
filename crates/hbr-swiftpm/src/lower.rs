//! The `hbr-model` lowering (milestones/HM-23.md, docs/ARCHITECTURE.md
//! §A.6 Model contract): a parsed [`PackageManifest`] plus honored
//! [`PackageResolved`] pins lower into [`Target`]s, and with a package
//! root [`lower_package_at`] materializes the on-disk discovery (HM-23
//! A2), the resource bundles and the `Bundle.module` accessors (A1) and
//! the C targets' synthesized module maps (A3). Settings arrays lower
//! into the model target layer with the `SwiftPM` assignment-table mapping
//! and the tools-version gates (A4).
//!
//! Mapping decisions (documented for reviewers):
//! - `.target` → [`Product::StaticLib`] (`SwiftPM` libraries are static by
//!   default), `.library(type: .dynamic)` → [`Product::DynamicLib`],
//!   `.executableTarget` → [`Product::Application`] (the phase-1 product
//!   the bundle stage wraps), `.testTarget` → [`Product::TestBundle`];
//! - the HM-21 target kinds map to the closest phase-1 product:
//!   `.macro` → [`Product::Macro`] (a host-platform plugin executable,
//!   HM-44; before HM-44 it lowered to `Bundle`) and `.plugin` →
//!   [`Product::Bundle`] (loadable `MH_BUNDLE` plugin), `.binaryTarget` →
//!   [`Product::XCFramework`] (prebuilt artifacts are consumed, not
//!   rebuilt), `.systemLibrary` → [`Product::StaticLib`];
//! - platform/`min_os` come from the `.macos` platform declaration
//!   (`v13` → `"13.0"`, `v13_1` → `"13.1"`), defaulting to the §A.11
//!   `"13.0"`; non-macOS platform declarations are tolerated in the
//!   manifest but not lowered (phase 1 is macOS-only);
//! - remote dependencies must be pinned (`HBR-0502` otherwise); local
//!   path dependencies need no pin;
//! - dependencies lower as names and are sorted for determinism;
//!   `.product(name:, package:)` edges are validated against the declared
//!   package dependencies, `.target/.byName` against the declared targets;
//! - settings lower per `SwiftPM`'s own assignment table
//!   (`PackageBuilder.buildSettings`, verified in the `SwiftPM` 6.0
//!   snapshot): `define` → `GCC_PREPROCESSOR_DEFINITIONS` (c/cxx) or
//!   `SWIFT_ACTIVE_COMPILATION_CONDITIONS` (swift), `headerSearchPath` →
//!   `HEADER_SEARCH_PATHS`, `linkedLibrary` → `LINK_LIBRARIES`,
//!   `linkedFramework` → `LINK_FRAMEWORKS`, `unsafeFlags` →
//!   `OTHER_CFLAGS`/`OTHER_CPLUSPLUSFLAGS`/`OTHER_SWIFT_FLAGS`/
//!   `OTHER_LDFLAGS` by tool, `enableUpcomingFeature`/
//!   `enableExperimentalFeature` → `OTHER_SWIFT_FLAGS` flags,
//!   `interoperabilityMode(.cxx)` → `OTHER_SWIFT_FLAGS`
//!   `-cxx-interoperability-mode=default`, `swiftLanguageMode` →
//!   `SWIFT_VERSION`, and the tools version sets the default
//!   `SWIFT_VERSION`. Members outside the phase-1 mapping fail closed
//!   (`HBR-0515`), never dropped; members newer than the declared
//!   tools-version fail closed (`HBR-0514`), never silently applied.
//!   Conditional (`.when(...)`) settings never reach the declarative
//!   lowering: the flat subset routes those manifests to the dump
//!   fallback (HM-21 A3), which evaluates the condition for the phase-1
//!   macOS target and `debug` configuration.
//! - `lower_package` (no file system) carries declared paths; the
//!   end-to-end [`lower_package_at`] materializes sources, headers and
//!   resources from disk (discovery module), synthesizes the
//!   `<Pkg>_<Target>.bundle` records with the `Bundle.module` accessor and
//!   the C targets' module maps. `provenance` stays `None` and `phases`
//!   empty (the HM-18 fence: HM-35+ own spans).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_model::{Dependency, DependencyKind, Platform, Product, Target};

use crate::discover::{self, DiscoveredResource, TargetDiscovery};
use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{PackageManifest, SettingEntry, TargetDecl, TargetDependency, TargetKind};
use crate::resolved::{PackageResolved, identity_for_url};
use crate::tools_version::{ToolsVersion, member_gate};
use crate::traits::{TraitRequest, activate_traits};

/// The phase-1 default deployment target (§7 `min_os`).
const DEFAULT_MIN_OS: &str = "13.0";

/// The end-to-end lowering result: the canonical targets plus the
/// synthesized per-target artifacts (HM-23 A1/A3). The records are plain
/// data the graph, compile and bundle stages consume — no importer types
/// leak past [`hbr_model`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoweredPackage {
    /// The lowered targets, sorted by name (HM-21 determinism). Sources,
    /// headers and resources are the discovered, sorted, repo-relative
    /// file lists (A2).
    pub targets: Vec<Target>,
    /// One record per target with discovered resources (A1): the
    /// `<Pkg>_<Target>` bundle name, its files with rules, the
    /// synthesized `Bundle.module` accessor source and — for an
    /// Objective-C target — the C-family accessor pair.
    pub resource_bundles: Vec<ResourceBundle>,
    /// One record per C target with a public headers directory (A3): the
    /// c99 module name and the synthesized module map content.
    pub module_maps: Vec<ModuleMap>,
}

/// The synthesized resource bundle of one target (HM-23 A1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceBundle {
    /// The owning target's name.
    pub target: String,
    /// The bundle name, `<Pkg>_<Target>` (`SwiftPM`
    /// `manifest.displayName + "_" + targetName`).
    pub bundle_name: String,
    /// The synthesized `resource_bundle_accessor.swift` source with the
    /// bundle name baked in.
    pub accessor_source: String,
    /// The synthesized C-family `resource_bundle_accessor.h` /
    /// `resource_bundle_accessor.m` pair (`SwiftPM` generates it for an
    /// Objective-C target with resources).
    pub clang_accessor: Option<ClangResourceAccessor>,
    /// The discovered resource files with their rules, sorted by path.
    pub resources: Vec<DiscoveredResource>,
}

/// The synthesized C-family resource bundle accessor pair (the
/// `resource_bundle_accessor.h` + `resource_bundle_accessor.m` files
/// `SwiftPM` writes into an Objective-C target's derived sources).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClangResourceAccessor {
    /// The `resource_bundle_accessor.h` content: the C99-mangled
    /// `SWIFTPM_MODULE_BUNDLE` declaration and macro inside the
    /// `__OBJC__` guard.
    pub header: String,
    /// The `resource_bundle_accessor.m` content: the function resolving
    /// the `<Pkg>_<Target>.bundle` directory from the main bundle.
    pub implementation: String,
}

/// The module map record of one target (HM-23 A3, HM-50 scope): a
/// synthesized map for a C target with a public headers directory, or —
/// for a `.systemLibrary` target (HM-50: "systemLibrary with module map
/// and pkg-config") — the author's ON-DISK `module.modulemap` carried
/// verbatim with the declared `pkgConfig:` name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleMap {
    /// The owning target's name.
    pub target: String,
    /// The C99 module name (`spm_mangledToC99ExtendedIdentifier`).
    pub c99name: String,
    /// The public headers directory, target-relative (`include`).
    pub include_dir: String,
    /// The module map content (synthesized for C targets, target-relative
    /// — the hermeticity delta — or the on-disk file's bytes for a
    /// system library).
    pub content: String,
    /// Whether the content was synthesized (`false` = the author's
    /// on-disk `module.modulemap`, the `.systemLibrary` form, HM-50).
    pub synthesized: bool,
    /// The declared `pkgConfig:` name of a `.systemLibrary` target.
    pub pkg_config: Option<String>,
}

/// Lowers a parsed package manifest into the canonical model — the
/// declaration-only form (no file system): declared `sources:`/
/// `resources:` paths ride into the target unchanged, settings lower
/// (HM-23), no discovery, bundles or module maps. The end-to-end form is
/// [`lower_package_at`].
///
/// # Errors
///
/// [`SwiftpmError::UnpinnedRemote`] (`HBR-0502`) when a remote dependency
/// lacks a pin (A2: fail closed), [`SwiftpmError::TargetGraphInvalid`]
/// (`HBR-0506`) for duplicate target names, dangling dependency edges or
/// unknown platform version tokens, [`SwiftpmError::ToolsVersionGate`]
/// (`HBR-0514`) for a setting newer than the declared tools version (A4),
/// [`SwiftpmError::SettingsMemberUnsupported`] (`HBR-0515`) for a member
/// outside the phase-1 mapping.
pub fn lower_package(
    manifest: &PackageManifest,
    resolved: Option<&PackageResolved>,
) -> SwiftpmResult<Vec<Target>> {
    let tools = ToolsVersion::from_manifest(manifest.tools_version.as_deref());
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
                    .or_else(|| dependency.path.as_deref().map(identity_for_url))
                    .unwrap_or_default()
            })
        })
        .collect();

    // The active package traits (SE-0450): the declared default trait
    // expands transitively; SwiftPM passes every enabled trait to the
    // package's targets as a compilation condition.
    let active_traits = activate_traits(&manifest.traits, &TraitRequest::Defaults)?;

    let mut targets = Vec::with_capacity(manifest.targets.len());
    for decl in &manifest.targets {
        let mut deps = Vec::with_capacity(decl.dependencies.len());
        for dependency in &decl.dependencies {
            // A target product dependency whose platform condition omits
            // macOS is inactive in the phase-1 model and never lowers
            // (SwiftPM's platform pruning).
            if !dependency.is_active_on_macos() {
                continue;
            }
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
            settings: {
                let mut settings = lower_settings(
                    decl,
                    tools,
                    manifest.swift_language_versions.first().map(String::as_str),
                    &active_traits,
                )?;
                settings
                    .entry("PRODUCT_MODULE_NAME".to_owned())
                    .or_insert_with(|| hbr_model::swift_module_name(&decl.name));
                settings
            },
            phases: Vec::new(),
            build_rules: Vec::new(),
            provenance: None,
        });
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(targets)
}

/// Lowers a parsed manifest into the canonical model *and* materializes
/// the on-disk reality under `package_root` (HM-23 A1/A2/A3): source,
/// header and resource discovery, the `<Pkg>_<Target>.bundle` records with
/// the `Bundle.module` accessors, and the C targets' synthesized module
/// maps. Pinned remote dependencies are honored exactly like
/// [`lower_package`].
///
/// # Errors
///
/// The [`lower_package`] diagnostics plus
/// [`SwiftpmError::SourceDiscovery`] (`HBR-0513`, A2: the target path,
/// mixed-language fences) and [`SwiftpmError::ResourceRuleDuplicate`]
/// (`HBR-0516`) from the discovery module.
pub fn lower_package_at(
    package_root: &Path,
    manifest: &PackageManifest,
    resolved: Option<&PackageResolved>,
) -> SwiftpmResult<LoweredPackage> {
    let mut targets = lower_package(manifest, resolved)?;
    let tools = ToolsVersion::from_manifest(manifest.tools_version.as_deref());

    // The whole-directory rule counts targets sharing a source-root kind
    // (`targetsWithCommonSourceRoot`): regular, test and plugin roots.
    let regular = manifest
        .targets
        .iter()
        .filter(|target| !matches!(target.kind, TargetKind::Test | TargetKind::Plugin { .. }))
        .count();
    let test = manifest
        .targets
        .iter()
        .filter(|target| matches!(target.kind, TargetKind::Test))
        .count();
    let plugin = manifest
        .targets
        .iter()
        .filter(|target| matches!(target.kind, TargetKind::Plugin { .. }))
        .count();

    let mut bundles = Vec::new();
    let mut maps = Vec::new();
    for target in &mut targets {
        let Some(decl) = manifest
            .targets
            .iter()
            .find(|decl| decl.name == target.name)
        else {
            continue;
        };
        let targets_of_kind = match decl.kind {
            TargetKind::Test => test,
            TargetKind::Plugin { .. } => plugin,
            _ => regular,
        };
        let discovery: TargetDiscovery = if decl.kind == TargetKind::SystemLibrary {
            // A system library carries no compile sources: its inputs are
            // the author's `module.modulemap` (+ headers), so the
            // discovery walk's "no sources" refusal does not apply (HM-50
            // scope: systemLibrary with module map and pkg-config).
            let target_root =
                discover::resolve_target_path(package_root, decl, tools, targets_of_kind)?;
            TargetDiscovery {
                target_path: discover::rel_string(package_root, &target_root)?,
                sources: Vec::new(),
                headers: Vec::new(),
                resources: Vec::new(),
            }
        } else {
            discover::discover_target(package_root, decl, tools, targets_of_kind)?
        };
        target.sources.clone_from(&discovery.sources);
        target.headers.clone_from(&discovery.headers);
        target.resources = discovery
            .resources
            .iter()
            .map(|resource| resource.path.clone())
            .collect();

        if !discovery.resources.is_empty() {
            let bundle_name = format!("{}_{}", manifest.name, decl.name);
            let clang_accessor = discovery
                .sources
                .iter()
                .any(|source| {
                    Path::new(source)
                        .extension()
                        .is_some_and(|extension| matches!(extension.to_str(), Some("m" | "mm")))
                })
                .then(|| clang_resource_accessor(&decl.name, &bundle_name));
            bundles.push(ResourceBundle {
                bundle_name,
                target: decl.name.clone(),
                accessor_source: resource_accessor(&format!("{}_{}", manifest.name, decl.name)),
                clang_accessor,
                resources: discovery.resources.clone(),
            });
        }

        if let Some(map) = module_map_for(package_root, decl, &discovery, tools)? {
            maps.push(map);
        }
    }

    Ok(LoweredPackage {
        targets,
        resource_bundles: bundles,
        module_maps: maps,
    })
}

/// The synthesized module map for a C target (A3): any target with
/// C-family sources — or, at tools ≥ 6.5, header-only C modules — and a
/// public headers directory get `module <c99name> { … }` shaped after
/// `SwiftPM`'s generator. A `.systemLibrary` target (HM-50 scope:
/// "systemLibrary with module map and pkg-config") carries its author's
/// ON-DISK `module.modulemap` verbatim plus the declared `pkgConfig:`
/// name — no synthesis, no include-dir probing; a system library without
/// an on-disk map fails closed.
fn module_map_for(
    package_root: &Path,
    decl: &TargetDecl,
    discovery: &TargetDiscovery,
    tools: ToolsVersion,
) -> SwiftpmResult<Option<ModuleMap>> {
    let c99 = discover::c99name(&decl.name);
    if decl.kind == TargetKind::SystemLibrary {
        let map_path = package_root
            .join(&discovery.target_path)
            .join("module.modulemap");
        let content = std::fs::read_to_string(&map_path).map_err(|error| {
            SwiftpmError::TargetGraphInvalid {
                detail: format!(
                    "the system library {} needs its on-disk module.modulemap and it could \
                     not be read: {error}",
                    decl.name
                ),
            }
        })?;
        return Ok(Some(ModuleMap {
            target: decl.name.clone(),
            c99name: c99,
            include_dir: String::new(),
            content,
            synthesized: false,
            pkg_config: decl.pkg_config.clone(),
        }));
    }
    let has_clang_sources = discovery.sources.iter().any(|source| {
        Path::new(source)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext != "swift")
    });
    let public_headers = decl
        .public_headers_path
        .clone()
        .unwrap_or_else(|| "include".to_owned());
    let has_public_headers = package_root
        .join(&discovery.target_path)
        .join(&public_headers)
        .is_dir();
    let header_only_c = tools.at_least(6, 5);
    if !(has_clang_sources || (header_only_c && has_public_headers)) {
        return Ok(None);
    }
    let Some(kind) = discover::determine_module_map_type(
        &package_root.join(&discovery.target_path),
        &public_headers,
        &c99,
    )?
    else {
        return Ok(None);
    };
    let content = discover::generate_module_map(&c99, &kind);
    Ok(Some(ModuleMap {
        target: decl.name.clone(),
        c99name: c99,
        include_dir: public_headers,
        content,
        synthesized: true,
        pkg_config: decl.pkg_config.clone(),
    }))
}

/// Synthesizes the `SwiftPM` module map for one C-family target whose
/// public headers directory has no on-disk `module.modulemap` (the
/// `KSCrash` C targets in the sentry-cocoa corpus are imported by Swift
/// only through `SwiftPM`'s synthesized map). `target_root` is the target
/// directory and `public_headers` the declared public headers path.
///
/// # Errors
///
/// [`SwiftpmError::SourceDiscovery`] (`HBR-0513`) when the headers layout
/// is invalid for the module map generator.
pub fn synthesized_module_map(
    target_root: &Path,
    public_headers: &str,
    module_name: &str,
) -> SwiftpmResult<Option<String>> {
    let c99 = discover::c99name(module_name);
    let Some(kind) = discover::determine_module_map_type(target_root, public_headers, &c99)? else {
        return Ok(None);
    };
    Ok(Some(discover::generate_module_map(&c99, &kind)))
}

/// The synthesized `resource_bundle_accessor.swift` (HM-23 A1): the
/// hermetic form of `SwiftPM`'s accessor — it probes the executable's
/// resource URL, its own bundle's resource URL and the main bundle URL for
/// `<name>.bundle`. `SwiftPM`'s current template additionally embeds the
/// absolute build path in the `buildPath` probe; a keyed record cannot
/// carry an absolute path (P1), so the accessor keeps the name-derived
/// candidates only (PR drift note).
#[must_use]
pub fn resource_accessor(bundle_name: &str) -> String {
    format!(
        r#"import class Foundation.Bundle

extension Bundle {{
    /// Returns resource bundle for this target.
    static var module: Bundle = {{
        let bundleName = "{}"
        let candidates = [
            Bundle.main.resourceURL,
            Bundle(for: BundleFinder.self).resourceURL,
            Bundle.main.bundleURL,
        ]

        for candidate in candidates {{
            let bundlePath = candidate?.appendingPathComponent(bundleName + ".bundle")
            if let bundle = bundlePath.flatMap(Bundle.init(url:)) {{
                return bundle
            }}
        }}
        fatalError("unable to find bundle named \(bundleName)")
    }}()
}}

private class BundleFinder {{}}
"#,
        bundle_name.replace('"', "\\\"")
    )
}

/// The synthesized C-family `resource_bundle_accessor.h` /
/// `resource_bundle_accessor.m` pair (HM-55 sentry-cocoa corpus):
/// `SwiftPM` generates it for an Objective-C target with resources, the
/// header declaring the C99-mangled `<c99>_SWIFTPM_MODULE_BUNDLE()`
/// function and the `SWIFTPM_MODULE_BUNDLE` macro the target's sources
/// import, the Objective-C implementation resolving the
/// `<bundle_name>.bundle` directory beside the main bundle's resource URL
/// (then its bundle URL). `SwiftPM`'s current template additionally
/// embeds the absolute build path in a `bundleWithPath:` fallback; a
/// keyed record cannot carry an absolute path (P1), so the accessor
/// keeps the name-derived candidates only (the same hermetic deviation as
/// [`resource_accessor`], PR drift note).
#[must_use]
pub fn clang_resource_accessor(target: &str, bundle_name: &str) -> ClangResourceAccessor {
    let c99 = discover::c99name(target);
    let bundle = bundle_name.replace('\\', "\\\\").replace('"', "\\\"");
    let header = format!(
        r#"#if __OBJC__
#import <Foundation/Foundation.h>

#if __cplusplus
extern "C" {{
#endif

NSBundle* {c99}_SWIFTPM_MODULE_BUNDLE(void);

#define SWIFTPM_MODULE_BUNDLE {c99}_SWIFTPM_MODULE_BUNDLE()

#if __cplusplus
}}
#endif
#endif
"#
    );
    let implementation = format!(
        r#"#import <Foundation/Foundation.h>

NSBundle* {c99}_SWIFTPM_MODULE_BUNDLE(void) {{
    NSBundle *mainBundle = [NSBundle mainBundle];
    NSURL *bases[2] = {{ [mainBundle resourceURL], [mainBundle bundleURL] }};
    for (int index = 0; index < 2; index++) {{
        NSURL *url = [bases[index] URLByAppendingPathComponent:@"{bundle}.bundle"];
        if (url == nil) {{
            continue;
        }}
        NSBundle *bundle = [NSBundle bundleWithURL:url];
        if (bundle != nil) {{
            return bundle;
        }}
    }}
    return nil;
}}
"#
    );
    ClangResourceAccessor {
        header,
        implementation,
    }
}

/// Lowers the four settings arrays into the model target layer (HM-23 A4):
/// the `SwiftPM` assignment-table mapping under the tools-version gates.
fn lower_settings(
    decl: &TargetDecl,
    tools: ToolsVersion,
    package_swift_version: Option<&str>,
    active_traits: &[String],
) -> SwiftpmResult<BTreeMap<String, String>> {
    let mut settings = BTreeMap::new();
    // SwiftPM's default assignment: `SWIFT_VERSION = toolsSwiftVersion`;
    // a package-level `swiftLanguageVersions`/`swiftLanguageModes` entry
    // overrides it for every target (sentry-cocoa declares `.v5`).
    let default_swift_version = package_swift_version
        .filter(|version| !version.is_empty())
        .map_or_else(|| tools.default_swift_version().to_owned(), str::to_owned);
    settings.insert("SWIFT_VERSION".to_owned(), default_swift_version);
    // SwiftPM compiles every Objective-C source with ARC (its clang
    // invocation always carries `-fobjc-arc`); the flag is inert on the
    // C/C++ sources of a SwiftPM target. The HM-55 corpus surfaced the
    // missing default on the first real external package (manual
    // reference counting refused `__weak`).
    settings.insert("CLANG_ENABLE_OBJC_ARC".to_owned(), "YES".to_owned());
    // SwiftPM's clang invocation carries `-fmodules` for every C-family
    // target (`@import SentryProfiling;` in sentry-cocoa's Objective-C
    // tests needs it); the flag is inert on targets without modules.
    settings.insert("CLANG_ENABLE_MODULES".to_owned(), "YES".to_owned());
    // SwiftPM 6.3 defines `SWIFT_PACKAGE` and (in its debug build)
    // `DEBUG` on every Swift target (`swiftc ... -D SWIFT_PACKAGE -D
    // DEBUG`, verified against `swift build -v`), so a `#if SWIFT_PACKAGE`
    // branch compiles; SwiftPM's own debug configuration is the phase-1
    // lowering's configuration (`LOWERED_CONFIGURATION`). A target's
    // `swiftSettings` defines append to these defaults.
    settings.insert(
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS".to_owned(),
        "SWIFT_PACKAGE DEBUG".to_owned(),
    );
    // SwiftPM's debug build settings enable testability for every target
    // (`ENABLE_TESTABILITY = YES` → `-enable-testing`): a test target's
    // `@testable import` of a library module fails `#ModuleNotTestable`
    // otherwise (the swift-nio corpus run hit it on
    // `Tests/NIODataStructuresTests/HeapTests.swift`). The configuration
    // condition is not modelled in the target layer yet: the phase-1
    // lowering applies it to every configuration (drift note, HM-55).
    settings.insert("ENABLE_TESTABILITY".to_owned(), "YES".to_owned());
    // SwiftPM gives every target of the package the platform's testing
    // search paths: Swift Build sets `ENABLE_TESTING_SEARCH_PATHS = YES`
    // project-wide and the native toolchain's extra flags add the same
    // `-F <platform>/Developer/Library/Frameworks` / `-I
    // <platform>/Developer/usr/lib` pair to every compiler pass. A plain
    // test-support target (sentry-cocoa's `SentryTestUtilsObjC`
    // `#import <XCTest/XCTest.h>`) needs them just like a test target;
    // the compile stage applies the paths.
    settings.insert("ENABLE_TESTING_SEARCH_PATHS".to_owned(), "YES".to_owned());
    // Array order mirrors SwiftPM's `Target` factory signature:
    // cSettings, cxxSettings, swiftSettings, linkerSettings.
    for (array, entries) in [
        ("cSettings", &decl.c_settings),
        ("cxxSettings", &decl.cxx_settings),
        ("swiftSettings", &decl.swift_settings),
        ("linkerSettings", &decl.linker_settings),
    ] {
        for entry in entries {
            let SettingEntry::Member { member, args } = entry else {
                // A bare string entry (the legacy conditional-target form)
                // has no member to map; SwiftPM treats bare strings in
                // settings arrays as an error. Fail closed.
                return Err(SwiftpmError::SettingsMemberUnsupported {
                    detail: format!("a bare string in {array} has no settings member to map"),
                });
            };
            map_setting(&mut settings, array, member, args, tools)?;
        }
    }
    // SwiftPM adds every enabled package trait as a define of the
    // package's targets (`PackageBuilder.buildSettings`: one
    // `SWIFT_ACTIVE_COMPILATION_CONDITIONS` entry per enabled trait), so
    // `#if <TraitName>` guards compile. Case is preserved: trait names
    // are case-sensitive.
    for trait_name in active_traits {
        append_setting(
            &mut settings,
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
            trait_name,
        );
    }
    dedupe_conditions(&mut settings);
    Ok(settings)
}

/// Deduplicates the space-joined `SWIFT_ACTIVE_COMPILATION_CONDITIONS`
/// tokens: the lowered default `DEBUG` and a manifest `swiftSettings`
/// define select the same condition once.
fn dedupe_conditions(settings: &mut BTreeMap<String, String>) {
    let Some(value) = settings.get("SWIFT_ACTIVE_COMPILATION_CONDITIONS") else {
        return;
    };
    let mut seen = BTreeSet::new();
    let tokens: Vec<&str> = value
        .split_whitespace()
        .filter(|token| seen.insert(*token))
        .collect();
    settings.insert(
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS".to_owned(),
        tokens.join(" "),
    );
}

/// Maps one settings member onto the model settings under its gate
/// (HM-23 A4): gated members first (a newer feature is diagnosed, never
/// silently applied), then the assignment-table mapping.
fn map_setting(
    settings: &mut BTreeMap<String, String>,
    array: &str,
    member: &str,
    args: &[String],
    tools: ToolsVersion,
) -> SwiftpmResult<()> {
    if let Some(minimum) = member_gate(member).filter(|required| *required > tools) {
        return Err(SwiftpmError::ToolsVersionGate {
            detail: format!(
                "{member} is only available in package manifests with \
                 swift-tools-version:{} or newer, but the manifest declares {}",
                minimum.render(),
                tools.render()
            ),
        });
    }
    let first_arg = || {
        args.first()
            .map(String::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match (array, member) {
        ("swiftSettings", "define") => {
            append_setting(
                settings,
                "SWIFT_ACTIVE_COMPILATION_CONDITIONS",
                &first_arg(),
            );
            Ok(())
        }
        ("swiftSettings", "unsafeFlags") => {
            append_setting(settings, "OTHER_SWIFT_FLAGS", &args.join(" "));
            Ok(())
        }
        ("swiftSettings", "enableUpcomingFeature") => {
            append_setting(
                settings,
                "OTHER_SWIFT_FLAGS",
                &format!("-enable-upcoming-feature {}", quote_word(&first_arg())),
            );
            Ok(())
        }
        ("swiftSettings", "enableExperimentalFeature") => {
            append_setting(
                settings,
                "OTHER_SWIFT_FLAGS",
                &format!("-enable-experimental-feature {}", quote_word(&first_arg())),
            );
            Ok(())
        }
        ("swiftSettings", "interoperabilityMode") => {
            // `SwiftPM`: only the Cxx mode emits flags
            // (`-cxx-interoperability-mode=default`); the plain C mode
            // lowers to none.
            if first_arg() == "Cxx" {
                append_setting(
                    settings,
                    "OTHER_SWIFT_FLAGS",
                    "-cxx-interoperability-mode=default",
                );
            }
            Ok(())
        }
        ("swiftSettings", "swiftLanguageMode") => {
            settings.insert("SWIFT_VERSION".to_owned(), first_arg());
            Ok(())
        }
        ("cSettings" | "cxxSettings", "headerSearchPath") => {
            append_setting(settings, "HEADER_SEARCH_PATHS", &first_arg());
            Ok(())
        }
        ("cSettings" | "cxxSettings", "define") => {
            append_setting(settings, "GCC_PREPROCESSOR_DEFINITIONS", &first_arg());
            Ok(())
        }
        ("cSettings", "unsafeFlags") => {
            append_setting(settings, "OTHER_CFLAGS", &args.join(" "));
            Ok(())
        }
        ("cxxSettings", "unsafeFlags") => {
            append_setting(settings, "OTHER_CPLUSPLUSFLAGS", &args.join(" "));
            Ok(())
        }
        ("linkerSettings", "linkedLibrary") => {
            append_setting(settings, "LINK_LIBRARIES", &first_arg());
            Ok(())
        }
        ("linkerSettings", "linkedFramework") => {
            append_setting(settings, "LINK_FRAMEWORKS", &first_arg());
            Ok(())
        }
        ("linkerSettings", "unsafeFlags") => {
            append_setting(settings, "OTHER_LDFLAGS", &args.join(" "));
            Ok(())
        }
        _ => Err(SwiftpmError::SettingsMemberUnsupported {
            detail: format!("{member} in {array} has no phase-1 mapping"),
        }),
    }
}

/// Quotes a flag argument that carries whitespace (the availability
/// macro spellings: `AvailabilityMacro=System 1.1.0:macOS 10.10, iOS 8.0`):
/// the flag settings are space-joined and the compile stage's `words`
/// parser keeps a double-quoted group as one argv token.
fn quote_word(value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value.to_owned()
    }
}

/// Appends one value to a multi-value setting, space-joined in
/// declaration order (the assignment-table accumulation).
fn append_setting(settings: &mut BTreeMap<String, String>, key: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    let entry = settings.entry(key.to_owned()).or_default();
    if !entry.is_empty() {
        entry.push(' ');
    }
    entry.push_str(value);
}

/// A2: every remote dependency must be pinned; local paths are exempt.
/// A dependency the macOS target graph excludes (only non-macOS platform
/// conditions reference it) is pruned by `SwiftPM` and needs no pin.
fn check_pins(manifest: &PackageManifest, resolved: Option<&PackageResolved>) -> SwiftpmResult<()> {
    for dependency in &manifest.dependencies {
        if !dependency.is_remote() || manifest.is_unused_on_macos(dependency) {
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
            if dependency_identities
                .iter()
                .any(|identity| identity.eq_ignore_ascii_case(package))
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
/// `.macro` lowers to [`Product::Macro`] as of HM-44 (macro targets build
/// host-platform plugin executables, not loadable bundles); `.plugin`
/// stays a loadable `MH_BUNDLE` plugin.
fn product_for_kind(kind: &TargetKind) -> Product {
    match kind {
        TargetKind::Library { dynamic } if *dynamic => Product::DynamicLib,
        TargetKind::Library { .. } | TargetKind::SystemLibrary => Product::StaticLib,
        TargetKind::Executable => Product::Application,
        TargetKind::Test => Product::TestBundle,
        TargetKind::Macro => Product::Macro,
        TargetKind::Plugin { .. } => Product::Bundle,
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

/// Converts `.v13` / `.v13_1` tokens (the declarative manifests) and the
/// dotted `"13.0"` / `"10.15.4"` deployment strings (`dump-package`
/// output) to deployment strings.
fn version_token_to_min_os(token: &str) -> SwiftpmResult<String> {
    let (rest, separator) = match token.strip_prefix('v') {
        Some(rest) => (rest, '_'),
        None => (token, '.'),
    };
    let parts: Vec<&str> = rest.split(separator).collect();
    if parts.is_empty()
        || parts.len() > 3
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(SwiftpmError::TargetGraphInvalid {
            detail: format!(
                "platform version token {token:?} is not a `v<major>[_<minor>[_<patch>]]` or \
                 `<major>[.<minor>[.<patch>]]` token"
            ),
        });
    }
    if parts.len() == 1 {
        Ok(format!("{}.0", parts[0]))
    } else {
        Ok(parts.join("."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tokens_convert_to_deployment_strings() {
        assert_eq!(version_token_to_min_os("v13"), Ok("13.0".to_owned()));
        assert_eq!(version_token_to_min_os("v13_1"), Ok("13.1".to_owned()));
        assert_eq!(version_token_to_min_os("v10_15"), Ok("10.15".to_owned()));
        assert_eq!(version_token_to_min_os("12.0"), Ok("12.0".to_owned()));
        assert_eq!(version_token_to_min_os("10.15"), Ok("10.15".to_owned()));
        assert_eq!(version_token_to_min_os("10.15.4"), Ok("10.15.4".to_owned()));
        assert_eq!(version_token_to_min_os("13"), Ok("13.0".to_owned()));
        assert!(version_token_to_min_os("banana").is_err());
        assert!(version_token_to_min_os("12.x").is_err());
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
        assert_eq!(product_for_kind(&TargetKind::Macro), Product::Macro);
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

    #[test]
    fn availability_macro_arguments_with_spaces_stay_one_quoted_word() {
        let mut settings = BTreeMap::new();
        map_setting(
            &mut settings,
            "swiftSettings",
            "enableExperimentalFeature",
            &["AvailabilityMacro=SwiftStdlib 5.0: macOS 10.14.4, iOS 12.2".to_owned()],
            ToolsVersion::parse("5.9").expect("tools"),
        )
        .expect("the feature lowers");
        assert_eq!(
            settings.get("OTHER_SWIFT_FLAGS").map(String::as_str),
            Some(
                "-enable-experimental-feature \"AvailabilityMacro=SwiftStdlib 5.0: macOS 10.14.4, iOS 12.2\""
            )
        );
    }
}
