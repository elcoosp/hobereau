//! External `SwiftPM` package dependencies (HM-55 corpus lane): the fetch
//! lane consumed by the CLI. Every pinned remote dependency of the root
//! package, and every transitively pinned package the root manifest does
//! not declare (`Package.resolved` lists the whole resolved graph),
//! resolves and verifies its checkout under
//! `<root>/.hobereau/deps/<identity>` through [`resolve_checkouts`] and
//! [`resolve_transitive_checkouts`], its package loads through the
//! manifest/dump path and lowers into repo-relative targets, and the
//! product edges resolve to the provider targets — so the dependency
//! modules compile before their dependents and the module search paths
//! reach the dependents' compile argv (the corpus failure `no such module
//! 'DequeModule'`: the root's targets imported a module only the unbuilt
//! dependency package carried; the transitive failure
//! `target "MacroTesting" depends on product "InlineSnapshotTesting"`:
//! the provider lived in a transitively pinned package the root manifest
//! never named).
//!
//! Fail-closed rules: a remote dependency without a usable pin refuses
//! before any subprocess (HM-22 A2, through the fetch lane); a dependency
//! that fails to load, lower or materialize is the typed orchestration
//! failure; two loaded targets sharing a name, or a product no resolved
//! package provides, are refused rather than silently merged or dropped.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_model::{Dependency, DependencyKind, Target};
use hbr_swiftpm::{
    CheckoutLedger, PackageManifest, PackageResolved, ResolvedDependency, TargetDecl, TargetKind,
    lower_package, resolve_checkouts, resolve_transitive_checkouts,
};

use crate::error::{CliError, CliResult};
use crate::project::{
    BinaryFramework, DriverBridge, ensure_synthesized_module_map, join_rel, load_package_manifest,
    materialize_target_sources, orchestration, resolve_package_binary_frameworks,
};

/// The repo-relative directory the resolved checkouts live under.
pub(crate) const DEPS_DIR: &str = ".hobereau/deps";

/// The external dependency targets merged into the loaded project.
pub(crate) struct ExternalDependencies {
    /// The reachable dependency targets (sources, resources and settings
    /// already repo-relative and materialized from the checkout).
    pub targets: Vec<Target>,
    /// Repo-relative target directory per dependency target name (the
    /// include-directory pass reads it like a root target's path).
    pub paths: BTreeMap<String, String>,
    /// Product name -> provider target names across the pinned packages.
    pub products: BTreeMap<String, Vec<String>>,
    /// The loaded packages' prebuilt binary frameworks, keyed by binary
    /// target name (the selected macOS arm64 slice).
    pub frameworks: BTreeMap<String, BinaryFramework>,
}

impl ExternalDependencies {
    fn empty() -> Self {
        Self {
            targets: Vec::new(),
            paths: BTreeMap::new(),
            products: BTreeMap::new(),
            frameworks: BTreeMap::new(),
        }
    }
}

/// One loaded dependency package: its lowered targets (each with its
/// repo-relative target directory), its declared products and its
/// resolved binary-target framework slices.
struct DependencyPackage {
    targets: BTreeMap<String, (Target, String)>,
    products: BTreeMap<String, Vec<String>>,
    frameworks: BTreeMap<String, BinaryFramework>,
}

/// Resolves every pinned remote dependency of `package` and every
/// transitively pinned package of `resolved` through the fetch lane,
/// loads each dependency package's manifest through the declarative/dump
/// path, lowers its targets and selects the closure the root targets'
/// product dependencies reach — so unrelated dependency targets (tests,
/// benchmarks, unused libraries) stay unbuilt.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) for a fetch/lowering failure,
/// a dependency target colliding with a root target, a dependency edge
/// naming no loaded target, or a product no resolved package provides.
pub(crate) fn load_external_dependencies(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    package: &PackageManifest,
    resolved: Option<&PackageResolved>,
    root_targets: &[Target],
) -> CliResult<ExternalDependencies> {
    if !package
        .dependencies
        .iter()
        .any(|dependency| dependency.url.is_some() || dependency.path.is_some())
    {
        return Ok(ExternalDependencies::empty());
    }
    let empty_pins = PackageResolved::default();
    let pins = resolved.unwrap_or(&empty_pins);
    let repos_root = root.join(DEPS_DIR);
    let mut ledger = CheckoutLedger::new();
    let resolution = resolve_checkouts(
        &DriverBridge(Arc::clone(driver)),
        root,
        raw_env,
        package,
        pins,
        &repos_root,
        &mut ledger,
    )
    .map_err(|error| orchestration(&error.diagnostic()))?;
    // The transitively pinned packages load through the same gate: the
    // root manifest names only its direct dependencies, while
    // `Package.resolved` pins the whole resolved graph.
    let transitive = resolve_transitive_checkouts(
        &DriverBridge(Arc::clone(driver)),
        root,
        raw_env,
        package,
        pins,
        &repos_root,
        &mut ledger,
    )
    .map_err(|error| orchestration(&error.diagnostic()))?;
    let dependencies: Vec<ResolvedDependency> = resolution
        .dependencies
        .into_iter()
        .chain(transitive.dependencies)
        .collect();

    let root_names: BTreeSet<&str> = root_targets
        .iter()
        .map(|target| target.name.as_str())
        .collect();
    let mut packages: BTreeMap<String, DependencyPackage> = BTreeMap::new();
    let mut seen_targets: BTreeMap<String, String> = BTreeMap::new();
    for dependency in &dependencies {
        let (identity, package) = load_dependency_package(
            root,
            raw_env,
            driver,
            pins,
            dependency,
            &root_names,
            &mut seen_targets,
        )?;
        packages.insert(identity, package);
    }

    // The product providers: a product name resolves to its targets. Two
    // packages advertising the same product name is ambiguous without the
    // package qualifier the lowered edges do not carry — fail closed.
    let mut product_owner: BTreeMap<String, String> = BTreeMap::new();
    let mut products: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (identity, package) in &packages {
        for (product, targets) in &package.products {
            if let Some(owner) = product_owner.get(product)
                && owner != identity
            {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "product {product:?} is provided by more than one resolved package \
                         ({owner} and {identity})"
                    ),
                });
            }
            product_owner.insert(product.clone(), identity.clone());
            products.insert(product.clone(), targets.clone());
        }
    }

    // The reachable closure: the root targets' product dependencies seed
    // the walk, then every dependency target's own edges.
    let mut selected: BTreeSet<(String, String)> = BTreeSet::new();
    let mut queue: VecDeque<(String, String)> = VecDeque::new();
    for target in root_targets {
        for dependency in &target.deps {
            if !matches!(
                dependency.kind,
                DependencyKind::Product | DependencyKind::Package
            ) {
                continue;
            }
            if let Some(providers) = products.get(&dependency.name) {
                for provider in provider_targets(providers, &packages) {
                    queue.push_back(provider);
                }
            }
        }
    }
    while let Some((identity, name)) = queue.pop_front() {
        if !selected.insert((identity.clone(), name.clone())) {
            continue;
        }
        let Some(package) = packages.get(&identity) else {
            return Err(CliError::Orchestration {
                detail: format!("dependency package {identity} is not loaded"),
            });
        };
        let Some((target, _)) = package.targets.get(&name) else {
            return Err(CliError::Orchestration {
                detail: format!("dependency target {name:?} is not declared by {identity}"),
            });
        };
        for dependency in &target.deps {
            match dependency.kind {
                DependencyKind::Target => {
                    if package.targets.contains_key(&dependency.name) {
                        queue.push_back((identity.clone(), dependency.name.clone()));
                    } else {
                        return Err(CliError::Orchestration {
                            detail: format!(
                                "dependency target {name:?} depends on target {:?}, which \
                                 {identity} does not declare",
                                dependency.name
                            ),
                        });
                    }
                }
                DependencyKind::Product => {
                    let Some(providers) = products.get(&dependency.name) else {
                        return Err(CliError::Orchestration {
                            detail: format!(
                                "target {name:?} depends on product {:?}, which no resolved \
                                 package provides",
                                dependency.name
                            ),
                        });
                    };
                    for provider in provider_targets(providers, &packages) {
                        queue.push_back(provider);
                    }
                }
                _ => {}
            }
        }
    }

    let mut targets = Vec::with_capacity(selected.len());
    let mut paths = BTreeMap::new();
    let mut frameworks = BTreeMap::new();
    for (identity, name) in selected {
        let Some(package) = packages.get(&identity) else {
            continue;
        };
        let Some((target, dir)) = package.targets.get(&name) else {
            continue;
        };
        paths.insert(name.clone(), dir.clone());
        if let Some(framework) = package.frameworks.get(&name) {
            frameworks.insert(name.clone(), framework.clone());
        }
        targets.push(target.clone());
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ExternalDependencies {
        targets,
        paths,
        products,
        frameworks,
    })
}

/// Loads one resolved dependency package (pinned checkout or local path),
/// lowers its targets, materializes them repo-relative and records target
/// collisions against the root package and earlier dependencies.
fn load_dependency_package(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    pins: &PackageResolved,
    dependency: &ResolvedDependency,
    root_names: &BTreeSet<&str>,
    seen_targets: &mut BTreeMap<String, String>,
) -> CliResult<(String, DependencyPackage)> {
    let (identity, checkout_root, rel) = match dependency {
        ResolvedDependency::Pinned {
            identity, checkout, ..
        } => {
            let rel = format!("{DEPS_DIR}/{identity}");
            let checkout_root = root.join(&rel);
            if checkout != &checkout_root {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "the fetch lane checked {identity} out at {} instead of its \
                         .hobereau/deps slot",
                        checkout.display()
                    ),
                });
            }
            (identity.clone(), checkout_root, rel)
        }
        // A local path dependency (`.package(path:)`) loads from its
        // checkout inside the package root: the materialized paths stay
        // repo-relative (no absolute path is ever keyed).
        ResolvedDependency::Local { identity, path } => {
            let declared = Path::new(path);
            let absolute = if declared.is_absolute() {
                declared.to_path_buf()
            } else {
                root.join(declared)
            };
            let canonical_root = root
                .canonicalize()
                .map_err(|error| CliError::Orchestration {
                    detail: format!("the package root is unresolvable: {error}"),
                })?;
            let canonical_dep =
                absolute
                    .canonicalize()
                    .map_err(|error| CliError::Orchestration {
                        detail: format!(
                            "the local dependency {identity} at {path:?} is unresolvable: {error}"
                        ),
                    })?;
            let rel = canonical_dep
                .strip_prefix(&canonical_root)
                .map_err(|_| CliError::Orchestration {
                    detail: format!(
                        "the local dependency {identity} at {path:?} escapes the package root"
                    ),
                })?
                .to_string_lossy()
                .into_owned();
            (identity.clone(), canonical_dep, rel)
        }
    };
    let dep_package = load_package_manifest(&checkout_root, raw_env, driver)?;
    let target_dirs = target_paths(&dep_package);
    let target_excludes: BTreeMap<String, Vec<String>> = dep_package
        .targets
        .iter()
        .map(|decl| (decl.name.clone(), decl.exclude.clone()))
        .collect();
    let target_sources: BTreeMap<String, Vec<String>> = dep_package
        .targets
        .iter()
        .map(|decl| (decl.name.clone(), decl.sources.clone()))
        .collect();
    let lowered = lower_package(&dep_package, Some(pins))
        .map_err(|error| orchestration(&error.diagnostic()))?;
    let frameworks = if dep_package
        .targets
        .iter()
        .any(|decl| matches!(decl.kind, TargetKind::Binary { .. }))
    {
        resolve_package_binary_frameworks(
            root,
            &checkout_root,
            raw_env,
            driver,
            &dep_package,
            &root.join(".hobereau"),
        )?
    } else {
        BTreeMap::new()
    };
    let mut targets = BTreeMap::new();
    for mut target in lowered {
        let Some(target_dir) = target_dirs.get(&target.name) else {
            return Err(CliError::Orchestration {
                detail: format!(
                    "dependency target {} in {rel} has no source path",
                    target.name
                ),
            });
        };
        if root_names.contains(target.name.as_str()) {
            return Err(CliError::Orchestration {
                detail: format!(
                    "target {:?} is declared twice (in . and {rel})",
                    target.name
                ),
            });
        }
        if let Some(other) = seen_targets.insert(target.name.clone(), rel.clone()) {
            return Err(CliError::Orchestration {
                detail: format!(
                    "target {:?} is declared twice (in {other} and {rel})",
                    target.name
                ),
            });
        }
        let binary = dep_package
            .targets
            .iter()
            .find(|decl| decl.name == target.name)
            .is_some_and(|decl| matches!(decl.kind, TargetKind::Binary { .. }));
        if binary {
            // A binary target carries no source tree: its artifact rode
            // the HM-50 checksum lane above, so the source walk is
            // skipped and the target keeps its package identity only.
            target
                .settings
                .insert("SWIFT_PACKAGE_IDENTITY".to_owned(), identity.clone());
            target
                .settings
                .insert("SWIFT_PACKAGE_NAME".to_owned(), dep_package.name.clone());
            target.settings.insert(
                "PRODUCT_MODULE_NAME".to_owned(),
                hbr_model::swift_module_name(&target.name),
            );
            targets.insert(target.name.clone(), (target, format!("{rel}/{target_dir}")));
            continue;
        }
        materialize_target(
            root,
            &checkout_root,
            &rel,
            &dep_package.name,
            target_dir,
            (
                target_sources
                    .get(&target.name)
                    .map_or(&[][..], Vec::as_slice),
                target_excludes
                    .get(&target.name)
                    .map_or(&[][..], Vec::as_slice),
            ),
            &mut target,
        )?;
        target
            .settings
            .insert("SWIFT_PACKAGE_IDENTITY".to_owned(), identity.clone());
        targets.insert(target.name.clone(), (target, format!("{rel}/{target_dir}")));
    }
    let products = dep_package
        .products
        .iter()
        .map(|product| (product.name.clone(), product.targets.clone()))
        .collect();
    Ok((
        identity,
        DependencyPackage {
            targets,
            products,
            frameworks,
        },
    ))
}

/// Resolves one product's provider list to `(identity, target)` pairs: a
/// same-named target is looked up in each pinned package that carries it.
fn provider_targets(
    providers: &[String],
    packages: &BTreeMap<String, DependencyPackage>,
) -> Vec<(String, String)> {
    let mut resolved = Vec::new();
    for provider in providers {
        for (identity, package) in packages {
            if package.targets.contains_key(provider) {
                resolved.push((identity.clone(), provider.clone()));
            }
        }
    }
    resolved
}

/// Replaces every `Product` dependency of `targets` with `Target` edges to
/// the product's provider targets: the ordering, the module search path
/// closure and the link closure all read the declared target edges.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when a product dependency
/// names no provider.
pub(crate) fn rewrite_product_deps(
    targets: &mut [Target],
    products: &BTreeMap<String, Vec<String>>,
) -> CliResult<()> {
    for target in targets {
        let mut rewritten = Vec::with_capacity(target.deps.len());
        for dependency in std::mem::take(&mut target.deps) {
            if !matches!(
                dependency.kind,
                DependencyKind::Product | DependencyKind::Package
            ) {
                rewritten.push(dependency);
                continue;
            }
            let Some(providers) = products.get(&dependency.name) else {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "target {:?} depends on product {:?}, which no resolved package \
                         provides",
                        target.name, dependency.name
                    ),
                });
            };
            for provider in providers {
                rewritten.push(Dependency::target(provider.clone()));
            }
        }
        rewritten.sort();
        rewritten.dedup();
        target.deps = rewritten;
    }
    Ok(())
}

/// One declared target's path (the `SwiftPM` defaults: `Sources/<name>`,
/// `Tests/<name>` for a test target, `Plugins/<name>` for a plugin
/// target).
pub(crate) fn default_target_path(decl: &TargetDecl) -> String {
    decl.path.clone().unwrap_or_else(|| {
        if matches!(decl.kind, TargetKind::Test) {
            format!("Tests/{}", decl.name)
        } else if matches!(decl.kind, TargetKind::Plugin { .. }) {
            format!("Plugins/{}", decl.name)
        } else {
            format!("Sources/{}", decl.name)
        }
    })
}

/// The declared target paths of one package.
fn target_paths(package: &PackageManifest) -> BTreeMap<String, String> {
    package
        .targets
        .iter()
        .map(|decl| (decl.name.clone(), default_target_path(decl)))
        .collect()
}

/// Materializes one lowered dependency target from its checkout: the
/// sources, resources and header search paths turn repo-relative (the
/// checkout prefix) and the package identity rides the target settings.
fn materialize_target(
    root: &Path,
    checkout_root: &Path,
    rel: &str,
    package_name: &str,
    target_dir: &str,
    filters: (&[String], &[String]),
    target: &mut Target,
) -> CliResult<()> {
    target.sources = materialize_target_sources(checkout_root, target_dir, filters.0, filters.1)?
        .into_iter()
        .map(|source| format!("{rel}/{source}"))
        .collect();
    target
        .settings
        .insert("SWIFT_PACKAGE_NAME".to_owned(), package_name.to_owned());
    target.settings.insert(
        "PRODUCT_MODULE_NAME".to_owned(),
        hbr_model::swift_module_name(&target.name),
    );
    if let Some(search_paths) = target.settings.get("HEADER_SEARCH_PATHS").cloned() {
        let joined = search_paths
            .split_whitespace()
            .map(|entry| format!("{rel}/{}", join_rel(target_dir, entry)))
            .collect::<Vec<_>>()
            .join(" ");
        target
            .settings
            .insert("HEADER_SEARCH_PATHS".to_owned(), joined);
    }
    target.resources = target
        .resources
        .iter()
        .map(|resource| format!("{rel}/{}", join_rel(target_dir, resource)))
        .collect();
    ensure_synthesized_module_map(checkout_root, target_dir, target)?;
    for resource in &target.resources {
        if !root.join(resource).exists() {
            return Err(CliError::Orchestration {
                detail: format!("resource {resource:?} does not exist under the target"),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::target_paths;
    use hbr_swiftpm::parse_manifest;

    #[test]
    fn plugin_targets_default_to_the_plugins_directory() {
        let manifest = parse_manifest(
            "// swift-tools-version:5.9\nlet package = Package(name: \"P\", targets: [\n    \
             .plugin(name: \"MyPlugin\", capability: .buildTool),\n    .target(name: \"Lib\"),\n])\n",
        )
        .expect("the manifest parses");
        let paths = target_paths(&manifest);
        assert_eq!(paths["MyPlugin"], "Plugins/MyPlugin");
        assert_eq!(paths["Lib"], "Sources/Lib");
    }
}
