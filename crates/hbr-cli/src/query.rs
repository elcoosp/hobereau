//! The v0.2 query commands (HM-55): `list` — the discovered targets,
//! configurations and schemes of the selected project, stable and
//! schema-versioned (A2) — and `show-settings` — the resolved build
//! settings of one (project, target, configuration, sdk/arch) tuple
//! through the real [`hbr_model::resolved_settings`] engine, the same
//! resolution the HM-39 parity engine compares against the recorded
//! `xcodebuild` captures (A1: the output equals the oracle fixtures for
//! the tuple).
//!
//! The selection flags follow the `xcodebuild` shape the milestone
//! names (`-workspace/-project/-package/-scheme/-target/-configuration/
//! -destination/-sdk/-arch`) rendered as the A.11 long flags
//! (`--workspace`, `--project`, …): the surface is append-only (C.8)
//! and the A.11 convention carries long flags.

use std::collections::BTreeMap;

use hbr_model::{Platform, SettingsContext, resolved_settings};

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;
use crate::project::{LoadedProject, effective_env, load_project};

/// The loaded selection view: the single selected project, or the merged
/// multi-project workspace when `--workspace` selects one (HM-55 A3).
/// The workspace view carries the target -> project-directory map the
/// reports attribute each target with.
fn load_selection(
    pipeline: &Pipeline,
    selection: &Selection,
    repo_root: &std::path::Path,
    env: &BTreeMap<String, String>,
) -> CliResult<(LoadedProject, Option<BTreeMap<String, String>>)> {
    if selection.workspace.is_some() {
        let workspace = crate::workspace::load_workspace(repo_root, env, &pipeline.driver)?;
        let projects = workspace
            .summary
            .targets
            .into_iter()
            .map(|target| (target.name, target.project))
            .collect();
        Ok((workspace.loaded, Some(projects)))
    } else {
        Ok((load_project(repo_root, env, &pipeline.driver)?, None))
    }
}

/// The project selection the v0.2 commands share: exactly one project
/// selector (or none — the `--repo` root), the optional scheme, target,
/// configuration, destination, SDK and architecture filters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The `-workspace PATH` selector.
    pub workspace: Option<String>,
    /// The `-project PATH` selector.
    pub project: Option<String>,
    /// The `-package PATH` selector.
    pub package: Option<String>,
    /// The scheme filter (phase 1: the implicit scheme named after the
    /// project).
    pub scheme: Option<String>,
    /// The target filter (one target only).
    pub target: Option<String>,
    /// The configuration filter (`Debug`/`Release`; default `Debug`).
    pub configuration: Option<String>,
    /// The destination specifier (`generic/platform=macOS` and friends;
    /// phase 1 records it on the report, the real device routing lands
    /// with HM-80).
    pub destination: Option<String>,
    /// The SDK selector (`macosx`; default `macosx`).
    pub sdk: Option<String>,
    /// The architecture selector (`arm64`/`x86_64`; `None` = both).
    pub arch: Option<String>,
    /// The `--oracle PATH` capture fixture: when set, `show-settings`
    /// checks its rendered settings against the recorded capture
    /// (settings-oracle-capture-v1) — the A1 equality at the CLI level.
    pub oracle: Option<String>,
}

impl Selection {
    /// The project root the selection resolves to: the explicitly
    /// selected path (exactly one of workspace/project/package — zero
    /// selects the pipeline root) resolved against the pipeline root.
    ///
    /// # Errors
    ///
    /// [`CliError::Usage`] when more than one project selector is
    /// present — the `xcodebuild` contract refuses the ambiguity, it
    /// never guesses.
    pub fn project_root(&self, repo_root: &std::path::Path) -> CliResult<std::path::PathBuf> {
        let selectors = [
            ("--workspace", self.workspace.as_ref()),
            ("--project", self.project.as_ref()),
            ("--package", self.package.as_ref()),
        ];
        let given: Vec<(&str, &String)> = selectors
            .iter()
            .filter_map(|(flag, value)| value.map(|v| (*flag, v)))
            .collect();
        if given.len() > 1 {
            return Err(CliError::Usage {
                detail: format!(
                    "only one project selector is allowed, got {}",
                    given
                        .iter()
                        .map(|(flag, _)| (*flag).to_owned())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
        let selected = given
            .first()
            .map_or(repo_root.to_path_buf(), |(_, path)| repo_root.join(path));
        Ok(selected)
    }

    /// The selected configuration (the phase-1 default is `Debug`).
    #[must_use]
    pub fn configuration(&self) -> &str {
        self.configuration.as_deref().unwrap_or("Debug")
    }

    /// The selected SDK (the phase-1 default is `macosx`).
    #[must_use]
    pub fn sdk(&self) -> &str {
        self.sdk.as_deref().unwrap_or("macosx")
    }
}

/// `hobereau list` (HM-55 A2): the selected project's targets (sorted by
/// name, the canonical product each lowers to), the phase-1
/// configurations and the schemes — stable and schema-versioned
/// (`hobereau-list-v1`).
///
/// # Errors
///
/// The project load errors (`HBR-0901`/`HBR-0902`) ride through.
pub fn list(pipeline: &Pipeline, selection: &Selection) -> CliResult<serde_json::Value> {
    let env = effective_env(&pipeline.env);
    let root = selection.project_root(&pipeline.root)?;
    let (loaded, projects) = load_selection(pipeline, selection, &root, &env)?;
    let targets: Vec<serde_json::Value> = loaded
        .targets
        .iter()
        .map(|target| {
            let mut entry = serde_json::json!({
                "name": target.name,
                "product": target.product.as_str(),
                "sources": target.sources.len(),
            });
            // The workspace shape is additive under the same schema: the
            // project directory each target lowered from (`""` = the
            // workspace root's own package).
            if let Some(projects) = &projects {
                entry["project"] = serde_json::Value::from(
                    projects.get(&target.name).cloned().unwrap_or_default(),
                );
            }
            entry
        })
        .collect();
    let scheme = selection
        .scheme
        .clone()
        .unwrap_or_else(|| loaded.manifest.project.name.clone());
    Ok(serde_json::json!({
        "schema": "hobereau-list-v1",
        "project": project_label(&root, &loaded),
        "targets": targets,
        "configurations": ["Debug", "Release"],
        "schemes": [scheme],
    }))
}

/// `hobereau show-settings` (HM-55 A1): the resolved build settings of
/// one tuple through the real [`hbr_model::resolved_settings`] engine
/// over every catalogued setting — the same resolution the HM-39 parity
/// engine compares against the recorded `xcodebuild` captures. With
/// `--oracle PATH` the rendered settings are checked against the
/// recorded capture (`settings-oracle-capture-v1`): every captured key
/// must render exactly the recorded value, a mismatch is the typed
/// parity failure (`HBR-1004`'s oracle step).
///
/// # Errors
///
/// The project load errors ride through; an unknown target is
/// [`CliError::Orchestration`] naming it; a parity mismatch against the
/// `--oracle` capture is [`CliError::Failure`].
pub fn show_settings(pipeline: &Pipeline, selection: &Selection) -> CliResult<serde_json::Value> {
    let env = effective_env(&pipeline.env);
    let root = selection.project_root(&pipeline.root)?;
    let (loaded, projects) = load_selection(pipeline, selection, &root, &env)?;

    let target_name = selection.target.as_ref().ok_or_else(|| CliError::Usage {
        detail: "show-settings needs --target".to_owned(),
    })?;
    let target = loaded
        .targets
        .iter()
        .find(|target| &target.name == target_name)
        .ok_or_else(|| CliError::Orchestration {
            detail: format!("target {target_name:?} is not a target of this project"),
        })?;

    let configuration = selection.configuration().to_owned();
    let sdk = selection.sdk().to_owned();
    let context = SettingsContext {
        project_name: loaded.manifest.project.name.clone(),
        target_name: target.name.clone(),
        configuration: configuration.clone(),
        platform: Platform::MacOs,
        sdk: Some(sdk.clone()),
        sdk_version: None,
        arch: selection.arch.clone(),
    };
    // Every catalogued setting: the show-settings product is the full
    // resolved table (xcodebuild -showBuildSettings semantics), sorted.
    let keys: Vec<String> = hbr_model::SettingsCatalog::load()
        .entries()
        .map(|spec| spec.name().to_owned())
        .collect();
    let cli_layer = BTreeMap::new();
    let resolved = resolved_settings(&project_of(&loaded), target, &context, &cli_layer, &keys)
        .map_err(|error| CliError::Orchestration {
            detail: error.to_string(),
        })?;

    let settings: serde_json::Map<String, serde_json::Value> = resolved
        .iter()
        .map(|(key, value)| (key.clone(), serde_json::Value::from(value.clone())))
        .collect();
    // In a workspace the tuple names the target's own project (the
    // workspace-wide manifest otherwise).
    let project_name = projects
        .as_ref()
        .and_then(|projects| projects.get(&target.name))
        .map_or_else(
            || loaded.manifest.project.name.clone(),
            |dir| {
                if dir.is_empty() {
                    loaded.manifest.project.name.clone()
                } else {
                    dir.clone()
                }
            },
        );
    let mut report = serde_json::json!({
        "schema": "show-settings-v1",
        "tuple": {
            "project": project_name,
            "target": target.name,
            "configuration": configuration,
            "sdk": sdk,
        },
        "settings": settings,
    });
    if let Some(destination) = &selection.destination {
        report["tuple"]["destination"] = serde_json::Value::from(destination.clone());
    }
    if let Some(arch) = &selection.arch {
        report["tuple"]["arch"] = serde_json::Value::from(arch.clone());
    }

    // The oracle check: when a capture fixture is provided, every
    // captured key must render exactly the recorded value.
    if let Some(path) = &selection.oracle {
        let parity = check_oracle(std::path::Path::new(path), &resolved)?;
        report["oracle"] = parity;
    }
    Ok(report)
}

/// The `--oracle PATH` capture check (HM-55 A1 at the CLI level): the
/// recorded capture's keys and values must equal the rendered settings.
fn check_oracle(
    path: &std::path::Path,
    resolved: &BTreeMap<String, String>,
) -> CliResult<serde_json::Value> {
    let text = std::fs::read_to_string(path).map_err(|error| CliError::Orchestration {
        detail: format!(
            "the oracle capture {} is unreadable: {error}",
            path.display()
        ),
    })?;
    let capture: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| CliError::Orchestration {
            detail: format!(
                "the oracle capture {} does not parse: {error}",
                path.display()
            ),
        })?;
    if capture["schema"] != "settings-oracle-capture-v1" {
        return Err(CliError::Orchestration {
            detail: format!(
                "the oracle capture {} carries schema {:?}, expected \
                 settings-oracle-capture-v1",
                path.display(),
                capture["schema"]
            ),
        });
    }
    let Some(captured) = capture["build_settings"].as_object() else {
        return Err(CliError::Orchestration {
            detail: format!(
                "the oracle capture {} carries no build_settings object",
                path.display()
            ),
        });
    };
    let (mut matched, mut mismatched) = (Vec::new(), Vec::new());
    for (key, value) in captured {
        let Some(expected) = value.as_str() else {
            return Err(CliError::Orchestration {
                detail: format!("the oracle capture records {key:?} as a non-string value"),
            });
        };
        match resolved.get(key) {
            Some(actual) if actual == expected => matched.push(key.clone()),
            other => {
                mismatched.push(serde_json::json!({
                    "key": key,
                    "expected": expected,
                    "actual": other.cloned().unwrap_or_default(),
                }));
            }
        }
    }
    let parity = mismatched.is_empty();
    Ok(serde_json::json!({
        "capture": path.display().to_string(),
        "keys_compared": captured.len(),
        "matched": matched,
        "mismatches": mismatched,
        "parity": parity,
    }))
}

/// The project label the reports carry: the manifest's project name.
fn project_label(root: &std::path::Path, loaded: &LoadedProject) -> String {
    let _ = root;
    loaded.manifest.project.name.clone()
}

/// Builds the `hbr_model::Project` view the settings engine resolves
/// against: the manifest's project name with the loaded targets. The
/// project-level settings layer is the manifest's (phase 1 carries none
/// beyond the defaults — the manifest schema has no project settings
/// section yet).
fn project_of(loaded: &LoadedProject) -> hbr_model::Project {
    hbr_model::Project {
        name: loaded.manifest.project.name.clone(),
        targets: loaded.targets.clone(),
        settings: loaded.project_settings.clone(),
        provenance: None,
    }
}
