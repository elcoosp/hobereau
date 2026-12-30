//! Project loading — the import and model stages (HM-30 scope) over the
//! assigned crates: the `hobereau.toml` manifest (HM-20's schema), the
//! `SwiftPM` package (HM-21's declarative parse with the `dump-package`
//! fallback through the §5.4 seam) and the on-disk source materialization
//! `lower_package` deliberately leaves to the consumer (HM-23:
//! "`Target::sources` stays empty — `SwiftPM` sources are implicit on
//! disk").

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use hbr_cas::CasStore;
use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fs::{SymlinkPolicy, WalkOptions, walk_sorted_with, write_atomic};
use hbr_model::{Manifest, Platform, Target};
use hbr_swiftpm::{
    ArtifactLedger, BinaryArtifact, MirrorsConfig, PackageManifest, PackageResolved,
    ResolveOptions, SliceDestination, TargetKind, XcFramework, load_package, locate_xcframework,
    lower_package, parse_manifest, resolve_binary_artifacts, resolve_package_graph,
};

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;

/// The sized bridge over the §5.4 seam: `hbr-swiftpm`'s helpers take
/// `&impl ToolDriver` (sized), while the pipeline carries
/// `Arc<dyn ToolDriver>` so the binary installs the `RealDriver` and the
/// T2 tests install the `FakeDriver`.
pub struct DriverBridge(pub Arc<dyn ToolDriver>);

impl ToolDriver for DriverBridge {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        self.0.as_ref().run(req)
    }
}

/// The compilable source extensions (mirrors `hbr-compile`'s phase-1 set:
/// swiftc plus the clang family; everything else fails closed at action
/// construction, §1 non-goals).
const SOURCE_EXTENSIONS: [&str; 6] = ["swift", "c", "cc", "cpp", "m", "mm"];

/// A loaded project: the HM-20 manifest, the lowered canonical targets
/// with on-disk sources materialized, and the package manifest's target
/// paths.
pub struct LoadedProject {
    /// The HM-20 manifest (from `hobereau.toml`, or the documented defaults).
    pub manifest: Manifest,
    /// The canonical targets (sorted by name, per `lower_package`) with
    /// repo-relative `sources` and `resources`.
    pub targets: Vec<Target>,
    /// The HM-122 A1 instrumented load report (`Some` only for a scoped
    /// load — `load_project_scoped` with a requested target): everything
    /// the manifest declares was seen, exactly the closure was loaded.
    pub load_stats: Option<hbr_model::LoadReport>,
    /// The project-level settings layer: the `.xcodeproj` project
    /// object's merged configurations; empty for a `SwiftPM` package
    /// (whose project layer comes from `hobereau.toml`).
    pub project_settings: BTreeMap<String, String>,
}

/// The env contract (A.11): `HBR_DEVELOPER_DIR` maps to the probe's
/// `DEVELOPER_DIR` (hbr-toolchain), `HBR_CACHE_DIR` rides the config
/// env layer. The raw map the caller passes is the process env.
#[must_use]
pub fn effective_env(raw: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (key, value) in raw {
        env.insert(key.clone(), value.clone());
    }
    if let Some(developer_dir) = raw
        .get("HBR_DEVELOPER_DIR")
        .filter(|value| !value.trim().is_empty())
    {
        env.insert("DEVELOPER_DIR".to_owned(), developer_dir.clone());
    }
    env
}

/// Loads the project: manifest, package and materialized targets.
///
/// # Errors
///
/// [`CliError::ManifestInvalid`] (`HBR-0901`) for an invalid
/// `hobereau.toml`; [`CliError::Orchestration`] (`HBR-0902`) for a missing
/// `Package.swift`, an unreadable source tree or a lowering failure.
pub fn load_project(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<LoadedProject> {
    load_project_scoped(root, raw_env, driver, None)
}

/// [`load_project`] with the HM-122 A1 scope: when `request` names a
/// target, the manifest's declared edges select the target's transitive
/// closure (`hbr_model::scale::select_closure`) and only the closure's
/// targets are materialized (the per-target source-tree walk) — the
/// instrumented count rides [`LoadedProject::load_stats`]. The lowering
/// itself stays whole (it is one in-memory transform of the parsed
/// manifest); what the closure skips is the expensive per-target I/O.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) for a missing `Package.swift`,
/// an unreadable source tree, a lowering failure or an unknown requested
/// target ([`hbr_model::ModelError::ScaleTargetUnknown`], `HBR-3207`).
///
/// The project frontier is detected once for every verb (build, verify,
/// list, show-settings): a `Package.swift` at the root selects the
/// `SwiftPM` path; otherwise exactly one root `.xcodeproj` bundle lowers
/// through the real `hbr-pbxproj`/`hbr-model` stack. A missing frontier
/// keeps the orchestration diagnostic (`HBR-0902`); an ambiguous root
/// with several bundles or an unreadable bundle fails closed with
/// [`CliError::ProjectFrontierInvalid`] (`HBR-0935`).
pub fn load_project_scoped(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    request: Option<&str>,
) -> CliResult<LoadedProject> {
    load_project_impl(root, raw_env, driver, request, false)
}

/// [`load_project_scoped`] with the external `SwiftPM` package dependency
/// lane (HM-55 corpus): every pinned remote dependency resolves through the
/// fetch lane into `<root>/.hobereau/deps`, loads its manifest through the
/// declarative/dump path, lowers its reachable targets before the root
/// targets and resolves the product edges to provider targets, so the
/// dependency modules compile first and their search paths reach the
/// dependents. `list`/`show-settings` keep calling [`load_project`] (no
/// fetch); the build/plan/graph contexts call this entry.
///
/// # Errors
///
/// The [`load_project_scoped`] errors plus [`CliError::Orchestration`]
/// (`HBR-0902`) for a fetch failure, an unprovided product or a target
/// name collision.
pub fn load_project_with_dependencies_scoped(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    request: Option<&str>,
) -> CliResult<LoadedProject> {
    load_project_impl(root, raw_env, driver, request, true)
}

fn load_project_impl(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    request: Option<&str>,
    include_external: bool,
) -> CliResult<LoadedProject> {
    let manifest = load_manifest(root)?;
    if root.join("Package.swift").exists() {
        return load_swiftpm_project(root, raw_env, driver, request, manifest, include_external);
    }
    let bundle = detect_xcodeproj(root)?;
    load_xcodeproj_project(
        root,
        raw_env,
        driver,
        &bundle,
        request,
        manifest,
        include_external,
    )
}

/// The `SwiftPM` frontier: the existing manifest/package/resolved load.
fn load_swiftpm_project(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    request: Option<&str>,
    manifest: Manifest,
    include_external: bool,
) -> CliResult<LoadedProject> {
    let package = load_package_manifest(root, raw_env, driver)?;
    let resolved = load_resolved(root)?;
    let mut all_targets = lower_package(&package, resolved.as_ref())
        .map_err(|error| orchestration(&error.diagnostic()))?;

    // The remote binary-target lane (the HM-55 `sparkle` corpus entry): a
    // `.binaryTarget` carries no source tree — its artifact resolves
    // through the HM-50 checksum lane (download + SHA-256 verification +
    // unzip over the ToolDriver seam, then the `.xcframework` layout,
    // plist and macOS slice are selected). `list`/`show-settings` stay
    // offline (`include_external` false) and only lower the target.
    let mut binary_names = binary_target_names(&package);
    let mut binary_frameworks: BTreeMap<String, BinaryFramework> = BTreeMap::new();
    if include_external && !binary_names.is_empty() {
        binary_frameworks = resolve_package_binary_frameworks(
            root,
            root,
            raw_env,
            driver,
            &package,
            &root.join(".hobereau"),
        )?;
    }

    // The declarative target paths (SwiftPM defaults: `Sources/<name>`,
    // `Tests/<name>` for a test target, `Plugins/<name>` for a plugin
    // target).
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    let mut excludes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut declared_sources: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for decl in &package.targets {
        let path = crate::external::default_target_path(decl);
        paths.insert(decl.name.clone(), path);
        excludes.insert(decl.name.clone(), decl.exclude.clone());
        declared_sources.insert(decl.name.clone(), decl.sources.clone());
    }

    // The external SwiftPM package dependency lane: only the build path
    // loads dependencies (list/show-settings stay offline); a manifest
    // with the remote dependency declarations triggers the fetch lane.
    let mut external_names: BTreeSet<String> = BTreeSet::new();
    if include_external
        && package
            .dependencies
            .iter()
            .any(|dependency| dependency.url.is_some() || dependency.path.is_some())
    {
        let external = crate::external::load_external_dependencies(
            root,
            raw_env,
            driver,
            &package,
            resolved.as_ref(),
            &all_targets,
        )?;
        let mut products = external.products;
        for product in &package.products {
            if products.contains_key(&product.name) {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "product {:?} is provided by both the root package and a resolved \
                         dependency",
                        product.name
                    ),
                });
            }
            products.insert(product.name.clone(), product.targets.clone());
        }
        let mut dependency_targets = external.targets;
        crate::external::rewrite_product_deps(&mut all_targets, &products)?;
        crate::external::rewrite_product_deps(&mut dependency_targets, &products)?;
        external_names = dependency_targets
            .iter()
            .map(|target| target.name.clone())
            .collect();
        all_targets.extend(dependency_targets);
        all_targets.sort_by(|a, b| a.name.cmp(&b.name));
        paths.extend(external.paths);
        binary_frameworks.extend(external.frameworks);
    }

    wire_binary_frameworks(&mut all_targets, &binary_frameworks)?;

    // The HM-122 A1 closure selection: from the lowered targets' declared
    // edges, before any materialization. Without a request the load stays
    // whole (`load_stats` stays `None` — the unscoped load never claims a
    // closure it did not compute).
    let selection = match request {
        Some(name) => {
            let edges = hbr_model::declared_edges(&all_targets);
            Some(
                hbr_model::select_closure(name, &edges)
                    .map_err(|error| orchestration(&error.diagnostic()))?,
            )
        }
        None => None,
    };

    // A manifest-less package (no hobereau.toml) carries no bundle
    // identifier anywhere: Package.swift has none, so the lowered
    // executable targets would fail the HM-29 plist's required-key check.
    // The loader synthesizes a deterministic SwiftPM-shaped identifier
    // (`<package>.<target>`) for them; a hobereau.toml identifier still
    // wins.
    let manifest_less = !root.join("hobereau.toml").is_file();
    let mut targets = Vec::with_capacity(all_targets.len());
    for mut target in all_targets {
        if let Some(selection) = &selection
            && !selection.selected.contains(&target.name)
        {
            continue;
        }
        // The external dependency targets arrive materialized (their
        // checkout prefix already applied) — only the root targets walk
        // the on-disk source tree here.
        if external_names.contains(&target.name) {
            targets.push(target);
            continue;
        }
        // A `.binaryTarget` carries no source tree: its artifact resolved
        // above through the checksum lane and its lowered product is the
        // prebuilt xcframework, so the source walk (which would demand a
        // non-existent `Sources/<name>`) is skipped.
        if binary_names.contains(&target.name) {
            targets.push(without_source_walk(target, &package));
            continue;
        }
        let Some(target_dir) = paths.get(&target.name) else {
            return Err(CliError::Orchestration {
                detail: format!("target {} has no source path", target.name),
            });
        };
        target.sources = materialize_target_sources(
            root,
            target_dir,
            declared_sources
                .get(&target.name)
                .map_or(&[][..], Vec::as_slice),
            excludes.get(&target.name).map_or(&[][..], Vec::as_slice),
        )?;
        // Swift's `package` access level needs the package identity
        // (SwiftPM always passes `-package-name <name>`); the importer
        // carries the package name so the swift argv synthesis emits it.
        target
            .settings
            .insert("SWIFT_PACKAGE_NAME".to_owned(), package.name.clone());
        target.settings.insert(
            "PRODUCT_MODULE_NAME".to_owned(),
            hbr_model::swift_module_name(&target.name),
        );
        if manifest_less
            && !target
                .settings
                .contains_key("INFOPLIST_KEY_CFBundleIdentifier")
            && !target.settings.contains_key("PRODUCT_BUNDLE_IDENTIFIER")
        {
            target.settings.insert(
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                format!(
                    "{}.{}",
                    bundle_component(&package.name),
                    bundle_component(&target.name)
                ),
            );
        }
        // SwiftPM resolves a c/cxx `headerSearchPath` relative to the
        // target's own directory; the lowered setting keeps the declared
        // relative text (HM-23 A4), and the compile stage emits each
        // entry verbatim as `-I`, so the repo-relative join happens here
        // (the HM-55 corpus hit the missing join on SDWebImage's
        // `headerSearchPath("Private")`).
        if let Some(search_paths) = target.settings.get("HEADER_SEARCH_PATHS").cloned() {
            let joined = search_paths
                .split_whitespace()
                .map(|entry| join_rel(target_dir, entry))
                .collect::<Vec<_>>()
                .join(" ");
            target
                .settings
                .insert("HEADER_SEARCH_PATHS".to_owned(), joined);
        }
        target.resources = target
            .resources
            .iter()
            .map(|resource| join_rel(target_dir, resource))
            .collect();
        ensure_synthesized_module_map(root, target_dir, &target)?;
        for resource in &target.resources {
            let path = root.join(resource);
            if !path.exists() {
                return Err(CliError::Orchestration {
                    detail: format!("resource {resource:?} does not exist under the target"),
                });
            }
        }
        // The manifest's bundle identifier (HM-20's additive
        // `project.bundle_identifier`) feeds the HM-29 plist synthesis
        // unless the target carries its own.
        if let Some(identifier) = manifest.project.bundle_identifier.clone() {
            let has_own = target
                .settings
                .contains_key("INFOPLIST_KEY_CFBundleIdentifier")
                || target.settings.contains_key("PRODUCT_BUNDLE_IDENTIFIER");
            if !has_own {
                target
                    .settings
                    .insert("INFOPLIST_KEY_CFBundleIdentifier".to_owned(), identifier);
            }
        }
        targets.push(target);
    }
    // Clang module visibility (the HM-55 corpus hit the hole on
    // SDWebImageMapKit's `<SDWebImage/SDWebImage.h>`): SwiftPM passes
    // `-I <target>/<publicHeadersPath>` for the target itself and every C
    // dependency. The compile stage emits HEADER_SEARCH_PATHS entries
    // verbatim as `-I`, so the repo-relative include directories join the
    // setting here (after the declared search paths).
    let include_dirs: BTreeMap<String, String> = targets
        .iter()
        .filter_map(|target| {
            let dir = paths.get(&target.name)?;
            let public = target.headers.first().map_or("include", String::as_str);
            let candidate = join_rel(dir, public);
            root.join(&candidate)
                .is_dir()
                .then(|| (target.name.clone(), candidate))
        })
        .collect();
    add_include_dirs(&mut targets, &include_dirs)?;
    wire_swift_objc_interfaces(root, &mut targets)?;
    wire_clang_resource_accessors(root, &mut targets)?;
    Ok(LoadedProject {
        load_stats: selection.map(|selection| hbr_model::LoadReport {
            available: selection.available,
            loaded: selection.selected.len(),
        }),
        manifest,
        targets,
        project_settings: BTreeMap::new(),
    })
}

/// Appends the C-family include directories (the target's own and its
/// transitive dependency closure's) to every target's
/// `HEADER_SEARCH_PATHS`.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the dependency closure
/// is malformed (a dependency cycle).
fn add_include_dirs(
    targets: &mut [Target],
    include_dirs: &BTreeMap<String, String>,
) -> CliResult<()> {
    let declared = hbr_model::declared_edges(targets);
    for target in targets.iter_mut() {
        let mut extra: Vec<String> = Vec::new();
        if let Some(dir) = include_dirs.get(&target.name) {
            extra.push(dir.clone());
        }
        // The transitive closure, not only the direct edges: a Swift
        // module importing a Swift dependency that itself imports a C
        // module needs the C module map on the search path too (the
        // swift-nio corpus hit `missing required module 'CNIOAtomics'`
        // when NIOCore imported NIOConcurrencyHelpers).
        let closure = hbr_model::select_closure(&target.name, &declared)
            .map_err(|error| orchestration(&error.diagnostic()))?;
        for dep in &closure.selected {
            if dep != &target.name
                && let Some(dir) = include_dirs.get(dep)
            {
                extra.push(dir.clone());
            }
        }
        if extra.is_empty() {
            continue;
        }
        let existing = target
            .settings
            .get("HEADER_SEARCH_PATHS")
            .cloned()
            .unwrap_or_default();
        let mut entries: Vec<String> = existing.split_whitespace().map(ToOwned::to_owned).collect();
        entries.extend(extra);
        target
            .settings
            .insert("HEADER_SEARCH_PATHS".to_owned(), entries.join(" "));
    }
    Ok(())
}

/// Whether the target compiles Swift sources.
fn has_swift_sources(target: &Target) -> bool {
    target.sources.iter().any(|source| {
        Path::new(source)
            .extension()
            .is_some_and(|ext| ext == "swift")
    })
}

/// Whether the target compiles any C-family source.
fn has_c_family_sources(target: &Target) -> bool {
    target.sources.iter().any(|source| {
        Path::new(source)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext, "c" | "cc" | "cpp" | "m" | "mm"))
    })
}

/// The module map that exposes a Swift target's generated `ObjC`
/// interface header (the shape `SwiftPM` writes beside the header: the
/// module named by the target, the header map-relative so the text never
/// carries a checkout path).
#[must_use]
fn swift_interface_module_map(module: &str, header: &str) -> String {
    format!("module {module} {{\n    header \"{header}\"\n}}\n")
}

/// Wires the generated `ObjC` interface of every Swift target a
/// C-family target of the package consumes (the sentry-cocoa corpus: an
/// `ObjC` target `@import`s the Swift module of its own package). The
/// Swift target emits `<module>-Swift.h` (`SWIFT_OBJC_INTERFACE_HEADER_NAME`,
/// the Xcode default `<PRODUCT_MODULE_NAME>`-shaped name, set only when
/// the target declares none), the module map lands in the module's build
/// directory (`build/<module>/module.modulemap`, beside the header the
/// swift action declares) and every C-family consumer gets that
/// directory on its `HEADER_SEARCH_PATHS` — `-fmodules` (the `SwiftPM`
/// lowering's `CLANG_ENABLE_MODULES=YES`) discovers the map there.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the dependency closure
/// is malformed (a dependency cycle).
fn wire_swift_objc_interfaces(root: &Path, targets: &mut [Target]) -> CliResult<()> {
    let edges = hbr_model::declared_edges(targets);
    let swift: BTreeSet<String> = targets
        .iter()
        .filter(|target| has_swift_sources(target))
        .map(|target| target.name.clone())
        .collect();
    if swift.is_empty() {
        return Ok(());
    }
    // consumer -> the Swift modules its transitive dependency closure holds.
    let mut consumers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut consumed: BTreeSet<String> = BTreeSet::new();
    for target in targets.iter() {
        if !has_c_family_sources(target) {
            continue;
        }
        let closure = hbr_model::select_closure(&target.name, &edges)
            .map_err(|error| orchestration(&error.diagnostic()))?;
        let modules: Vec<String> = closure
            .selected
            .iter()
            .filter(|name| name.as_str() != target.name && swift.contains(*name))
            .cloned()
            .collect();
        if modules.is_empty() {
            continue;
        }
        consumed.extend(modules.iter().cloned());
        consumers.insert(target.name.clone(), modules);
    }
    if consumed.is_empty() {
        return Ok(());
    }
    for target in targets.iter_mut() {
        if consumed.contains(&target.name) {
            let module = hbr_compile::target_module_name(target);
            let default_header = format!("{module}-Swift.h");
            let header = target
                .settings
                .get("SWIFT_OBJC_INTERFACE_HEADER_NAME")
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    target.settings.insert(
                        "SWIFT_OBJC_INTERFACE_HEADER_NAME".to_owned(),
                        default_header.clone(),
                    );
                    default_header
                });
            let map = root.join("build").join(&module).join("module.modulemap");
            std::fs::create_dir_all(map.parent().unwrap_or(root)).map_err(|error| {
                CliError::Orchestration {
                    detail: format!(
                        "the module directory for target {} is unwritable: {error}",
                        target.name
                    ),
                }
            })?;
            std::fs::write(&map, swift_interface_module_map(&module, &header)).map_err(
                |error| CliError::Orchestration {
                    detail: format!(
                        "the module map for target {} is unwritable: {error}",
                        target.name
                    ),
                },
            )?;
        }
        let Some(modules) = consumers.get(&target.name) else {
            continue;
        };
        let existing = target
            .settings
            .get("HEADER_SEARCH_PATHS")
            .cloned()
            .unwrap_or_default();
        let mut entries: Vec<String> = existing.split_whitespace().map(ToOwned::to_owned).collect();
        for module in modules {
            let dir = format!("build/{}", hbr_model::swift_module_name(module));
            if !entries.contains(&dir) {
                entries.push(dir);
            }
        }
        target
            .settings
            .insert("HEADER_SEARCH_PATHS".to_owned(), entries.join(" "));
    }
    Ok(())
}

/// Whether the target compiles any Objective-C source (`SwiftPM`
/// generates the C-family resource bundle accessor only for a target
/// whose sources include Objective-C files).
fn has_objc_sources(target: &Target) -> bool {
    target.sources.iter().any(|source| {
        Path::new(source)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| matches!(extension, "m" | "mm"))
    })
}

/// Wires `SwiftPM`'s generated C-family resource bundle accessor (HM-55
/// sentry-cocoa corpus: `SentryTestUtilsObjC`'s `SentryTestResourceBundle.m`
/// imports `resource_bundle_accessor.h`): every target with resources and
/// Objective-C sources gets the hermetic `.h`/`.m` pair under
/// `build/<target>/DerivedSources/`, the `.m` joins the target's sources
/// so the implementation compiles with the target, and the
/// `SWIFTPM_RESOURCE_ACCESSOR_HEADER` setting names the header the
/// compile stage pre-includes on the target's non-C units.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the generated files
/// cannot be written under the build directory.
fn wire_clang_resource_accessors(root: &Path, targets: &mut [Target]) -> CliResult<()> {
    for target in targets.iter_mut() {
        if target.resources.is_empty() || !has_objc_sources(target) {
            continue;
        }
        let Some(package_name) = target
            .settings
            .get("SWIFT_PACKAGE_NAME")
            .filter(|name| !name.is_empty())
            .cloned()
        else {
            continue;
        };
        let bundle_name = format!("{package_name}_{}", target.name);
        let accessor = hbr_swiftpm::clang_resource_accessor(&target.name, &bundle_name);
        let module = hbr_compile::target_module_name(target);
        let dir = format!("build/{module}/DerivedSources");
        let header = format!("{dir}/resource_bundle_accessor.h");
        let implementation = format!("{dir}/resource_bundle_accessor.m");
        std::fs::create_dir_all(root.join(&dir)).map_err(|error| CliError::Orchestration {
            detail: format!(
                "the resource accessor directory for target {} is unwritable: {error}",
                target.name
            ),
        })?;
        for (path, content) in [
            (&header, accessor.header.as_bytes()),
            (&implementation, accessor.implementation.as_bytes()),
        ] {
            write_atomic(&root.join(path), content).map_err(|error| CliError::Orchestration {
                detail: format!(
                    "a resource accessor file for target {} is unwritable: {}",
                    target.name,
                    error.diagnostic().message()
                ),
            })?;
        }
        target
            .settings
            .insert("SWIFTPM_RESOURCE_ACCESSOR_HEADER".to_owned(), header);
        if !target.sources.contains(&implementation) {
            target.sources.push(implementation);
            target.sources.sort();
        }
    }
    Ok(())
}

/// The root-relative name of the one `.xcodeproj` bundle under `root`
/// (the `SwiftPM` frontier never reaches here: a present `Package.swift`
/// wins). Missing and ambiguous roots fail closed (`HBR-0935`).
fn detect_xcodeproj(root: &Path) -> CliResult<String> {
    let entries = std::fs::read_dir(root).map_err(|error| CliError::ProjectFrontierInvalid {
        detail: format!("the project root does not list: {error}"),
    })?;
    let mut bundles: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && path
                .extension()
                .is_some_and(|extension| extension == "xcodeproj")
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            bundles.push(name.to_owned());
        }
    }
    bundles.sort();
    match bundles.len() {
        // The pre-frontier contract (a bare directory is the orchestration
        // failure) stays HBR-0902; the detail now names both frontiers.
        0 => Err(CliError::Orchestration {
            detail: "the project root carries neither a Package.swift nor an .xcodeproj \
                     bundle"
                .to_owned(),
        }),
        1 => Ok(bundles.remove(0)),
        _ => Err(CliError::ProjectFrontierInvalid {
            detail: format!(
                "the project root carries {} .xcodeproj bundles ({}); select one with --project",
                bundles.len(),
                bundles.join(", ")
            ),
        }),
    }
}

/// The `.xcodeproj` frontier: reads `<bundle>/project.pbxproj` and lowers
/// it through the real [`hbr_pbxproj::import_project`] stack into the
/// canonical [`hbr_model::Project`], then adapts it to [`LoadedProject`].
///
/// The pbxproj diagnostic rides through unchanged in [`CliError::Failure`]
/// (a non-macOS `SDKROOT` is `HBR-0404`, an unsupported product type is
/// `HBR-0408`, …) — the fail-closed refusal for the parts the phase-1
/// pipeline cannot plan. Sources and resources are normalised from the
/// importer's `@repo/<rel>` token renderings to repo-relative paths (the
/// `@repo/` prefix is the model's namespace, not a filesystem path).
fn load_xcodeproj_project(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    bundle: &str,
    request: Option<&str>,
    manifest: Manifest,
    include_external: bool,
) -> CliResult<LoadedProject> {
    let pbxproj_path = root.join(bundle).join("project.pbxproj");
    let text = std::fs::read_to_string(&pbxproj_path).map_err(|error| {
        CliError::ProjectFrontierInvalid {
            detail: format!("{bundle} has no readable project.pbxproj: {error}"),
        }
    })?;
    let (project, report) = hbr_pbxproj::import_project_report(&text, Some(root))
        .map_err(|error| CliError::Failure(error.diagnostic()))?;

    let mut manifest = manifest;
    manifest.project.name.clone_from(&project.name);
    let platforms: Vec<hbr_model::Platform> = hbr_model::Platform::ALL
        .iter()
        .copied()
        .filter(|platform| {
            project
                .targets
                .iter()
                .any(|target| target.platforms.contains(platform))
        })
        .collect();
    if !platforms.is_empty() {
        manifest.project.platforms = platforms;
    }

    let mut targets: Vec<Target> = project
        .targets
        .into_iter()
        .map(|mut target| {
            target.sources = target
                .sources
                .iter()
                .map(|path| repo_relative(path))
                .collect();
            target.resources = target
                .resources
                .iter()
                .map(|path| repo_relative(path))
                .collect();
            target.headers = target
                .headers
                .iter()
                .map(|path| repo_relative(path))
                .collect();
            target
        })
        .collect();

    // The `.xcodeproj` SwiftPM package dependency lane (the HM-55 corpus
    // `iina` entry: `no such module 'Mustache'`): the project's
    // `XCRemoteSwiftPackageReference`/`XCLocalSwiftPackageReference`
    // declarations resolve through the same fetch lane the SwiftPM root
    // uses, pinned by the workspace's
    // `project.xcworkspace/xcshareddata/swiftpm/Package.resolved`. The
    // product edges the importer lowered as `Package` rewrite to the
    // provider targets, so the dependency modules compile before their
    // importers and their include directories reach the dependents
    // (`list`/`show-settings` stay offline).
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    if include_external && !report.packages.is_empty() {
        let package = xcodeproj_package_manifest(&project.name, &report.packages);
        let resolved = load_xcodeproj_resolved(root, bundle)?;
        let external = crate::external::load_external_dependencies(
            root,
            raw_env,
            driver,
            &package,
            resolved.as_ref(),
            &targets,
        )?;
        let binary_frameworks = external.frameworks;
        let products = external.products;
        let mut dependency_targets = external.targets;
        crate::external::rewrite_product_deps(&mut targets, &products)?;
        crate::external::rewrite_product_deps(&mut dependency_targets, &products)?;
        paths.extend(external.paths);
        targets.extend(dependency_targets);
        targets.sort_by(|a, b| a.name.cmp(&b.name));
        let include_dirs: BTreeMap<String, String> = paths
            .iter()
            .filter_map(|(name, dir)| {
                let target = targets.iter().find(|target| &target.name == name)?;
                let public = target.headers.first().map_or("include", String::as_str);
                let candidate = join_rel(dir, public);
                root.join(&candidate)
                    .is_dir()
                    .then(|| (name.clone(), candidate))
            })
            .collect();
        add_include_dirs(&mut targets, &include_dirs)?;
        wire_swift_objc_interfaces(root, &mut targets)?;
        wire_binary_frameworks(&mut targets, &binary_frameworks)?;
    }

    // The HM-122 A1 closure selection over the merged targets' declared
    // edges (the `PBXTargetDependency` / rewritten package edges).
    let selection = match request {
        Some(name) => {
            let edges = hbr_model::declared_edges(&targets);
            Some(
                hbr_model::select_closure(name, &edges)
                    .map_err(|error| orchestration(&error.diagnostic()))?,
            )
        }
        None => None,
    };
    let targets: Vec<Target> = targets
        .into_iter()
        .filter(|target| {
            selection
                .as_ref()
                .is_none_or(|selection| selection.selected.contains(&target.name))
        })
        .collect();
    Ok(LoadedProject {
        load_stats: selection.map(|selection| hbr_model::LoadReport {
            available: selection.available,
            loaded: selection.selected.len(),
        }),
        manifest,
        targets,
        project_settings: project.settings,
    })
}

/// The synthetic package manifest for an `.xcodeproj`'s `SwiftPM` package
/// references: the fetch lane reads the dependency declarations, the
/// resolved pins stay in the workspace's `Package.resolved`.
fn xcodeproj_package_manifest(
    project_name: &str,
    packages: &[hbr_pbxproj::PackageRef],
) -> PackageManifest {
    let dependencies = packages
        .iter()
        .map(|package| match package {
            hbr_pbxproj::PackageRef::Remote { url, requirement } => hbr_swiftpm::DependencyDecl {
                name: None,
                url: Some(url.clone()),
                path: None,
                requirement: Some(requirement.render()),
                requirement_kind: None,
                condition: None,
                trait_selection: Vec::new(),
            },
            hbr_pbxproj::PackageRef::Local { path } => hbr_swiftpm::DependencyDecl {
                name: None,
                url: None,
                path: Some(path.clone()),
                requirement: None,
                requirement_kind: None,
                condition: None,
                trait_selection: Vec::new(),
            },
        })
        .collect();
    PackageManifest {
        name: project_name.to_owned(),
        dependencies,
        ..PackageManifest::default()
    }
}

/// Loads the `.xcodeproj` workspace's `SwiftPM` pin file
/// (`project.xcworkspace/xcshareddata/swiftpm/Package.resolved`).
fn load_xcodeproj_resolved(root: &Path, bundle: &str) -> CliResult<Option<PackageResolved>> {
    load_resolved_file(
        &root
            .join(bundle)
            .join("project.xcworkspace/xcshareddata/swiftpm/Package.resolved"),
    )
}

/// One `CFBundleIdentifier` component: characters outside the identifier
/// set (alphanumerics, `.`, `-`) become `-`, so a package or target name
/// with an underscore still renders a valid identifier.
fn bundle_component(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '.' {
                character
            } else {
                '-'
            }
        })
        .collect()
}

/// Strips the importer's `@repo/` namespace from a resolved path; any
/// other rendering (an `@sdk/`, `@products/` or absolute token) stays
/// verbatim so the downstream stage refuses it typed.
fn repo_relative(path: &str) -> String {
    path.strip_prefix("@repo/")
        .map_or_else(|| path.to_owned(), ToOwned::to_owned)
}

/// Loads `hobereau.toml`, or falls back to the documented defaults.
fn load_manifest(root: &Path) -> CliResult<Manifest> {
    let path = root.join("hobereau.toml");
    if !path.is_file() {
        return Ok(default_manifest());
    }
    Manifest::from_path(&path).map_err(|error| CliError::ManifestInvalid {
        detail: error.to_string(),
    })
}

/// The defaults when no manifest exists (phase 1: macOS-only, auto
/// backend, zero jobs = `num_cpus`).
fn default_manifest() -> Manifest {
    Manifest {
        project: hbr_model::ProjectSection {
            name: "App".to_owned(),
            platforms: vec![Platform::MacOs],
            min_os: "13.0".to_owned(),
            bundle_identifier: None,
        },
        toolchain: None,
        link: hbr_model::LinkSection {
            backend: hbr_model::LinkBackend::Auto,
            peregrine: String::new(),
        },
        cache: hbr_model::CacheSection {
            dir: "~/.cache/hobereau".to_owned(),
            verify: false,
        },
        build: hbr_model::BuildSection { jobs: 0 },
        macros: hbr_model::MacrosSection::default(),
        scripts: hbr_model::ScriptsSection::default(),
        compile: hbr_model::CompileSection::default(),
        targets: None,
        destinations: None,
        signing: None,
        unstable: None,
    }
}

/// Reads and parses `Package.swift` (declarative subset first, the
/// HM-08 `dump-package` fallback through the driver otherwise).
pub(crate) fn load_package_manifest(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<PackageManifest> {
    let path = root.join("Package.swift");
    let text = std::fs::read_to_string(&path).map_err(|error| CliError::Orchestration {
        detail: format!("Package.swift is unreadable: {error}"),
    })?;
    // The declarative subset parses with ZERO subprocess calls (HM-08 A1);
    // only an unsupported construct falls back to dump-package through the
    // §5.4 seam (imperative manifests).
    match parse_manifest(&text) {
        Ok(manifest) => Ok(manifest),
        Err(reason) => load_package(&DriverBridge(Arc::clone(driver)), root, raw_env, &text)
            .map_err(|error| orchestration(&error.diagnostic()))
            .map_err(|error| match error {
                CliError::Orchestration { .. } => CliError::Orchestration {
                    detail: format!(
                        "the manifest is outside the declarative subset ({}) and the \
                         dump-package fallback failed: {}",
                        reason.detail,
                        error.diagnostic().message()
                    ),
                },
                other => other,
            }),
    }
}

/// Loads `Package.resolved` when present (HM-08 A2 pins).
fn load_resolved(root: &Path) -> CliResult<Option<PackageResolved>> {
    load_resolved_file(&root.join("Package.resolved"))
}

/// Reads one `Package.resolved` file when present.
fn load_resolved_file(path: &Path) -> CliResult<Option<PackageResolved>> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path).map_err(|error| CliError::Orchestration {
        detail: format!("Package.resolved is unreadable: {error}"),
    })?;
    PackageResolved::from_json(&text)
        .map(Some)
        .map_err(|error| orchestration(&error.diagnostic()))
}

/// Writes the synthesized `module.modulemap` for a C-family target whose
/// public headers directory has none (`SwiftPM` generates one at build
/// time; a Swift module importing the C target needs it on the include
/// path).
pub(crate) fn ensure_synthesized_module_map(
    package_root: &Path,
    target_dir: &str,
    target: &Target,
) -> CliResult<()> {
    let has_c = target.sources.iter().any(|source| {
        !Path::new(source)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("swift"))
    });
    if !has_c {
        return Ok(());
    }
    let public = target.headers.first().map_or("include", String::as_str);
    let include = package_root.join(join_rel(target_dir, public));
    if !include.is_dir() {
        return Ok(());
    }
    let map_path = include.join("module.modulemap");
    if map_path.exists() {
        return Ok(());
    }
    let content = match hbr_swiftpm::synthesized_module_map(&include, ".", &target.name) {
        Ok(Some(content)) => content,
        Ok(None) => return Ok(()),
        Err(error) => return Err(orchestration(&error.diagnostic())),
    };
    std::fs::write(&map_path, content).map_err(|error| CliError::Orchestration {
        detail: format!(
            "the synthesized module map for target {} is unwritable: {error}",
            target.name
        ),
    })
}

/// The names of the package's `.binaryTarget` declarations (HM-55
/// `sparkle` corpus entry): these carry no source tree and resolve their
/// artifact through the HM-50 checksum lane instead.
fn binary_target_names(package: &PackageManifest) -> BTreeSet<String> {
    package
        .targets
        .iter()
        .filter(|decl| matches!(decl.kind, TargetKind::Binary { .. }))
        .map(|decl| decl.name.clone())
        .collect()
}

/// The selected macOS arm64 slice of one prebuilt binary target: the
/// framework name a consumer links (`-framework <name>`) and the
/// repo-relative directory that carries `<name>.framework`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BinaryFramework {
    /// The framework bundle's name without the `.framework` suffix.
    pub name: String,
    /// The repo-relative slice directory holding `<name>.framework`.
    pub search_path: String,
}

/// A binary target skips the source walk: the artifact resolved through
/// the checksum lane and only the package identity settings apply.
fn without_source_walk(mut target: Target, package: &PackageManifest) -> Target {
    target
        .settings
        .insert("SWIFT_PACKAGE_NAME".to_owned(), package.name.clone());
    target.settings.insert(
        "PRODUCT_MODULE_NAME".to_owned(),
        hbr_model::swift_module_name(&target.name),
    );
    target
}

/// Resolves every declared `.binaryTarget` of `package` through the
/// HM-50 checksum lane and selects its macOS arm64 slice: the extracted
/// `.xcframework` is parsed, the slice matching the phase-1 destination
/// is picked, and the slice's framework directory becomes a repo-relative
/// search path keyed by the binary target's name.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) for a download, checksum,
/// layout, plist, slice or repo-relative-path failure; a slice path
/// outside the project root cannot enter a keyed build and fails closed.
pub(crate) fn resolve_package_binary_frameworks(
    root: &Path,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    package: &PackageManifest,
    state_dir: &Path,
) -> CliResult<BTreeMap<String, BinaryFramework>> {
    let cas = CasStore::open(&state_dir.join("cas")).map_err(|error| CliError::CacheFailed {
        detail: error.to_string(),
    })?;
    let artifacts_root = state_dir.join("artifacts");
    let mut ledger = ArtifactLedger::new();
    let bridge = DriverBridge(Arc::clone(driver));
    let resolution = resolve_binary_artifacts(
        &bridge,
        package_root,
        raw_env,
        package,
        &cas,
        &artifacts_root,
        &mut ledger,
    )
    .map_err(|error| orchestration(&error.diagnostic()))?;
    let mut frameworks = BTreeMap::new();
    for artifact in resolution.artifacts {
        let (identity, framework_dir) = match artifact {
            BinaryArtifact::Path { identity, path } => (identity, path),
            BinaryArtifact::Verified {
                identity,
                artifact_dir,
                ..
            } => {
                let located = locate_xcframework(&artifact_dir, &identity)
                    .map_err(|error| orchestration(&error.diagnostic()))?;
                (identity, located)
            }
        };
        let framework = XcFramework::open(&framework_dir)
            .map_err(|error| orchestration(&error.diagnostic()))?;
        let slice = framework
            .select_slice(&SliceDestination::new("macos", "arm64", None))
            .map_err(|error| orchestration(&error.diagnostic()))?;
        let slice_framework = framework_dir
            .join(&slice.library_identifier)
            .join(&slice.library_path);
        let search_dir =
            slice_framework
                .parent()
                .ok_or_else(|| CliError::Orchestration {
                    detail: format!(
                        "the selected slice of binary target {identity} carries no framework                          directory"
                    ),
                })?;
        let name = slice_framework
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .ok_or_else(|| CliError::Orchestration {
                detail: format!(
                    "the selected slice of binary target {identity} names no framework bundle"
                ),
            })?
            .to_owned();
        let rel = search_dir
            .strip_prefix(root)
            .map_err(|_| CliError::Orchestration {
                detail: format!(
                    "the selected slice of binary target {identity} lies outside the project root"
                ),
            })?
            .to_string_lossy()
            .replace('\\', "/");
        frameworks.insert(
            identity,
            BinaryFramework {
                name,
                search_path: rel,
            },
        );
    }
    Ok(frameworks)
}

/// Wires every resolved binary framework into its consumers' compile and
/// link settings: each target whose transitive dependency closure holds
/// a binary target gets the selected slice directory on
/// `FRAMEWORK_SEARCH_PATHS` (`-F` for swiftc/clang) and the typed
/// `-framework <name>` pair on `OTHER_LDFLAGS` (the link lane reads it).
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the dependency closure
/// is malformed (a dependency cycle).
pub(crate) fn wire_binary_frameworks(
    targets: &mut [Target],
    frameworks: &BTreeMap<String, BinaryFramework>,
) -> CliResult<()> {
    if frameworks.is_empty() {
        return Ok(());
    }
    let edges = hbr_model::declared_edges(targets);
    let names: Vec<String> = targets.iter().map(|target| target.name.clone()).collect();
    for name in names {
        let closure = hbr_model::select_closure(&name, &edges)
            .map_err(|error| orchestration(&error.diagnostic()))?;
        let mut selected: Vec<&BinaryFramework> = closure
            .selected
            .iter()
            .filter(|dep| *dep != &name)
            .filter_map(|dep| frameworks.get(dep))
            .collect();
        if selected.is_empty() {
            continue;
        }
        selected.sort_by(|left, right| left.name.cmp(&right.name));
        selected.dedup();
        let Some(target) = targets.iter_mut().find(|target| target.name == name) else {
            continue;
        };
        for framework in selected {
            let search = target
                .settings
                .entry("FRAMEWORK_SEARCH_PATHS".to_owned())
                .or_default();
            if !search
                .split_whitespace()
                .any(|entry| entry == framework.search_path)
            {
                if !search.is_empty() {
                    search.push(' ');
                }
                search.push_str(&framework.search_path);
            }
            let ldflags = target
                .settings
                .entry("OTHER_LDFLAGS".to_owned())
                .or_default();
            let present = ldflags
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| pair == ["-framework", framework.name.as_str()]);
            if !present {
                if !ldflags.is_empty() {
                    ldflags.push(' ');
                }
                ldflags.push_str("-framework ");
                ldflags.push_str(&framework.name);
            }
        }
    }
    Ok(())
}

/// Walks the target directory and returns the repo-relative compilable
/// sources, pruning the target's declared `exclude:` entries (the
/// declaration-relative paths normalized against the target directory).
///
/// Directory links resolving inside `root` are followed: `SwiftPM`
/// collects a target's sources across in-package links too (the
/// xctest-dynamic-overlay `Symbolic Links` layout shares
/// `IssueReportingPackageSupport/_Test.swift` with its consumers), while a
/// link escaping the package root fails closed on the walk's symlink
/// policy instead of silently dropping the sources behind it.
pub(crate) fn materialize_target_sources(
    root: &Path,
    target_dir: &str,
    declared_sources: &[String],
    exclude_entries: &[String],
) -> CliResult<Vec<String>> {
    let dir = root.join(target_dir);
    if !dir.is_dir() {
        return Err(CliError::Orchestration {
            detail: format!("target path {target_dir:?} does not exist"),
        });
    }
    let excluded: BTreeSet<String> = exclude_entries
        .iter()
        .map(|entry| join_rel(target_dir, entry))
        .collect();
    let declared: BTreeSet<String> = declared_sources
        .iter()
        .map(|entry| join_rel(target_dir, entry))
        .collect();
    let options = WalkOptions {
        symlinks: SymlinkPolicy::FollowWithin(root.to_path_buf()),
        ..WalkOptions::default()
    };
    let mut sources = Vec::new();
    for token in
        walk_sorted_with(&dir, &options).map_err(|error| orchestration(&error.diagnostic()))?
    {
        let path = dir.join(token.as_path());
        if !path.is_file() {
            continue;
        }
        let relative = join_rel(target_dir, token.as_str());
        if excluded
            .iter()
            .any(|entry| relative == *entry || relative.starts_with(&format!("{entry}/")))
        {
            continue;
        }
        // A `.docc` documentation bundle is opaque and ignored by SwiftPM
        // (`FileRuleDescription.docc`): its snippets are documentation, not
        // target sources.
        if Path::new(token.as_str()).components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .and_then(|name| Path::new(name).extension())
                .is_some_and(|extension| extension == "docc")
        }) {
            continue;
        }
        if !declared.is_empty()
            && !declared
                .iter()
                .any(|entry| relative == *entry || relative.starts_with(&format!("{entry}/")))
        {
            continue;
        }
        let is_source = Path::new(token.as_str())
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension));
        if is_source {
            // Repo-relative: the compile actions digest under the root.
            sources.push(relative);
        }
    }
    Ok(sources)
}

/// Joins two repo-relative path fragments with `/`.
pub(crate) fn join_rel(base: &str, relative: &str) -> String {
    if relative.starts_with('/') {
        return relative.trim_end_matches('/').to_owned();
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(relative.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(last) if *last != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Maps a foreign diagnostic into the orchestration error (`HBR-0902`),
/// keeping the original message as the detail.
pub(crate) fn orchestration(diagnostic: &Diagnostic) -> CliError {
    CliError::Orchestration {
        detail: diagnostic.message().to_owned(),
    }
}

/// Resolves `SwiftPM` dependency versions and writes `Package.resolved`
/// (HM-51 scope: "hobereau resolve [--update pkg]"): the root
/// `Package.swift` loads through the declarative parse (the dump
/// fallback stays available), the solve runs through the §5.4 seam with
/// `<root>/.hobereau/mirrors.json` applied to every fetch URL, and the
/// v3 file writes atomically with the `computeResolvedFileOriginHash`
/// origin hash. A valid pin is reused unless `--update` names its
/// identity; `--offline` consumes the recorded pins with zero network.
///
/// # Errors
///
/// [`CliError::Orchestration`] when the manifest is unreadable, the
/// solve fails (an unsatisfiable graph carries `HBR-0523`), or the
/// resolved file cannot be written.
pub fn resolve(
    pipeline: &Pipeline,
    update: &[String],
    offline: bool,
) -> CliResult<serde_json::Value> {
    let root = pipeline.root.as_path();
    let manifest_text = std::fs::read_to_string(root.join("Package.swift")).map_err(|error| {
        CliError::Orchestration {
            detail: format!("Package.swift is unreadable: {error}"),
        }
    })?;
    let manifest = load_package_manifest(root, &pipeline.env, &pipeline.driver)?;
    let mirrors_path = root.join(".hobereau").join("mirrors.json");
    let mirrors = if mirrors_path.is_file() {
        let text =
            std::fs::read_to_string(&mirrors_path).map_err(|error| CliError::Orchestration {
                detail: format!("mirrors.json is unreadable: {error}"),
            })?;
        MirrorsConfig::parse(&text).map_err(|error| orchestration(&error.diagnostic()))?
    } else {
        MirrorsConfig::default()
    };
    let pins = load_resolved(root)?;
    let options = ResolveOptions {
        mirrors: &mirrors,
        offline,
        pins: pins.as_ref(),
        update,
    };
    let plan = resolve_package_graph(
        &DriverBridge(Arc::clone(&pipeline.driver)),
        &pipeline.env,
        root,
        &manifest,
        &options,
    )
    .map_err(|error| orchestration(&error.diagnostic()))?;
    // The origin-hash preimage: the root manifest text, then the root
    // dependency locations (the recipe `Package.resolved` readers check).
    let locations: Vec<String> = manifest
        .dependencies
        .iter()
        .filter_map(|dependency| dependency.url.clone())
        .collect();
    let location_refs: Vec<&str> = locations.iter().map(String::as_str).collect();
    let resolved =
        PackageResolved::from_resolution(&plan, &[manifest_text.as_str()], &location_refs)
            .map_err(|error| orchestration(&error.diagnostic()))?;
    let bytes = resolved
        .to_json_v3()
        .map_err(|error| orchestration(&error.diagnostic()))?;
    let resolved_path = root.join("Package.resolved");
    write_atomic(&resolved_path, bytes.as_bytes()).map_err(|error| CliError::Orchestration {
        detail: format!(
            "Package.resolved is unwritable: {}",
            error.diagnostic().message()
        ),
    })?;
    let selections: Vec<serde_json::Value> = plan
        .selections
        .iter()
        .map(|(identity, selection)| {
            serde_json::json!({
                "identity": identity,
                "version": selection.version.as_ref().map(ToString::to_string),
                "branch": selection.branch,
                "revision": selection.revision,
                "location": selection.location,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "command": "resolve",
        "offline": offline,
        "updated": update,
        "wrote": "Package.resolved",
        "resolved": selections,
        "paths": plan.paths,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_contract_maps_developer_dir() {
        let raw = BTreeMap::from([
            ("HBR_DEVELOPER_DIR".to_owned(), "/fake/dev".to_owned()),
            ("HOME".to_owned(), "/home/z".to_owned()),
        ]);
        let env = effective_env(&raw);
        assert_eq!(
            env.get("DEVELOPER_DIR").map(String::as_str),
            Some("/fake/dev")
        );
        assert_eq!(
            env.get("HBR_DEVELOPER_DIR").map(String::as_str),
            Some("/fake/dev")
        );
        assert_eq!(env.get("HOME").map(String::as_str), Some("/home/z"));
    }

    #[test]
    fn empty_developer_dir_env_is_ignored() {
        let raw = BTreeMap::from([("HBR_DEVELOPER_DIR".to_owned(), "  ".to_owned())]);
        let env = effective_env(&raw);
        assert!(!env.contains_key("DEVELOPER_DIR"));
    }

    #[test]
    fn join_rel_trims_trailing_slashes() {
        assert_eq!(
            join_rel("Sources/App/", "Assets/a.txt"),
            "Sources/App/Assets/a.txt"
        );
    }

    #[test]
    fn materialize_target_sources_honors_exclude_and_declared_sources() {
        let root =
            std::env::temp_dir().join(format!("hbr-cli-hm55-sources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for file in ["Lib/a.m", "Lib/b.m", "Lib/Sub/c.m"] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(path, "// source\n").expect("write");
        }
        let excluded =
            materialize_target_sources(&root, "Lib", &[], &["b.m".to_owned()]).expect("walk");
        let mut expected = vec!["Lib/a.m".to_owned(), "Lib/Sub/c.m".to_owned()];
        expected.sort();
        assert_eq!(excluded, expected);
        let declared =
            materialize_target_sources(&root, "Lib", &["Sub".to_owned()], &["Sub/c.m".to_owned()])
                .expect("walk");
        assert!(
            declared.is_empty(),
            "the exclude prunes the declared source: {declared:?}"
        );
        let only_sub =
            materialize_target_sources(&root, "Lib", &["Sub".to_owned()], &[]).expect("walk");
        assert_eq!(only_sub, vec!["Lib/Sub/c.m".to_owned()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn materialize_target_sources_follows_in_package_directory_links() {
        let root = std::env::temp_dir().join(format!(
            "hbr-cli-hm55-linked-sources-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let linked = root.join("Sources/Shared");
        std::fs::create_dir_all(&linked).expect("shared dir");
        std::fs::write(linked.join("_Test.swift"), "package struct _Test {}\n").expect("source");
        let links = root.join("Sources/Lib/Symbolic Links");
        std::fs::create_dir_all(&links).expect("link dir");
        std::os::unix::fs::symlink("../../Shared", links.join("Shared")).expect("link");
        let sources = materialize_target_sources(&root, "Sources/Lib", &[], &[]).expect("walk");
        assert_eq!(
            sources,
            vec!["Sources/Lib/Symbolic Links/Shared/_Test.swift".to_owned()],
            "the in-package link's sources join the target"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn materialize_target_sources_refuses_an_out_of_package_directory_link() {
        let root = std::env::temp_dir().join(format!(
            "hbr-cli-hm55-escape-sources-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        std::fs::write(outside.join("Evil.swift"), "// outside\n").expect("source");
        let lib = root.join("pkg/Sources/Lib");
        std::fs::create_dir_all(&lib).expect("lib dir");
        std::os::unix::fs::symlink(&outside, lib.join("Linked")).expect("link");
        let error = materialize_target_sources(&root.join("pkg"), "Sources/Lib", &[], &[])
            .expect_err("the escaping link refuses");
        let detail = error.diagnostic().message().to_owned();
        assert!(
            detail.contains("symlink") && detail.contains("resolves outside the root"),
            "the refusal names the escaping link: {detail}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn synthesized_module_map_written_when_missing() {
        let root = std::env::temp_dir().join(format!("hbr-cli-hm55-modmap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let include = root.join("Kit/include");
        std::fs::create_dir_all(&include).expect("include dir");
        std::fs::write(include.join("Kit.h"), "int kit(void);\n").expect("header");
        let manifest = hbr_swiftpm::parse_manifest(
            "// swift-tools-version:5.9\nlet package = Package(name: \"P\", targets: [.target(name: \"Kit\")])\n",
        )
        .expect("manifest");
        let mut target = hbr_swiftpm::lower_package(&manifest, None)
            .expect("lowers")
            .remove(0);
        target.sources = vec!["Kit/a.c".to_owned()];
        ensure_synthesized_module_map(&root, "Kit", &target).expect("module map");
        let map = std::fs::read_to_string(include.join("module.modulemap")).expect("map");
        assert!(
            map.contains("module Kit {"),
            "the map names the module: {map}"
        );
        assert!(
            map.contains("umbrella header \"./Kit.h\"") || map.contains("umbrella \".\""),
            "the header/dir path is map-relative: {map}"
        );
        // An author's on-disk map is never overwritten.
        std::fs::write(include.join("module.modulemap"), "module Kit {}\n").expect("rewrite");
        ensure_synthesized_module_map(&root, "Kit", &target).expect("existing map");
        assert_eq!(
            std::fs::read_to_string(include.join("module.modulemap")).expect("map"),
            "module Kit {}\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn swift_objc_interface_wiring_writes_the_module_map_and_search_path() {
        let root =
            std::env::temp_dir().join(format!("hbr-cli-hm55-swift-iface-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["Sources/Sentry", "Sources/ObjCKit/include", "Sources/Pure"] {
            std::fs::create_dir_all(root.join(dir)).expect("fixture dir");
        }
        std::fs::write(
            root.join("Package.swift"),
            "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
             name: \"SentryLike\",\n    targets: [\n        .target(name: \"Sentry\"),\n        \
             .target(name: \"ObjCKit\", dependencies: [\"Sentry\"]),\n        \
             .target(name: \"Pure\")\n    ]\n)\n",
        )
        .expect("manifest");
        std::fs::write(root.join("Sources/Sentry/SentrySDK.swift"), "// swift\n").expect("source");
        std::fs::write(root.join("Sources/ObjCKit/Kit.m"), "@import Sentry;\n").expect("source");
        std::fs::write(
            root.join("Sources/ObjCKit/include/Kit.h"),
            "void kit(void);\n",
        )
        .expect("header");
        std::fs::write(root.join("Sources/Pure/Pure.swift"), "// swift\n").expect("source");
        let env = BTreeMap::new();
        let driver = std::sync::Arc::new(hbr_fixtures::FakeDriver::new(Vec::new()))
            as std::sync::Arc<dyn ToolDriver>;
        let loaded = load_project(&root, &env, &driver).expect("the package loads");
        let settings_of = |name: &str| -> BTreeMap<String, String> {
            loaded
                .targets
                .iter()
                .find(|target| target.name == name)
                .unwrap_or_else(|| panic!("target {name} is loaded"))
                .settings
                .clone()
        };
        let sentry = settings_of("Sentry");
        assert_eq!(
            sentry
                .get("SWIFT_OBJC_INTERFACE_HEADER_NAME")
                .map(String::as_str),
            Some("Sentry-Swift.h"),
            "the consumed Swift target emits its ObjC interface header"
        );
        let map = std::fs::read_to_string(root.join("build/Sentry/module.modulemap"))
            .expect("the Swift target's module map is written");
        assert!(
            map.contains("module Sentry {") && map.contains("header \"Sentry-Swift.h\""),
            "the map names the module and its map-relative generated header: {map}"
        );
        let kit = settings_of("ObjCKit");
        let search = kit.get("HEADER_SEARCH_PATHS").cloned().unwrap_or_default();
        assert!(
            search
                .split_whitespace()
                .any(|entry| entry == "build/Sentry"),
            "the ObjC consumer searches the Swift module's build dir: {search:?}"
        );
        assert_eq!(
            settings_of("Pure").get("SWIFT_OBJC_INTERFACE_HEADER_NAME"),
            None,
            "a Swift target no C-family target consumes emits no ObjC interface"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn materialize_target_sources_excludes_docc_bundle_contents() {
        let root =
            std::env::temp_dir().join(format!("hbr-cli-hm55-docc-sources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for file in [
            "Lib/Lib.swift",
            "Lib/Documentation.docc/Resources/Formatter.step10.swift",
            "Lib/Documentation.docc/Resources/step.tutorial",
        ] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(path, "// source\n").expect("write");
        }
        let sources = materialize_target_sources(&root, "Lib", &[], &[]).expect("walk");
        assert_eq!(
            sources,
            vec!["Lib/Lib.swift".to_owned()],
            "a .docc bundle contributes no compile sources: {sources:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn join_rel_normalizes_parent_segments() {
        assert_eq!(
            join_rel("Sources/SentryTestUtilsObjC", "../../Tests/Fixtures"),
            "Tests/Fixtures"
        );
        assert_eq!(
            join_rel("Sources/App", "Private/Headers"),
            "Sources/App/Private/Headers"
        );
        assert_eq!(
            join_rel("Sources/App", "../../escape"),
            "escape",
            "parent segments normalize back to the package root"
        );
        assert_eq!(
            join_rel("Sources/App", "../../../escape"),
            "../escape",
            "an escaping join keeps the .. rather than silently clamping"
        );
    }
}
