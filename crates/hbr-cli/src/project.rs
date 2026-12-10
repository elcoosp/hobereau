//! Project loading — the import and model stages (HM-30 scope) over the
//! assigned crates: the `hobereau.toml` manifest (HM-20's schema), the
//! `SwiftPM` package (HM-21's declarative parse with the `dump-package`
//! fallback through the §5.4 seam) and the on-disk source materialization
//! `lower_package` deliberately leaves to the consumer (HM-23:
//! "`Target::sources` stays empty — `SwiftPM` sources are implicit on
//! disk").

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_model::{Manifest, Platform, Target};
use hbr_swiftpm::{PackageManifest, PackageResolved, load_package, lower_package, parse_manifest};

use crate::error::{CliError, CliResult};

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
    let manifest = load_manifest(root)?;
    let package = load_package_manifest(root, raw_env, driver)?;
    let resolved = load_resolved(root)?;
    let lowered = lower_package(&package, resolved.as_ref())
        .map_err(|error| orchestration(&error.diagnostic()))?;

    // The declarative target paths (SwiftPM defaults: `Sources/<name>`).
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    for decl in &package.targets {
        let path = decl
            .path
            .clone()
            .unwrap_or_else(|| format!("Sources/{}", decl.name));
        paths.insert(decl.name.clone(), path);
    }

    let mut targets = Vec::with_capacity(lowered.len());
    for mut target in lowered {
        let Some(target_dir) = paths.get(&target.name) else {
            return Err(CliError::Orchestration {
                detail: format!("target {} has no source path", target.name),
            });
        };
        target.sources = materialize_sources(root, target_dir)?;
        target.resources = target
            .resources
            .iter()
            .map(|resource| join_rel(target_dir, resource))
            .collect();
        for resource in &target.resources {
            let path = root.join(resource);
            if !path.is_file() {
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
    Ok(LoadedProject { manifest, targets })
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
        compile: hbr_model::CompileSection::default(),
        targets: None,
        destinations: None,
        signing: None,
        unstable: None,
    }
}

/// Reads and parses `Package.swift` (declarative subset first, the
/// HM-08 `dump-package` fallback through the driver otherwise).
fn load_package_manifest(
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
    let path = root.join("Package.resolved");
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path).map_err(|error| CliError::Orchestration {
        detail: format!("Package.resolved is unreadable: {error}"),
    })?;
    PackageResolved::from_json(&text)
        .map(Some)
        .map_err(|error| orchestration(&error.diagnostic()))
}

/// Walks the target directory (sorted, A.6) and returns the repo-relative
/// compilable sources.
fn materialize_sources(root: &Path, target_dir: &str) -> CliResult<Vec<String>> {
    let dir = root.join(target_dir);
    if !dir.is_dir() {
        return Err(CliError::Orchestration {
            detail: format!("target path {target_dir:?} does not exist"),
        });
    }
    let mut sources = Vec::new();
    for token in hbr_fs::walk_sorted(&dir).map_err(|error| orchestration(&error.diagnostic()))? {
        let path = dir.join(token.as_path());
        if !path.is_file() {
            continue;
        }
        let is_source = Path::new(token.as_str())
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension));
        if is_source {
            // Repo-relative: the compile actions digest under the root.
            sources.push(join_rel(target_dir, token.as_str()));
        }
    }
    Ok(sources)
}

/// Joins two repo-relative path fragments with `/`.
fn join_rel(base: &str, relative: &str) -> String {
    let base = base.trim_end_matches('/');
    format!("{base}/{relative}")
}

/// Maps a foreign diagnostic into the orchestration error (`HBR-0902`),
/// keeping the original message as the detail.
fn orchestration(diagnostic: &Diagnostic) -> CliError {
    CliError::Orchestration {
        detail: diagnostic.message().to_owned(),
    }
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
}
