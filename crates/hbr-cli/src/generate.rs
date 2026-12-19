//! The `hobereau generate [--check]` verb (HM-110): the selected
//! project's real lowering into the deterministic `.xcodeproj` —
//! synchronized folders over the materialized target table, the
//! `hobereau` external build target, one shared scheme per native
//! target — plus the `--check` drift refusal (`HBR-2502`).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::{RealDriver, ToolDriver};
use hbr_model::Project;

use crate::error::{CliError, CliResult};
use crate::project::load_project;

/// Generates (or checks) the `.xcodeproj` for the project at `root`.
///
/// The project loads through the REAL lowering (`load_project`: the
/// manifest, the `SwiftPM` package and the materialized target table);
/// the generation rides `hbr_xcodegen::generate_project` — the
/// deterministic ids, the disk-backed synchronized folders and the
/// round-trip contract live there.
///
/// # Errors
///
/// [`CliError::Orchestration`] for a load failure,
/// [`CliError::Failure`] carrying the registry diagnostic for a
/// generateable-shape refusal (`HBR-2501`) or a `--check` drift
/// (`HBR-2502`), and [`CliError::Orchestration`] for a failed write.
pub fn generate_command(
    root: &Path,
    env: &BTreeMap<String, String>,
    check: bool,
    driver: Option<&Arc<dyn ToolDriver>>,
) -> CliResult<serde_json::Value> {
    let driver = driver
        .cloned()
        .unwrap_or_else(|| Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>);
    let loaded = load_project(root, env, &driver)?;
    let mut project = Project::new(loaded.manifest.project.name.clone());
    for target in loaded.targets {
        project = project.with_target(target);
    }

    let generated =
        hbr_xcodegen::generate_project(&project, root, &hbr_xcodegen::GenerateOptions::default())
            .map_err(|error| CliError::Failure(error.diagnostic()))?;

    if check {
        let drifted = generated
            .drifted_files(root)
            .map_err(|error| CliError::Orchestration {
                detail: format!("the on-disk project is unreadable: {error}"),
            })?;
        if drifted.is_empty() {
            let mut report = serde_json::to_value(&generated.report).map_err(|error| {
                CliError::Orchestration {
                    detail: format!("the generate report does not serialize: {error}"),
                }
            })?;
            if let Some(object) = report.as_object_mut() {
                object.insert(String::from("checked"), serde_json::Value::Bool(true));
                object.insert(
                    String::from("drifted"),
                    serde_json::Value::Array(Vec::new()),
                );
            }
            return Ok(report);
        }
        return Err(CliError::Failure(
            hbr_xcodegen::XcodegenError::CheckMismatch {
                detail: drifted.join(", "),
            }
            .diagnostic(),
        ));
    }

    let written = generated
        .write(root)
        .map_err(|error| CliError::Orchestration {
            detail: format!("the project write failed: {error}"),
        })?;
    let mut report =
        serde_json::to_value(&generated.report).map_err(|error| CliError::Orchestration {
            detail: format!("the generate report does not serialize: {error}"),
        })?;
    if let Some(object) = report.as_object_mut() {
        object.insert(
            String::from("written"),
            serde_json::Value::Array(
                written
                    .iter()
                    .map(|path| serde_json::Value::String(path.display().to_string()))
                    .collect(),
            ),
        );
    }
    Ok(report)
}
