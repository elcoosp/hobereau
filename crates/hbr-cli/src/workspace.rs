//! The multi-project workspace (HM-55 A3): `--workspace PATH` selects a
//! workspace root whose build loads every `Package.swift` under it (the
//! deterministic sorted walk — the workspace may be a bare container of
//! packages or a package with local path dependencies of its own). The
//! declared `.package(path:)` edges bind the workspace together: every
//! local path dependency must resolve to a discovered project. The merged
//! target graph resolves `Product` edges across projects and orders the
//! build so a dependency's targets settle before their dependents (the
//! scheduler runs the declared edges, not insertion order).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_model::{DependencyKind, Target};

use crate::error::{CliError, CliResult};
use crate::project::{LoadedProject, effective_env, load_package_manifest, load_project};

/// One workspace target in the report: its name, the project (relative
/// directory) that lowered it and the canonical product.
#[derive(Debug)]
pub struct WorkspaceTarget {
    /// The target name (unique across the workspace).
    pub name: String,
    /// The project's root-relative directory (`""` is the workspace root
    /// itself).
    pub project: String,
    /// The canonical product (`Application`, `StaticLib`, …).
    pub product: String,
}

/// The workspace summary the build report carries: the loaded projects,
/// the merged targets and the dependency-first build order.
#[derive(Debug)]
pub struct WorkspaceSummary {
    /// The projects' root-relative directories, sorted (the root's own
    /// package, when the root carries one, sorts first as `""`).
    pub projects: Vec<String>,
    /// The workspace targets, sorted by name.
    pub targets: Vec<WorkspaceTarget>,
    /// The target names in dependency-first build order (dependencies
    /// before dependents; deterministic, sorted ties).
    pub order: Vec<String>,
}

/// The loaded workspace: the merged target list (sub-project sources
/// prefixed with their project directory, everything build-root-relative),
/// the resolved cross-project edges (`target -> dep target names`) and the
/// summary.
pub struct LoadedWorkspace {
    /// The workspace-wide project view: the sorted-first project's
    /// manifest drives the build-wide config (the `[link]` backend, the
    /// bundle identifier), the merged targets build together.
    pub loaded: LoadedProject,
    /// The resolved cross-project target edges, keyed by dependent name.
    pub edges: BTreeMap<String, Vec<String>>,
    /// The report summary.
    pub summary: WorkspaceSummary,
}

/// One loaded workspace project: its root-relative directory, the loaded
/// targets (sources not yet prefixed) and the parsed package manifest the
/// local-path edges read from.
struct WorkspaceProject {
    /// The root-relative directory (`""` is the workspace root).
    dir: String,
    /// The loaded project (paths relative to the project directory).
    loaded: LoadedProject,
    /// The `Package.swift` manifest (the local path dependencies).
    package: hbr_swiftpm::PackageManifest,
}

/// Loads the workspace rooted at `root`: the deterministic sorted walk
/// discovers every `Package.swift` under it, each discovered package
/// loads through the real importer seams, every declared local path
/// dependency must resolve to a discovered project, and the merged target
/// graph resolves the cross-project `Product` edges.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the root carries no
/// `Package.swift` at all, a package fails to load, a declared local path
/// dependency names no discovered project, two projects declare the same
/// target name, a `Product` edge names no loaded provider, or the resolved
/// target graph carries a cycle.
pub fn load_workspace(
    root: &Path,
    raw_env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<LoadedWorkspace> {
    let env = effective_env(raw_env);
    let dirs = discover_packages(root)?;
    let projects = load_projects(root, &dirs, &env, driver)?;
    verify_local_edges(&projects, &dirs)?;

    // The merged target list: sub-project sources, resources and headers
    // prefix with their project directory, so every path is
    // build-root-relative and the compile actions digest under the root.
    let mut targets: Vec<(String, Target)> = Vec::new();
    for project in &projects {
        for target in &project.loaded.targets {
            let mut merged = target.clone();
            if !project.dir.is_empty() {
                merged.sources = prefixed(&project.dir, &target.sources);
                merged.resources = prefixed(&project.dir, &target.resources);
                merged.headers = prefixed(&project.dir, &target.headers);
            }
            if let Some((first_dir, _)) = targets
                .iter()
                .find(|(_, existing)| existing.name == merged.name)
            {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "the workspace declares target {:?} twice (in {} and {})",
                        merged.name,
                        project_label(first_dir.as_str()),
                        project_label(project.dir.as_str())
                    ),
                });
            }
            targets.push((project.dir.clone(), merged));
        }
    }
    let edges = resolve_product_edges(&targets)?;
    let order = topological_order(&targets, &edges)?;
    let summary = WorkspaceSummary {
        projects: dirs.clone(),
        targets: targets
            .iter()
            .map(|(dir, target)| WorkspaceTarget {
                name: target.name.clone(),
                project: dir.clone(),
                product: target.product.as_str().to_owned(),
            })
            .collect(),
        order,
    };
    let manifest = projects[0].loaded.manifest.clone();
    let merged = LoadedProject {
        manifest,
        targets: targets.into_iter().map(|(_, target)| target).collect(),
        // The workspace merge is an unscoped whole-workspace load (HM-122
        // scope: the multi-package lazy path rides the same selector when
        // a milestone owns it — reported as the slice boundary).
        load_stats: None,
        project_settings: BTreeMap::new(),
    };
    Ok(LoadedWorkspace {
        loaded: merged,
        edges,
        summary,
    })
}

/// The discovery walk: every `Package.swift` under the root, sorted (A.6);
/// the project directory is the manifest's parent (`""` when the root
/// itself carries one).
fn discover_packages(root: &Path) -> CliResult<Vec<String>> {
    let mut dirs: Vec<String> = Vec::new();
    let tokens = hbr_fs::walk_sorted(root).map_err(|error| CliError::Orchestration {
        detail: error.diagnostic().message().to_owned(),
    })?;
    for token in &tokens {
        if token.as_str() == "Package.swift" {
            dirs.push(String::new());
        } else if token.as_str().ends_with("/Package.swift") {
            let dir = token
                .as_str()
                .strip_suffix("/Package.swift")
                .unwrap_or_default()
                .to_owned();
            dirs.push(dir);
        }
    }
    if dirs.is_empty() {
        return Err(CliError::Orchestration {
            detail: format!(
                "the workspace root carries no Package.swift (no project to build under {})",
                root.display()
            ),
        });
    }
    Ok(dirs)
}

/// Loads each discovered package through the real importer seams.
fn load_projects(
    root: &Path,
    dirs: &[String],
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<Vec<WorkspaceProject>> {
    let mut projects: Vec<WorkspaceProject> = Vec::with_capacity(dirs.len());
    for dir in dirs {
        let package_dir = root.join(dir);
        let loaded = load_project(&package_dir, env, driver)?;
        let package = load_package_manifest(&package_dir, env, driver)?;
        projects.push(WorkspaceProject {
            dir: dir.clone(),
            loaded,
            package,
        });
    }
    Ok(projects)
}

/// The connectivity check: every declared local path dependency resolves
/// to a discovered project (the declared graph binds the workspace).
fn verify_local_edges(projects: &[WorkspaceProject], dirs: &[String]) -> CliResult<()> {
    for project in projects {
        for dependency in &project.package.dependencies {
            let Some(path) = &dependency.path else {
                continue;
            };
            if dependency.url.is_some() {
                // A `.package(url:path:)` shape is not a local edge; the
                // pinned remote dependency owns it.
                continue;
            }
            let Some(dir) = normalize_rel(&project.dir, path) else {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "the local package dependency {path:?} of {} escapes the workspace root",
                        project_label(project.dir.as_str())
                    ),
                });
            };
            if !dirs.contains(&dir) {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "the local package dependency {path:?} of {} names no discovered \
                         workspace project (expected the package at {dir})",
                        project_label(project.dir.as_str())
                    ),
                });
            }
        }
    }
    Ok(())
}

/// The cross-project edges: a `Product` dependency resolves to the
/// provider target of another project (the local path closure exists to
/// satisfy it). Within-project `Target` edges keep the importer's
/// phase-1 semantics.
fn resolve_product_edges(targets: &[(String, Target)]) -> CliResult<BTreeMap<String, Vec<String>>> {
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (dir, target) in targets {
        for dependency in &target.deps {
            if dependency.kind != DependencyKind::Product {
                continue;
            }
            let provider = targets
                .iter()
                .find(|(other_dir, other)| other_dir != dir && other.name == dependency.name);
            match provider {
                Some((_, provider_target)) => {
                    edges
                        .entry(target.name.clone())
                        .or_default()
                        .push(provider_target.name.clone());
                }
                None => {
                    return Err(CliError::Orchestration {
                        detail: format!(
                            "target {:?} depends on product {:?}, which no loaded workspace \
                             project provides",
                            target.name, dependency.name
                        ),
                    });
                }
            }
        }
    }
    for deps in edges.values_mut() {
        deps.sort();
        deps.dedup();
    }
    Ok(edges)
}

/// The label a diagnostic names the project by: the relative directory,
/// or `.` for the workspace root itself (never an absolute path).
fn project_label(dir: &str) -> String {
    if dir.is_empty() {
        ".".to_owned()
    } else {
        dir.to_owned()
    }
}

/// Prefixes every path with the project directory (build-root-relative).
fn prefixed(dir: &str, paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            if dir.is_empty() {
                path.clone()
            } else {
                format!("{dir}/{path}")
            }
        })
        .collect()
}

/// Resolves `base`/`path` lexically (no filesystem I/O, deterministic):
/// `..` pops, `.` stays, popping past the root refuses (the escape). The
/// result is the workspace-relative directory.
fn normalize_rel(base: &str, path: &str) -> Option<String> {
    let mut stack: Vec<&str> = if base.is_empty() {
        Vec::new()
    } else {
        base.split('/').collect()
    };
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => stack.push(other),
        }
    }
    Some(stack.join("/"))
}

/// The dependency-first order over the resolved edges (Kahn's algorithm,
/// sorted ties): every target lists after its dependencies.
fn topological_order(
    targets: &[(String, Target)],
    edges: &BTreeMap<String, Vec<String>>,
) -> CliResult<Vec<String>> {
    let names: BTreeSet<String> = targets
        .iter()
        .map(|(_, target)| target.name.clone())
        .collect();
    let mut remaining: BTreeMap<String, usize> = names
        .iter()
        .map(|name| {
            let count = edges.get(name).map_or(0, |deps| {
                deps.iter().filter(|dep| names.contains(*dep)).count()
            });
            (name.clone(), count)
        })
        .collect();
    // The reverse adjacency: dependents of one target, sorted.
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (dependent, deps) in edges {
        for dep in deps {
            if names.contains(dep) {
                dependents
                    .entry(dep.clone())
                    .or_default()
                    .push(dependent.clone());
            }
        }
    }
    for deps in dependents.values_mut() {
        deps.sort();
        deps.dedup();
    }
    let mut ready: BTreeSet<String> = remaining
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(name, _)| name.clone())
        .collect();
    let mut order = Vec::with_capacity(names.len());
    while let Some(name) = ready.pop_first() {
        order.push(name.clone());
        remaining.remove(&name);
        if let Some(children) = dependents.get(&name) {
            for dependent in children {
                if let Some(count) = remaining.get_mut(dependent) {
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent.clone());
                    }
                }
            }
        }
    }
    if !remaining.is_empty() {
        let cycle: Vec<String> = remaining.into_keys().collect();
        return Err(CliError::Orchestration {
            detail: format!(
                "the workspace target graph carries a cycle among {}",
                cycle.join(", ")
            ),
        });
    }
    Ok(order)
}
