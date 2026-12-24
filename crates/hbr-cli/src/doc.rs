//! The `hobereau doc build|preview` verbs (HM-114): the documentation
//! front end over the real `hbr-compile::docc_plan` seams. `doc build`
//! probes the `docc` toolchain, plans the symbol-graph extraction and
//! `docc convert` actions, runs them through the single process seam and
//! optionally applies the deterministic static-hosting transform;
//! `doc preview` refuses typed on a host without `docc` (the FENCE: no
//! hosting service — the preview server is docc's own) and otherwise
//! hands the real `docc preview` argv to the driver in the foreground.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_compile::{
    CompileConfig, DoccOptions, LinkBackend, SwiftIncremental, apply_hosting_transform, docc_plan,
    docc_tree_digest,
};
use hbr_events::EventSink;
use hbr_exec::{RealDriver, ToolDriver};
use hbr_fs::Digest;
use hbr_graph::{CancelToken, ExecCtx};

use crate::error::{CliError, CliResult};
use crate::project::load_project;

/// A no-op event sink for the doc verbs: the doc actions' events are not
/// part of a build journal (the same discipline as the `--verify-cas`
/// re-runs' sink).
struct DocSink;

impl EventSink for DocSink {
    fn emit(&self, _event: hbr_events::Event) {}
}

/// The doc verbs' toolchain identity: every tool the doc plan invokes,
/// resolved on the PATH and content-digested — the honest, host-agnostic
/// fingerprint (no `xcode-select` round trip; the keys drift exactly when
/// the binaries that produce the docs drift).
fn probe_doc_tools(env: &BTreeMap<String, String>) -> CliResult<(String, PathBuf)> {
    let path = env.get("PATH").map_or("/usr/bin:/bin", String::as_str);
    let mut resolved: BTreeMap<String, String> = BTreeMap::new();
    let mut docc_path: Option<PathBuf> = None;
    for tool in ["clang", "docc", "swiftc"] {
        let mut found: Option<PathBuf> = None;
        for dir in std::env::split_paths(path) {
            let candidate = dir.join(tool);
            if candidate.is_file() {
                found = Some(candidate);
                break;
            }
        }
        match found {
            Some(path) => {
                let digest = Digest::of_file(&path).map_err(|error| CliError::Orchestration {
                    detail: format!("the {tool} binary is unreadable: {error}"),
                })?;
                resolved.insert(tool.to_owned(), digest.to_hex());
                if tool == "docc" {
                    docc_path = Some(path);
                }
            }
            None => {
                resolved.insert(tool.to_owned(), String::from("missing"));
            }
        }
    }
    let Some(docc_path) = docc_path else {
        return Err(CliError::Failure(
            hbr_compile::CompileError::DoccUnavailable {
                detail: "no docc binary on the PATH (the probed tools ride the report's \
                         fingerprint)"
                    .to_owned(),
            }
            .diagnostic(),
        ));
    };
    // The canonical fingerprint: BLAKE3 over the sorted `name=digest`
    // records.
    let mut canonical = Vec::new();
    for (name, digest) in &resolved {
        canonical.extend_from_slice(name.as_bytes());
        canonical.extend_from_slice(b"=");
        canonical.extend_from_slice(digest.as_bytes());
        canonical.push(0x00);
    }
    Ok((
        format!("doc:{}", Digest::of_bytes(&canonical).to_hex()),
        docc_path,
    ))
}

/// Loads the project and resolves `target_name` (the `show-settings`
/// refusal discipline: a missing `--target` is usage, an unknown name is
/// [`CliError::Orchestration`]).
fn resolved_target(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &Arc<dyn ToolDriver>,
    target_name: &str,
) -> CliResult<hbr_model::Target> {
    let loaded = load_project(root, env, driver)?;
    loaded
        .targets
        .into_iter()
        .find(|target| target.name == target_name)
        .ok_or_else(|| CliError::Orchestration {
            detail: format!("target {target_name:?} is not a target of this project"),
        })
}

/// The doc verbs' [`CompileConfig`]: the real driver, the doc-tools
/// fingerprint, the PATH the probe resolved and the target's deployment
/// floor — every doc action keys through it.
fn doc_config(
    root: &Path,
    driver: Arc<dyn ToolDriver>,
    env: &BTreeMap<String, String>,
    fingerprint: &str,
    target: &hbr_model::Target,
) -> CompileConfig {
    let path = env
        .get("PATH")
        .map_or("/usr/bin:/bin", String::as_str)
        .to_owned();
    CompileConfig {
        swift_module_closure: Vec::new(),
        root: root.to_path_buf(),
        driver,
        toolchain_fingerprint: fingerprint.to_owned(),
        sdk_fingerprint: None,
        sdk_root: None,
        sdk: None,
        settings_stack: None,
        toolchain_plugins: Vec::new(),
        link_backend: LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: SwiftIncremental::Off,
        env_path: path,
        platform: "macos".to_owned(),
        min_os: target.min_os.clone(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
        swift_module_closure: Vec::new(),
    }
}

/// Runs the planned actions in order (dependency-first by construction)
/// through the real driver.
fn run_doc_actions(
    root: &Path,
    driver: &Arc<dyn ToolDriver>,
    plan: &hbr_compile::DoccPlan,
) -> CliResult<()> {
    let ctx = ExecCtx {
        build_id: "doc-build".to_owned(),
        scratch_dir: root.join("build/docs/tmp"),
        driver: Arc::clone(driver),
        sink: Arc::new(DocSink),
        cancel: CancelToken::new(),
    };
    for action in &plan.actions {
        action.run(&ctx).map_err(CliError::Failure)?;
    }
    Ok(())
}

/// The `hobereau doc build` verb (HM-114): the typed probe, the real
/// plan, the real run and the optional static-hosting transform. The
/// report (`docc-build-report-v1`) carries the catalog, the action ids
/// and keys, the hosting rewinds and the output tree digest.
///
/// # Errors
///
/// [`CliError::Failure`] carrying `HBR-0633` when no `docc` binary is on
/// the PATH, the compile planner's typed refusals (`HBR-0634`..`0638`)
/// and the action run failures; [`CliError::Orchestration`] for a load
/// failure or an unknown target.
pub fn doc_build_command(
    root: &Path,
    env: &BTreeMap<String, String>,
    target_name: &str,
    symbol_graph_only: bool,
    base_path: Option<&str>,
    driver: Option<&Arc<dyn ToolDriver>>,
) -> CliResult<serde_json::Value> {
    let driver = driver
        .cloned()
        .unwrap_or_else(|| Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>);
    let target = resolved_target(root, env, &driver, target_name)?;
    let (fingerprint, _docc_path) = probe_doc_tools(env)?;
    let config = doc_config(root, Arc::clone(&driver), env, &fingerprint, &target);
    let options = DoccOptions {
        symbol_graph_only,
        hosting_base_path: base_path.map(str::to_owned),
    };
    let plan = docc_plan(&config, &target, &options)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    run_doc_actions(root, &driver, &plan)?;
    let mut report = serde_json::json!({
        "version": "docc-build-report-v1",
        "target": target.name,
        "catalog": plan.catalog_rel,
        "synthesized": plan.synthesized_catalog.is_some(),
        "output_dir": plan.output_dir,
        "toolchain_fingerprint": fingerprint,
        "actions": plan
            .entries
            .iter()
            .map(|entry| serde_json::json!({
                "id": entry.id,
                "key": entry.key,
            }))
            .collect::<Vec<_>>(),
    });
    if let Some(base) = base_path {
        let output_root = root.join(&plan.output_dir).join("output");
        let hosting = apply_hosting_transform(&output_root, base)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        report["hosting"] = serde_json::json!({
            "base_path": base,
            "rewritten": hosting.rewritten,
            "files": hosting.files,
        });
    }
    let output_root = root.join(&plan.output_dir).join("output");
    let digest =
        docc_tree_digest(&output_root).map_err(|error| CliError::Failure(error.diagnostic()))?;
    report["tree_digest"] = serde_json::Value::String(digest);
    Ok(report)
}

/// The `hobereau doc preview` verb (HM-114): the typed `docc` probe, the
/// real plan and the extraction half run, then the real `docc preview`
/// argv through the driver in the foreground (docc's own local server —
/// the FENCE keeps hobereau from hosting anything itself). The response
/// carries the preview invocation's captured exit and stderr tail.
///
/// # Errors
///
/// [`CliError::Failure`] carrying `HBR-0633` when no `docc` binary is on
/// the PATH and the compile planner's typed refusals;
/// [`CliError::Orchestration`] for a load failure or an unknown target.
///
/// # Panics
///
/// Only if the planner returned a plan without a convert entry, which
/// cannot happen: `docc_plan` always appends the convert after the
/// extractions (the source-less target refuses before any action exists).
pub fn doc_preview_command(
    root: &Path,
    env: &BTreeMap<String, String>,
    target_name: &str,
    symbol_graph_only: bool,
    driver: Option<&Arc<dyn ToolDriver>>,
) -> CliResult<serde_json::Value> {
    let driver = driver
        .cloned()
        .unwrap_or_else(|| Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>);
    let target = resolved_target(root, env, &driver, target_name)?;
    let (fingerprint, _docc_path) = probe_doc_tools(env)?;
    let config = doc_config(root, Arc::clone(&driver), env, &fingerprint, &target);
    let options = DoccOptions {
        symbol_graph_only,
        hosting_base_path: None,
    };
    let plan = docc_plan(&config, &target, &options)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    run_doc_actions(root, &driver, &plan)?;
    // The preview is docc's own local server over the built catalog: the
    // convert's argv with `preview` in `convert`'s place, run in the
    // foreground (the caller interrupts it).
    let convert = plan
        .entries
        .last()
        .expect("the plan carries the convert entry");
    let preview_argv: Vec<String> = convert
        .argv
        .iter()
        .map(|element| {
            if element == "convert" {
                "preview".to_owned()
            } else {
                element.clone()
            }
        })
        .collect();
    // The spawn resolves `docc` through the PATH the probe resolved (the
    // request env carries it; nothing else passes through unscrubbed).
    let request = hbr_exec::ToolRequest {
        argv: preview_argv.clone(),
        env: BTreeMap::from([(
            String::from("PATH"),
            env.get("PATH")
                .cloned()
                .unwrap_or_else(|| String::from("/usr/bin:/bin")),
        )]),
        cwd: root.to_path_buf(),
        tag: "docc".to_owned(),
        ..hbr_exec::ToolRequest::default()
    };
    let response = driver.run(&request).map_err(CliError::Failure)?;
    Ok(serde_json::json!({
        "version": "docc-preview-report-v1",
        "target": target.name,
        "argv": preview_argv,
        "toolchain_fingerprint": fingerprint,
        "exit": response.exit,
        "stderr_tail": String::from_utf8_lossy(&response.stderr)
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n"),
    }))
}
