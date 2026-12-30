//! The command pipeline (HM-30; ROADMAP A.11): the orchestration behind
//! `hobereau doctor | plan | build | clean | cache` — the config stage
//! resolves through HM-20 layers before the pipeline is built, the import
//! stage lowers the `SwiftPM` package (HM-23), the plan stage covers
//! compile (HM-25), link (HM-27) and bundle (HM-29) shapes, the build
//! schedules the action graph (HM-13..HM-15) and assembles through the
//! HM-29 cached action. Every tool invocation rides the §5.4 driver seam
//! and is journalled (`Event::ToolExec`), so the journal proves what ran.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_bundle::{BundleKeyInput, BundlePlan, assemble_cached};
use hbr_cas::sim::ChaosFaultHook;
use hbr_cas::{ActionCache, ActionKey, CasStore, Digest, Get, KeyPreimage, OutputManifest};
use hbr_compile::{CompileConfig, ModuleProduct};
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};
use hbr_exec::ToolDriver;
use hbr_fixtures::FixtureSet;
use hbr_fs::{FileCopy, PathToken, StatCache, write_atomic};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, ActionWeight,
    CancelToken, CasCache, DiscoveryConfig, ExecCtx, OutputSlot, RunReport, Scheduler, StateStore,
    plan_json,
};
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest,
    LinkSession, OutputKind, PeregrineLinker, SearchPath, SearchPathKind,
    peregrine_pin_drift_check,
};
use hbr_model::{Manifest, Target};
use hbr_toolchain::{Fingerprints, ToolchainLayout, probe};

use crate::error::{CliError, CliResult};
use crate::journal::JournalDriver;
use crate::project::{
    LoadedProject, effective_env, load_project, load_project_with_dependencies_scoped,
};
use crate::style;

/// The plan document's schema tag (HM-125 A2 froze it at v1).
pub const PLAN_SCHEMA: &str = "hobereau-plan-v1";

/// The doctor report's schema tag (HM-125 A2 froze it at v1).
pub const DOCTOR_SCHEMA: &str = "hobereau-doctor-v1";

/// One configured command run: the repo root, the §5.4 driver, the raw
/// env, the config-resolved scheduler concurrency, cache dir, link
/// backend and verify flag.
pub struct Pipeline {
    /// The worktree root (`--repo`, default `.`).
    pub root: PathBuf,
    /// Every tool invocation rides this driver (§5.4); the binary installs
    /// the `RealDriver`, tests install the `FakeDriver`.
    pub driver: Arc<dyn ToolDriver>,
    /// The raw env (the `HBR_*` contract maps out of it; `NO_COLOR` and
    /// the config env layer read it).
    pub env: BTreeMap<String, String>,
    /// Bounded scheduler concurrency (`build.jobs`, 0 = `num_cpus`).
    pub jobs: usize,
    /// The cache root (the `cache.dir` config key, `~` expanded).
    pub cache_dir: PathBuf,
    /// The §5.5 backend policy (`link.backend`).
    pub backend: BackendConfig,
    /// The §5.2 verify flag (`cache.verify` / `--verify-cas`): re-execute
    /// cache-hit compile actions and compare output digests.
    pub verify_cas: bool,
    /// The file-granular incremental Swift policy
    /// (`compile.swift.incremental`, HM-46): the compile stage passes it
    /// into the [`hbr_compile::CompileConfig`].
    pub swift_incremental: hbr_compile::SwiftIncremental,
    /// The progress buffer (A.11 progress lines): the CLI drains it to
    /// stderr after the command; `None` silences progress (direct library
    /// calls in tests).
    pub progress: Option<Arc<std::sync::Mutex<Vec<u8>>>>,
    /// The HM-119 chaos plan (`--chaos [SEED]`, milestones/HM-119.md
    /// scope: "`hobereau --chaos` for development"): the seed the fault
    /// schedule derives from and the store hook the build's CAS writes
    /// consult. `None` (production default) builds fault-free.
    pub chaos: Option<ChaosPlan>,
    /// The HM-125 unstable tier: the features the `[unstable] features`
    /// table enables for this repo (the `--unstable` argv flags ride the
    /// CLI layer above this).
    pub unstable_features: Vec<String>,
}

/// One compiled object of one target: its repo-relative path and the CAS
/// key its bytes live under (the link stage's evidence). For a swift
/// module action (HM-25) the payload under the key is the canonical
/// [`ModuleProduct`] bundle of the whole module's products — `bundle`
/// marks the entries that decode it for their per-object digests.
pub(crate) struct ObjectEntry {
    target_name: String,
    out_rel: String,
    key: ActionKey,
    bundle: bool,
}

/// The per-target result of a build: the linked binary digest, the
/// assembled bundle digest and how the bundle stage ran.
struct TargetOutputs {
    name: String,
    product: String,
    binary_digest: String,
    bundle_digest: String,
    app_dir: String,
    bundle_hit: bool,
}

/// The shared prologue of every command: the loaded project, probed
/// layout, fingerprints and the CAS.
pub(crate) struct BuildContext {
    loaded: LoadedProject,
    layout: ToolchainLayout,
    fingerprints: Fingerprints,
    cas: Arc<CasStore>,
    env: BTreeMap<String, String>,
    /// The settings context the selection carries (HM-55): the tuple the
    /// compile settings resolve under — per-target clones set
    /// `target_name` (the builtins are per-configuration/sdk/arch, the
    /// identity is per-target).
    settings: hbr_model::SettingsContext,
    /// The resolved cross-project target edges (HM-55 A3): dependent
    /// target name -> dependency target names, sorted. Empty outside a
    /// `--workspace` build; the compile graph turns them into scheduler
    /// edges so dependencies settle before their dependents.
    edges: BTreeMap<String, Vec<String>>,
}

/// `hobereau doctor` (HM-17 at the CLI level): per-check ok|warn|fail
/// with HBR codes and remediation, as one final JSON object. The
/// `--settings-coverage` flag (HM-45 A2 at the CLI level) adds the flags
/// catalog's per-target coverage report: which of the target's defined
/// settings the table maps, which are known compile-affecting but
/// not-supported (the A2 notices, `HBR-0621`), and which are not
/// compile-affecting at all. The `--host linux` flag (HM-102) adds the
/// ship-path section: the resource census against the limits registry,
/// also appended as a `linux_ship` check that fails with the typed
/// `HBR-0912` diagnostic when a resource needs a macOS-only tool.
///
/// # Errors
///
/// Never fails: an unhealthy toolchain is a valid doctor report (the
/// caller maps `healthy` to the exit code); a project that cannot load
/// reports the coverage section with the error instead.
/// The `doctor --fix` mode (HM-116): report only, report the would-fix
/// (`--fix --dry-run`), or apply the safe fixes (`--fix`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoctorFix {
    /// The plain report: no fix section.
    Report,
    /// The safe-fix pass reports the would-fix without touching anything.
    DryRun,
    /// The safe-fix pass applies the safe fixes and reports each outcome.
    Apply,
}

/// The `hobereau doctor` report: the toolchain census plus the settings
/// coverage when requested.
///
/// # Errors
///
/// Never fails: the report itself carries the per-check failures, so the
/// JSON document is always returned.
pub fn doctor(pipeline: &Pipeline, settings_coverage: bool) -> CliResult<serde_json::Value> {
    doctor_with_host(pipeline, settings_coverage, false, DoctorFix::Report)
}

/// [`doctor`] plus the HM-102 `--host linux` section: with `linux_ship`
/// set, the resource census over the repo against the limits registry
/// rides the `linux_ship` key and is appended to `checks` as the
/// `linux_ship` check — `ok` when every resource compiles natively,
/// `fail` carrying the typed `HBR-0912` diagnostic otherwise (and the
/// report turns unhealthy). Without the flag the document is exactly the
/// [`doctor`] document.
///
/// The HM-116 `--fix` flag adds the safe-fix pass: `fix` set appends the
/// `fixes` array (every safe fix as `fix_applied` and every other check
/// as `no_safe_fix`), and `dry_run` reports the would-fix without
/// touching anything.
///
/// # Errors
///
/// Never fails: see [`doctor`].
pub fn doctor_with_host(
    pipeline: &Pipeline,
    settings_coverage: bool,
    linux_ship: bool,
    fix: DoctorFix,
) -> CliResult<serde_json::Value> {
    let env = effective_env(&pipeline.env);
    let tmp = pipeline.root.join(".hobereau/tmp");
    let _ = std::fs::create_dir_all(&tmp);
    let context =
        hbr_toolchain::doctor::DoctorContext::minimal(&env, pipeline.driver.as_ref(), &tmp);
    let report = hbr_toolchain::doctor::DoctorReport::run(&context);
    let mut checks: Vec<serde_json::Value> = report
        .checks()
        .iter()
        .map(|check| doctor_check_json(check, &pipeline.root))
        .collect();
    let coverage = if settings_coverage {
        Some(settings_coverage_report(pipeline, &env))
    } else {
        None
    };
    let mut healthy = report.is_healthy();
    let ship = linux_ship.then(|| {
        let section = linux_ship_section(&pipeline.root, &mut checks);
        healthy &= checks
            .iter()
            .all(|check| check.get("status").is_none_or(|status| status != "fail"));
        section
    });
    // HM-116: the safe-fix pass. The dry-run reports the would-fix
    // without touching anything; the real pass repairs the two CLI-side
    // safe fixes (the cache directory and the stale daemon socket) and
    // reports every check as `fix_applied` or `no_safe_fix` — hardware
    // and toolchain checks are never mutated.
    let fixes = match fix {
        DoctorFix::Report => None,
        DoctorFix::DryRun | DoctorFix::Apply => {
            Some(apply_safe_fixes(pipeline, fix == DoctorFix::DryRun)?)
        }
    };
    let mut value = serde_json::json!({
        "schema": DOCTOR_SCHEMA,
        "command": "doctor",
        "healthy": healthy,
        "checks": checks,
        "settings_coverage": coverage,
    });
    if let Some(ship) = ship {
        value["linux_ship"] = ship;
    }
    if let Some(fixes) = fixes {
        value["fixes"] = fixes;
    }
    Ok(value)
}

/// The `doctor --fix` safe-fix pass (HM-116): the cache directory repair
/// (create with owner-only permissions) and the stale daemon socket
/// cleanup (a socket whose daemon no longer holds the instance lock).
/// Every check name that is not one of those gets `no_safe_fix` — the
/// pass never mutates a toolchain, a hardware check or a store. Under
/// `dry_run` the fixes report what they would do.
fn apply_safe_fixes(pipeline: &Pipeline, dry_run: bool) -> CliResult<serde_json::Value> {
    let mut fixes: Vec<serde_json::Value> = Vec::new();
    // The cache_dir repair: the check probes the configured cache
    // directory's writability; the fix creates the directory (and the
    // `.hobereau/tmp` scratch beside it) with 0700. An existing directory
    // needs no fix and says so honestly.
    let cache_dir = pipeline.cache_dir.clone();
    let outcome = if cache_dir.is_dir() {
        "no_fix_needed"
    } else if dry_run {
        "would_fix"
    } else {
        std::fs::create_dir_all(&cache_dir)
            .map(|()| "fix_applied")
            .map_err(|error| CliError::DoctorFixFailed {
                check: "cache_dir".to_owned(),
                detail: format!("{}: {error}", cache_dir.display()),
            })?
    };
    fixes.push(serde_json::json!({
        "check": "cache_dir",
        "outcome": outcome,
        "detail": cache_dir.display().to_string(),
    }));
    // The stale daemon socket cleanup: the daemon's runtime dir for this
    // root may carry socket or lock files whose daemon exited without
    // cleanup; removing them lets the next client auto-spawn cleanly. The
    // liveness probe is the daemon crate's own `stale_files` (the same
    // flock the daemon holds), so a live daemon is left alone.
    let daemon_env = hbr_daemon::DaemonEnv::from_map(&pipeline.env);
    let socket_dir = daemon_env.socket_dir_for(&pipeline.root);
    let stale = hbr_daemon::stale_files(&socket_dir);
    if stale.is_empty() {
        fixes.push(serde_json::json!({
            "check": "daemon_socket",
            "outcome": "no_stale_socket",
            "detail": socket_dir.display().to_string(),
        }));
    } else if dry_run {
        fixes.push(serde_json::json!({
            "check": "daemon_socket",
            "outcome": "would_fix",
            "detail": format!(
                "remove {}",
                stale.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", ")
            ),
        }));
    } else {
        let mut removed: Vec<String> = Vec::new();
        for path in &stale {
            if std::fs::remove_file(path).is_ok() {
                removed.push(path.display().to_string());
            }
        }
        fixes.push(serde_json::json!({
            "check": "daemon_socket",
            "outcome": "fix_applied",
            "detail": removed.join(", "),
        }));
    }
    // Every other check: the pass refuses to guess a fix.
    for name in [
        "xcode",
        "license",
        "first_launch",
        "sdk",
        "clt",
        "disk_space",
        "reflink",
        "peregrine",
        "metal",
        "secrets",
        "linux_sdk",
    ] {
        fixes.push(serde_json::json!({
            "check": name,
            "outcome": "no_safe_fix",
        }));
    }
    Ok(serde_json::Value::Array(fixes))
}

/// The `doctor --host linux` section (HM-102): the resource census over
/// the repo against the limits registry, appended to `checks` as the
/// `linux_ship` check — `ok` when every resource compiles natively,
/// `fail` carrying the typed `HBR-0912` diagnostic otherwise.
fn linux_ship_section(root: &Path, checks: &mut Vec<serde_json::Value>) -> serde_json::Value {
    let census = match crate::ship::census(root) {
        Ok(census) => census,
        Err(error) => {
            let diagnostic = error.diagnostic();
            checks.push(serde_json::json!({
                "name": "linux_ship",
                "status": "fail",
                "note": diagnostic.message(),
                "code": diagnostic.code().to_string(),
                "remediation": diagnostic.remediation(),
            }));
            return serde_json::json!({ "error": diagnostic.message() });
        }
    };
    let ready = census.ship_ready();
    let refusal = census
        .unsupported
        .first()
        .filter(|_| !ready)
        .map(|resource| resource.to_error().diagnostic());
    checks.push(serde_json::json!({
        "name": "linux_ship",
        "status": if ready { "ok" } else { "fail" },
        "note": linux_ship_note(&census),
        "code": refusal.as_ref().map(|diagnostic| diagnostic.code().to_string()),
        "remediation": refusal.as_ref().map(hbr_diag::Diagnostic::remediation),
    }));
    census.to_json()
}

/// The human note of the `linux_ship` check: what compiles here, or the
/// sorted list of what does not.
fn linux_ship_note(census: &crate::ship::ShipCensus) -> String {
    if census.ship_ready() {
        return format!(
            "{} resource(s) compile natively on Linux; no macOS-only resource",
            census.supported.len()
        );
    }
    let blocked: Vec<String> = census
        .unsupported
        .iter()
        .map(|resource| format!("{} ({}, {})", resource.path, resource.kind, resource.tool))
        .collect();
    format!(
        "{} resource(s) need macOS-only tools: {}",
        blocked.len(),
        blocked.join(", ")
    )
}

/// Renders one doctor check as JSON, applying the HM-59 A4 peregrine.lock
/// pin-drift warning to the `peregrine` check: when the probed `pgr`
/// version (the check note's version line) mismatches the pinned tag, the
/// check is downgraded to `warn` carrying the `HBR-0712` diagnostic and the
/// fix. Other checks render unchanged.
fn doctor_check_json(check: &hbr_toolchain::doctor::DoctorCheck, root: &Path) -> serde_json::Value {
    if check.name == "peregrine"
        && let Some(diag) = peregrine_pin_drift_check(root, &check.note)
    {
        return serde_json::json!({
            "name": check.name,
            "status": "warn",
            "note": format!("{} (peregrine.lock pin drift)", check.note),
            "code": diag.code().to_string(),
            "remediation": diag.remediation(),
        });
    }
    serde_json::json!({
        "name": check.name,
        "status": check.status.name(),
        "note": check.note,
        "code": check.diagnostic.as_ref().map(|d| d.code().to_string()),
        "remediation": check.diagnostic.as_ref().map(hbr_diag::Diagnostic::remediation),
    })
}

/// The `--settings-coverage` report (HM-45): the flags catalog's coverage
/// over each target's defined settings, classified through the REAL
/// `hbr-compile` catalog ([`hbr_compile::FLAGS_TABLE`], the plumbing set
/// and [`hbr_compile::classify_setting`]). A project that cannot load
/// reports the error instead of failing the doctor.
fn settings_coverage_report(
    pipeline: &Pipeline,
    env: &BTreeMap<String, String>,
) -> serde_json::Value {
    let loaded = match load_project(&pipeline.root, env, &pipeline.driver) {
        Ok(loaded) => loaded,
        Err(error) => {
            return serde_json::json!({
                "error": error.to_string(),
            });
        }
    };
    let targets: Vec<serde_json::Value> = loaded
        .targets
        .iter()
        .map(|target| {
            // The target layer's defined keys (conditional suffixes
            // stripped; an empty value counts as unset).
            let mut defined: BTreeMap<&str, &str> = BTreeMap::new();
            for (key, value) in &target.settings {
                let name = key.split('[').next().unwrap_or(key);
                defined.insert(name, value.as_str());
            }
            let (mut mapped, mut not_supported, mut not_compile) =
                (Vec::new(), Vec::new(), Vec::new());
            for (name, value) in &defined {
                if value.is_empty() {
                    continue;
                }
                let mapped_catalog = hbr_compile::FLAGS_TABLE
                    .iter()
                    .any(|entry| entry.setting == *name)
                    || hbr_compile::PLUMBING_SETTINGS.contains(name);
                match hbr_compile::classify_setting(name) {
                    Some(notice) => {
                        let diagnostic = notice.diagnostic();
                        not_supported.push(serde_json::json!({
                            "setting": name,
                            "code": diagnostic.code().to_string(),
                            "message": diagnostic.message(),
                            "remediation": diagnostic.remediation(),
                        }));
                    }
                    None if mapped_catalog => mapped.push((*name).to_owned()),
                    None => not_compile.push((*name).to_owned()),
                }
            }
            serde_json::json!({
                "target": target.name,
                "mapped": mapped,
                "not_supported": not_supported,
                "non_compile": not_compile,
            })
        })
        .collect();
    serde_json::json!({
        "targets": targets,
    })
}

/// `hobereau plan`: the deterministic JSON dump of the plan stage over all
/// three domains — the compile-action DAG (`hbr-graph plan_json`), the
/// per-target link shapes under the backend policy and the per-target
/// bundle shapes with their Info.plist digests — beside the resolved
/// config values the command will build with.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the project, probe or
/// action graph cannot be built; [`CliError::Failure`] rides foreign
/// diagnostics (compile plan, link keys, bundle plans).
pub fn plan(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    plan_with_selection(pipeline, &crate::query::Selection::default())
}

/// `hobereau plan` with the v0.2 selection (HM-122 A1): a `--target`
/// filter re-roots the plan at the target's transitive closure — the load
/// materializes only the closure (the instrumented count rides the
/// report's `load` field), and the compile/link/bundle shapes cover only
/// the loaded targets. Without a target the plan stays whole.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the project, probe or
/// action graph cannot be built; [`CliError::Failure`] rides foreign
/// diagnostics (compile plan, link keys, bundle plans).
pub fn plan_with_selection(
    pipeline: &Pipeline,
    selection: &crate::query::Selection,
) -> CliResult<serde_json::Value> {
    let mut context = prepare_with_scope(pipeline, selection.target.as_deref())?;
    selection
        .configuration()
        .clone_into(&mut context.settings.configuration);
    context.settings.sdk = Some(selection.sdk().to_owned());
    context.settings.arch.clone_from(&selection.arch);
    let (graph, objects, _) = compile_graph(
        pipeline,
        &context,
        Arc::clone(&pipeline.driver),
        &BTreeMap::new(),
    )?;
    let dump = plan_json(&graph).map_err(|error| CliError::Failure(error.diagnostic()))?;
    let link = link_shapes(pipeline, &context, &objects)?;
    let bundle = bundle_shapes(pipeline, &context)?;
    Ok(serde_json::json!({
        "schema": PLAN_SCHEMA,
        "command": "plan",
        "config": {
            "jobs": pipeline.jobs,
            "backend": pipeline.backend.as_str(),
        },
        "load": load_report_json(&context.loaded),
        "targets": target_summaries(&context.loaded.targets),
        "actions": graph.actions().len(),
        "link": link,
        "bundle": bundle,
        "plan": dump,
    }))
}

/// The HM-122 A1 instrumented load report as JSON: `available` (what the
/// manifest declares) and `loaded` (what the closure materialized). An
/// unscoped load reports no stats (`null`) — it never claims a closure it
/// did not compute.
fn load_report_json(loaded: &LoadedProject) -> serde_json::Value {
    match loaded.load_stats {
        Some(stats) => serde_json::json!({
            "available": stats.available,
            "loaded": stats.loaded,
        }),
        None => serde_json::Value::Null,
    }
}

/// `hobereau build` (HM-30 A1/A2): compiles, links and assembles the
/// fixture app through the fake tools on Linux — with a no-change rebuild
/// performing zero tool invocations (the journal proves it: every real
/// invocation is a `tool_exec` event through the driver seam).
///
/// # Errors
///
/// [`CliError::Failure`] with the workspace crates' diagnostics, or
/// [`CliError::Orchestration`] (`HBR-0902`) for wiring failures.
pub fn build(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let mut sink = std::io::sink();
    build_selected(
        pipeline,
        &crate::query::Selection::default(),
        None,
        hbr_compile::Profile::Default,
        false,
        &mut sink,
    )
}

/// `hobereau build` over the v0.2 selection (HM-55 slice b): the project
/// selectors re-root the build at the selected project (`--workspace`/
/// `--project`/`--package`, exactly one), `--target` filters the build to
/// the named target, and the tuple (`--configuration`/`--sdk`/`--arch`/
/// `--scheme`/`--destination`) feeds the settings context the compile
/// settings resolve under and rides the report. With `--result-json PATH`
/// the final JSON object writes atomically to PATH.
///
/// # Errors
///
/// [`CliError::Usage`] for ambiguous selectors, [`CliError::Failure`] with
/// the workspace crates' diagnostics, or [`CliError::Orchestration`]
/// The build context the selection produces (HM-55 slices b+c): the
/// multi-project workspace when `--workspace PATH` selects one (`--workspace
/// PATH` walks the root for every `Package.swift` — the container shape,
/// the root need not be a package itself — binds them through the declared
/// local path dependencies and merges the target graph), otherwise the
/// single project at the selected root. The `--target` filter narrows to
/// the named target; the tuple feeds the settings context.
fn build_context_for(
    pipeline: &Pipeline,
    selection: &crate::query::Selection,
) -> CliResult<(BuildContext, Option<crate::workspace::WorkspaceSummary>)> {
    // The `--target` filter (HM-55 slice b) with the HM-122 A1 closure
    // semantics: the named target and its transitive dependencies build.
    // The single-project load scopes itself before materialization; the
    // workspace view retains the closure over the declared target edges
    // plus the resolved cross-project product edges. An unknown name is
    // the typed failure naming it (`HBR-3207`).
    let mut context = match (&selection.workspace, &selection.target) {
        (None, Some(name)) => {
            let mut context = prepare_with_scope(pipeline, Some(name))?;
            selection
                .configuration()
                .clone_into(&mut context.settings.configuration);
            context.settings.sdk = Some(selection.sdk().to_owned());
            context.settings.arch.clone_from(&selection.arch);
            return Ok((context, None));
        }
        (Some(_), _) => workspace_context(pipeline)?,
        (None, None) => prepare(pipeline)?,
    };
    if let Some(name) = &selection.target {
        let mut edges = hbr_model::declared_edges(&context.loaded.targets);
        for (dependent, deps) in &context.edges {
            edges
                .entry(dependent.clone())
                .or_default()
                .extend(deps.iter().cloned());
        }
        let closure = hbr_model::select_closure(name, &edges)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        context
            .loaded
            .targets
            .retain(|target| closure.selected.contains(&target.name));
        context
            .edges
            .retain(|dependent, _| closure.selected.contains(dependent));
        for deps in context.edges.values_mut() {
            deps.retain(|dep| closure.selected.contains(dep));
        }
    }
    selection
        .configuration()
        .clone_into(&mut context.settings.configuration);
    context.settings.sdk = Some(selection.sdk().to_owned());
    context.settings.arch.clone_from(&selection.arch);
    let summary = match &selection.workspace {
        Some(_) => {
            let env = effective_env(&pipeline.env);
            Some(crate::workspace::load_workspace(&pipeline.root, &env, &pipeline.driver)?.summary)
        }
        None => None,
    };
    Ok((context, summary))
}

/// The workspace build context: probe + fingerprint + CAS, then the
/// loaded workspace (no single-project load — the root may be a container).
fn workspace_context(pipeline: &Pipeline) -> CliResult<BuildContext> {
    let env = effective_env(&pipeline.env);
    let (layout, fingerprints, cas) = probed(pipeline, &env)?;
    let crate::workspace::LoadedWorkspace {
        loaded,
        edges,
        summary: _,
    } = crate::workspace::load_workspace(&pipeline.root, &env, &pipeline.driver)?;
    let settings = default_settings_context(&loaded, &layout);
    Ok(BuildContext {
        loaded,
        layout,
        fingerprints,
        cas,
        env,
        settings,
        edges,
    })
}

/// `hobereau build` over the v0.2 selection (HM-55 slices b+c): the
/// project selectors re-root the build at the selected project, `--target`
/// filters the build to the named target, the tuple feeds the settings
/// context the compile settings resolve under, and the report carries the
/// tuple plus the workspace summary; `--result-json PATH` writes the
/// final JSON object atomically to PATH.
///
/// # Errors
///
/// [`CliError::Usage`] for ambiguous selectors; [`CliError::Failure`] and
/// [`CliError::Orchestration`] (`HBR-0902`) ride through from the load,
/// the settings stack and the build stages, and for an unknown `--target`.
pub fn build_selected(
    pipeline: &Pipeline,
    selection: &crate::query::Selection,
    result_json: Option<&Path>,
    profile: hbr_compile::Profile,
    timing: bool,
    err: &mut dyn IoWrite,
) -> CliResult<serde_json::Value> {
    build_selected_with_cancel(
        pipeline,
        selection,
        result_json,
        profile,
        timing,
        err,
        &CancelToken::new(),
    )
}

/// [`build_selected`] with an external [`CancelToken`] (HM-108 A4): the
/// MCP server passes the token its `notifications/cancelled` handler
/// owns, so cancelling the MCP call cancels the scheduler run through the
/// real HM-13 machinery. The CLI verbs mint an uncancelled token.
///
/// # Errors
///
/// [`CliError::Usage`] for ambiguous selectors; [`CliError::Failure`] and
/// [`CliError::Orchestration`] (`HBR-0902`) ride through from the load,
/// the settings stack and the build stages, and for an unknown `--target`.
pub fn build_selected_with_cancel(
    pipeline: &Pipeline,
    selection: &crate::query::Selection,
    result_json: Option<&Path>,
    profile: hbr_compile::Profile,
    timing: bool,
    err: &mut dyn IoWrite,
    cancel: &CancelToken,
) -> CliResult<serde_json::Value> {
    build_selected_with_layer(
        pipeline,
        selection,
        result_json,
        &CliLayer {
            profile,
            overrides: &BTreeMap::new(),
        },
        timing,
        err,
        cancel,
    )
}

/// The settings-stack CLI layer one build run composes: the profile
/// preset's overrides plus the explicit `KEY=VALUE` words (HM-111), the
/// explicit ones winning (the more specific word wins).
pub struct CliLayer<'a> {
    /// The profile preset whose overrides ride the layer first.
    pub profile: hbr_compile::Profile,
    /// The explicit overrides (`hobereau xcodebuild`'s `KEY=VALUE`).
    pub overrides: &'a BTreeMap<String, String>,
}

/// [`build_selected_with_cancel`] with an explicit settings-stack CLI
/// layer (HM-111): the `hobereau xcodebuild` shim's `KEY=VALUE` overrides
/// ride the same layer the profile presets ride — composed per target
/// inside `compile_graph` via the real `target_settings_stack`, the CLI
/// layer's explicit words winning over the profile's.
///
/// # Errors
///
/// [`CliError::Usage`] for ambiguous selectors; [`CliError::Failure`] and
/// [`CliError::Orchestration`] (`HBR-0902`) ride through from the load,
/// the settings stack and the build stages, and for an unknown `--target`.
pub fn build_selected_with_layer(
    pipeline: &Pipeline,
    selection: &crate::query::Selection,
    result_json: Option<&Path>,
    layer: &CliLayer,
    timing: bool,
    err: &mut dyn IoWrite,
    cancel: &CancelToken,
) -> CliResult<serde_json::Value> {
    let root = selection.project_root(&pipeline.root)?;
    let pipeline = pipeline_at(pipeline, &root);
    // HM-60 A3: the journal opens BEFORE the scan so the `scan` phase's
    // `ts_ms` measures the workspace load. The profile overrides ride the
    // settings stack's CLI layer (HM-60 A2) — composed per target inside
    // `compile_graph` via the real `target_settings_stack`; the HM-111
    // `KEY=VALUE` overrides merge on top (the more specific word wins).
    let (build_id, journal) = open_journal(&pipeline);
    let journalled: Arc<dyn ToolDriver> = Arc::new(JournalDriver::new(
        Arc::clone(&pipeline.driver),
        Arc::clone(&journal),
    ));
    journal.emit(Event::Phase {
        phase: "scan".to_owned(),
    });
    let mut profile_overrides = layer.profile.overrides();
    for (key, value) in layer.overrides {
        profile_overrides.insert(key.clone(), value.clone());
    }
    let (context, workspace_summary) = build_context_for(&pipeline, selection)?;
    // The HM-122 A4 incremental re-plan: the build owns the per-target
    // fingerprint store (run-varying state, like `.hobereau/state` — the
    // plan dump stays pure per HM-12 A4). The diff re-plans exactly the
    // edited targets plus their transitive dependents; the counts ride
    // the build report. A missing store re-plans whole (`stored: false`).
    let previous = crate::replan::PlanFingerprints::load(&pipeline.cache_dir)
        .ok()
        .flatten();
    let fresh = crate::replan::fingerprints_of(&context.loaded.targets);
    let incremental = if let Some(previous) = &previous {
        let changed: Vec<String> = context
            .loaded
            .targets
            .iter()
            .filter(|target| {
                previous
                    .entries
                    .get(&target.name)
                    .is_none_or(|stored| stored != &fresh.entries[&target.name])
            })
            .map(|target| target.name.clone())
            .collect();
        let mut edges = hbr_model::declared_edges(&context.loaded.targets);
        for (dependent, deps) in &context.edges {
            edges
                .entry(dependent.clone())
                .or_default()
                .extend(deps.iter().cloned());
        }
        let reverse = hbr_model::dependents_edges(&edges);
        let touched = hbr_model::touched_set(&changed, &reverse);
        let skipped = context.loaded.targets.len().saturating_sub(touched.len());
        // The touched set is the re-plan decision, never a graph filter:
        // every loaded target keeps its actions (the unchanged ones
        // cache-hit — the HM-30 A2 no-change semantics), and only the
        // changed targets' keys differ, so only they and their dependents
        // recompile.
        serde_json::json!({
            "stored": true,
            "changed": changed.len(),
            "touched": touched.len(),
            "skipped": skipped,
        })
    } else {
        serde_json::json!({
            "stored": false,
            "changed": context.loaded.targets.len(),
            "touched": context.loaded.targets.len(),
            "skipped": 0,
        })
    };
    journal.emit(Event::Phase {
        phase: "compile".to_owned(),
    });
    let (graph, objects, actions) = compile_graph(
        &pipeline,
        &context,
        Arc::clone(&journalled),
        &profile_overrides,
    )?;
    progress(
        &pipeline,
        "plan",
        &format!("{} actions", graph.actions().len()),
    );
    let report = run_scheduler(
        &pipeline,
        &context,
        SchedulerRun {
            graph,
            journal: Arc::clone(&journal),
            jobs: pipeline.jobs,
            build_id: build_id.clone(),
            driver: Arc::clone(&journalled),
            cancel: cancel.clone(),
        },
    )?;
    progress(
        &pipeline,
        "compile",
        &format!("ran {} cached {}", report.ran, report.cached),
    );
    if report.is_success() {
        materialize_objects(&pipeline, &context, &objects)?;
    }
    if !report.is_success() {
        // HM-108 A4: an externally cancelled run is a first-class
        // outcome — the MCP caller reads the cancelled count out of the
        // report, not a generic failure. The CLI verbs own a fresh
        // uncancelled token and never enter this arm.
        if cancel.is_cancelled() {
            return Ok(serde_json::json!({
                "command": "build",
                "build_id": build_id.as_str(),
                "journal": pipeline.cache_dir.join("journals").join(format!("{}.ndjson", build_id.as_str())).display().to_string(),
                "ran": report.ran,
                "cached": report.cached,
                "skipped": report.skipped,
                "cancelled": report.cancelled,
                "failed": report.failed,
                "targets": [],
                "profile": layer.profile.as_str(),
                "verdict": "cancelled",
            }));
        }
        let diagnostic = report.diagnostics.first().cloned().unwrap_or_else(|| {
            Diagnostic::new(
                Code::new(902),
                "the build failed",
                "inspect the journal for the failing action",
            )
        });
        return Err(CliError::Failure(diagnostic));
    }
    if pipeline.verify_cas {
        verify_cached_compile_actions(
            &pipeline,
            &context,
            &actions,
            build_id.as_str(),
            &journalled,
        )?;
    }
    journal.emit(Event::Phase {
        phase: "link".to_owned(),
    });
    let linked = link_targets(&pipeline, &context, &journal, &objects, &journalled)?;
    journal.emit(Event::Phase {
        phase: "bundle".to_owned(),
    });
    let bundled = bundle_targets(&pipeline, &context, &journal, &linked)?;
    // HM-60 A3: the `sign` phase brackets the code-signing stage. Phase-1
    // bundles carry no ad-hoc signing on Linux (the macOS-only codesign
    // action is HM-69's T3 territory); the phase boundary still emits so
    // `build --timing` reports the five documented phases.
    journal.emit(Event::Phase {
        phase: "sign".to_owned(),
    });
    let signed = sign_targets(&pipeline, &context, &journal, bundled)?;
    // The fingerprints store covers the loaded closure (computed before
    // the re-plan retain): the next build's diff sees the untouched
    // targets as unchanged. A failed store is observational (the next
    // build re-plans whole), never a wrong build.
    if let Err(error) = fresh.store(&pipeline.cache_dir) {
        journal.emit(Event::Diagnostic {
            action_id: String::new(),
            code: error.diagnostic().code().to_string(),
            message: error.diagnostic().message().to_owned(),
        });
    }
    let mut value = build_result_json(
        (&build_id, journal.path()),
        &report,
        &signed,
        selection,
        layer.profile,
        &incremental,
        workspace_summary,
    );
    // HM-60 A3: `build --timing` reads the journal and renders the
    // per-phase breakdown. The breakdown is also attached to the build
    // JSON under the `timing` key (machine-readable) and rendered to
    // stderr (human). The journal is read from disk after the last emit
    // so the `ts_ms` stamps are settled. The timing object is attached
    // BEFORE the `--result-json` file is written so the file and the
    // `--json` stdout carry the identical object (HM-55 slice b's
    // `b_build_result_json_writes_the_final_object` pin).
    attach_timing(&journal, timing, &mut value, err);
    if let Some(path) = result_json {
        write_atomic(path, value.to_string().as_bytes()).map_err(|error| {
            CliError::Orchestration {
                detail: format!(
                    "the result file is unwritable: {}",
                    error.diagnostic().message()
                ),
            }
        })?;
    }
    Ok(value)
}

/// The `build` command's result JSON (HM-55 slice b + HM-60 A2 `profile`):
/// the build id, journal path, run/cache counts, per-target output
/// summaries, the selection tuple, the profile name, and the workspace
/// summary. Extracted from `build_selected` to keep the build path under
/// the clippy line budget.
fn build_result_json(
    // The (build id, journal path) pair rides together to keep the
    // builder under the clippy argument budget.
    ids: (&BuildId, &Path),
    report: &hbr_graph::RunReport,
    signed: &[TargetOutputs],
    selection: &crate::query::Selection,
    profile: hbr_compile::Profile,
    incremental: &serde_json::Value,
    workspace_summary: Option<crate::workspace::WorkspaceSummary>,
) -> serde_json::Value {
    let (build_id, journal_path) = ids;
    serde_json::json!({
        "command": "build",
        "build_id": build_id.as_str(),
        "journal": journal_path.display().to_string(),
        "ran": report.ran,
        "cached": report.cached,
        "cancelled": report.cancelled,
        "incremental": incremental,
        "targets": target_output_summaries(signed),
        "selection": selection_json(selection),
        "profile": profile.as_str(),
        "workspace": workspace_summary.map(|summary| {
            serde_json::json!({
                "projects": summary.projects,
                "targets": summary
                    .targets
                    .iter()
                    .map(|target| {
                        serde_json::json!({
                            "name": target.name,
                            "project": target.project,
                            "product": target.product,
                        })
                    })
                    .collect::<Vec<serde_json::Value>>(),
                "order": summary.order,
            })
        }),
    })
}

/// The HM-60 A3 timing tail: reads the journal, renders the breakdown to
/// stderr when `--timing` is set, and attaches the `timing` object to the
/// build JSON. Extracted from `build_selected` to keep the build path
/// under the clippy line budget.
fn attach_timing(
    journal: &Journal,
    timing: bool,
    value: &mut serde_json::Value,
    err: &mut dyn IoWrite,
) {
    let breakdown = crate::timing::read_breakdown(journal.path()).unwrap_or_default();
    if timing {
        let rendered = crate::timing::render_breakdown(&breakdown);
        if !rendered.is_empty() {
            let _ = writeln!(err, "{rendered}");
        }
    }
    if !breakdown.is_empty()
        && let Some(obj) = value.as_object_mut()
    {
        obj.insert(
            "timing".to_owned(),
            crate::timing::breakdown_json(&breakdown),
        );
    }
}

/// The selection tuple the v0.2 build report carries (HM-55 slice b): the
/// flags exactly as typed — deterministic output never canonicalizes a
/// path — with the resolved `Debug`/`macosx` defaults filled in.
fn selection_json(selection: &crate::query::Selection) -> serde_json::Value {
    serde_json::json!({
        "workspace": selection.workspace,
        "project": selection.project,
        "package": selection.package,
        "scheme": selection.scheme,
        "target": selection.target,
        "configuration": selection.configuration(),
        "sdk": selection.sdk(),
        "destination": selection.destination,
        "arch": selection.arch,
    })
}

/// The `hbr_model::Project` view the settings stack composes against: the
/// manifest's project name with the loaded targets. The phase-1 manifest
/// carries no project settings section, so the project layer is empty
/// (the same view `show-settings` resolves through).
fn project_view(loaded: &LoadedProject) -> hbr_model::Project {
    hbr_model::Project {
        name: loaded.manifest.project.name.clone(),
        targets: loaded.targets.clone(),
        settings: loaded.project_settings.clone(),
        provenance: None,
    }
}

/// The target names in dependency-first order (HM-55 A3): a target
/// lists after every target its merged edges name; ties resolve by name.
fn target_order(targets: &[Target], edges: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let names: BTreeSet<String> = targets.iter().map(|target| target.name.clone()).collect();
    let mut remaining_deps: BTreeMap<String, usize> = names
        .iter()
        .map(|name| {
            let count = edges.get(name).map_or(0, |deps| {
                deps.iter().filter(|dep| names.contains(*dep)).count()
            });
            (name.clone(), count)
        })
        .collect();
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (dependent, deps) in edges {
        if !names.contains(dependent) {
            continue;
        }
        for dep in deps {
            if names.contains(dep) {
                dependents
                    .entry(dep.clone())
                    .or_default()
                    .push(dependent.clone());
            }
        }
    }
    let mut ready: BTreeSet<String> = remaining_deps
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(name, _)| name.clone())
        .collect();
    let mut ordered = Vec::with_capacity(names.len());
    while let Some(name) = ready.pop_first() {
        ordered.push(name.clone());
        remaining_deps.remove(&name);
        if let Some(children) = dependents.get(&name) {
            for dependent in children {
                if let Some(count) = remaining_deps.get_mut(dependent) {
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent.clone());
                    }
                }
            }
        }
    }
    if ordered.len() < names.len() {
        for name in names {
            if !ordered.contains(&name) {
                ordered.push(name);
            }
        }
    }
    ordered
}

/// The per-target compile plans in dependency-first order (HM-55 A3): a
/// target's plan lists after every target its resolved edges name; ties
/// resolve by target name (deterministic, no insertion-order artifacts).
fn ordered_plans(
    planned: &mut Vec<(String, hbr_compile::TargetCompilePlan)>,
    edges: &BTreeMap<String, Vec<String>>,
) -> Vec<(String, hbr_compile::TargetCompilePlan)> {
    let names: BTreeSet<String> = planned.iter().map(|(name, _)| name.clone()).collect();
    let mut remaining_deps: BTreeMap<String, usize> = names
        .iter()
        .map(|name| {
            let count = edges.get(name).map_or(0, |deps| {
                deps.iter().filter(|dep| names.contains(*dep)).count()
            });
            (name.clone(), count)
        })
        .collect();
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
    let mut ready: BTreeSet<String> = remaining_deps
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(name, _)| name.clone())
        .collect();
    let mut ordered = Vec::with_capacity(planned.len());
    while let Some(name) = ready.pop_first() {
        if let Some(index) = planned.iter().position(|(candidate, _)| candidate == &name) {
            let (_, plan) = planned.remove(index);
            ordered.push((name.clone(), plan));
        }
        remaining_deps.remove(&name);
        if let Some(children) = dependents.get(&name) {
            for dependent in children {
                if let Some(count) = remaining_deps.get_mut(dependent) {
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent.clone());
                    }
                }
            }
        }
    }
    // The workspace loader refuses cycles before this runs; leftovers
    // (an edge naming a target outside this build) append by name so the
    // order stays defined.
    if !planned.is_empty() {
        planned.sort_by(|a, b| a.0.cmp(&b.0));
        ordered.append(planned);
    }
    ordered
}

/// The ordering decorator (HM-55 A3): delegates everything to the inner
/// compile action and appends the dependency targets' action ids to its
/// declared deps, so the scheduler settles the dependency's actions
/// before this one starts. The cache identity (`key`/`preimage`) is
/// untouched — ordering is not a cache input.
struct DepOrderedAction {
    inner: Arc<dyn Action>,
    extra: Vec<ActionId>,
    merged_deps: Vec<ActionId>,
}

impl DepOrderedAction {
    /// Wraps `inner` with the dependency targets' action ids (deduped).
    fn new(inner: Arc<dyn Action>, extra: Vec<ActionId>) -> Self {
        let mut merged_deps = inner.deps().to_vec();
        for dep in &extra {
            if !merged_deps.contains(dep) {
                merged_deps.push(dep.clone());
            }
        }
        Self {
            inner,
            extra,
            merged_deps,
        }
    }
}

impl Action for DepOrderedAction {
    fn id(&self) -> ActionId {
        self.inner.id()
    }

    fn kind(&self) -> ActionKind {
        self.inner.kind()
    }

    fn key(&self) -> ActionKey {
        self.inner.key()
    }

    fn preimage(&self) -> Option<KeyPreimage> {
        self.inner.preimage()
    }

    fn depfile(&self) -> Option<PathToken> {
        self.inner.depfile()
    }

    fn deps(&self) -> &[ActionId] {
        &self.merged_deps
    }

    fn inputs(&self) -> Vec<ActionInput> {
        self.inner.inputs()
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        self.inner.outputs()
    }

    fn weight(&self) -> ActionWeight {
        self.inner.weight()
    }

    fn cost_hint(&self) -> u64 {
        self.inner.cost_hint()
    }

    fn may_expand(&self) -> bool {
        self.inner.may_expand()
    }

    fn expand(&self, ctx: &ExecCtx) -> Vec<Arc<dyn Action>> {
        // The expanded batch re-wraps: the expansion's actions keep the
        // same cross-target ordering edges.
        self.inner
            .expand(ctx)
            .into_iter()
            .map(|action| {
                Arc::new(DepOrderedAction::new(action, self.extra.clone())) as Arc<dyn Action>
            })
            .collect()
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.inner.run(ctx)
    }
}

/// `hobereau clean`: removes `<repo>/build` and `<repo>/.hobereau`; the
/// global cache is never touched.
///
/// # Errors
///
/// [`CliError::CleanFailed`] (`HBR-0904`) when a removal fails.
pub fn clean(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let mut removed = Vec::new();
    for relative in ["build", ".hobereau"] {
        let path = pipeline.root.join(relative);
        if !path.exists() {
            continue;
        }
        std::fs::remove_dir_all(&path).map_err(|error| CliError::CleanFailed {
            detail: format!("cannot remove {}: {error}", path.display()),
        })?;
        removed.push(relative);
    }
    Ok(serde_json::json!({
        "command": "clean",
        "removed": removed,
    }))
}

/// `hobereau cache stats` (HM-10's stats API at the CLI level): the blob
/// count and byte total of the content-addressed store.
///
/// # Errors
///
/// [`CliError::CacheFailed`] (`HBR-0906`) when the store cannot be opened
/// or walked.
pub fn cache_stats(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let cas = open_cas(pipeline)?;
    let stats = cas.stats().map_err(|error| CliError::CacheFailed {
        detail: error.to_string(),
    })?;
    Ok(serde_json::json!({
        "command": "cache",
        "subcommand": "stats",
        "cache_dir": pipeline.cache_dir.display().to_string(),
        "blobs": stats.blobs,
        "bytes": stats.bytes,
    }))
}

/// `hobereau cache gc` (HM-10's mark-sweep at the CLI level): the roots
/// are the per-repo state's declared action keys and output digests plus
/// every content digest an action-cache manifest references; every other
/// blob is swept. Unparseable state records are skipped — corrupt state
/// is never trusted (HM-15 A4).
///
/// # Errors
///
/// [`CliError::CacheFailed`] (`HBR-0906`) when the store, state or
/// manifests cannot be read, or a sweep fails.
pub fn cache_gc(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let cas = open_cas(pipeline)?;
    let (action_roots, content_roots) = gc_roots(pipeline)?;
    // One combined pass: the per-family sweeps each remove every blob
    // outside their own marks (the families are indistinguishable by blob
    // name), so the union mark set is the only safe composition —
    // `CasStore::mark_sweep_all` (hbr-cas).
    let report = cas
        .mark_sweep_all(&action_roots, &content_roots)
        .map_err(|error| CliError::CacheFailed {
            detail: error.to_string(),
        })?;
    Ok(serde_json::json!({
        "command": "cache",
        "subcommand": "gc",
        "removed_blobs": report.removed_blobs,
        "removed_meta": report.removed_meta,
        "kept_blobs": report.kept_blobs,
    }))
}

/// `hobereau cache verify` (HM-10's verify at the CLI level): every
/// content blob an action-cache manifest references is re-hashed against
/// its name; a mismatch is quarantined.
///
/// # Errors
///
/// [`CliError::CacheFailed`] (`HBR-0906`) when the store or a manifest
/// cannot be read.
pub fn cache_verify(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let cas = open_cas(pipeline)?;
    let digests = manifest_content_digests(pipeline)?;
    let report = cas
        .verify(&digests)
        .map_err(|error| CliError::CacheFailed {
            detail: error.to_string(),
        })?;
    Ok(serde_json::json!({
        "command": "cache",
        "subcommand": "verify",
        "verified": report.verified,
        "quarantined": report.quarantined,
    }))
}

/// Opens the CAS under the pipeline's cache root. Under `--chaos` the
/// store's write path consults the plan's fault hook (HM-119): the
/// scheduled partial writes and disk-fulls land through the real write
/// seam, and the same hook reports what fired after the run.
fn open_cas(pipeline: &Pipeline) -> CliResult<Arc<CasStore>> {
    let opened = CasStore::open(&pipeline.cache_dir);
    let store = match (&pipeline.chaos, opened) {
        (Some(plan), Ok(store)) => {
            let seam: Arc<dyn hbr_cas::sim::WriteFaultHook> = {
                let seam: Arc<hbr_cas::sim::ChaosFaultHook> = Arc::clone(&plan.hook);
                seam
            };
            store.with_fault_hook(seam)
        }
        (_, Ok(store)) => store,
        (_, Err(error)) => {
            return Err(CliError::CacheFailed {
                detail: error.to_string(),
            });
        }
    };
    Ok(Arc::new(store))
}

/// The gc roots: the per-repo state's declared keys and output digests
/// (when a state store exists) plus every action-cache manifest's entry
/// digests.
fn gc_roots(pipeline: &Pipeline) -> CliResult<(Vec<ActionKey>, Vec<Digest>)> {
    let mut actions = Vec::new();
    let mut contents = Vec::new();
    let state_dir = pipeline.root.join(".hobereau").join("state");
    if state_dir.is_dir() {
        let state =
            StateStore::open(&state_dir).map_err(|error| CliError::Failure(error.diagnostic()))?;
        let loaded = state.load();
        for record in loaded.records.values() {
            if let Ok(key) = record.declared_key.parse::<ActionKey>() {
                actions.push(key);
            }
            if let Ok(digest) = record.output_digest.parse::<Digest>() {
                contents.push(digest);
            }
        }
    }
    contents.extend(manifest_content_digests(pipeline)?);
    Ok((actions, contents))
}

/// Every content digest the action-cache manifests reference: one
/// manifest per action key under `<cache>/ac/v1/<2-hex>/<hex>`, walked
/// sorted; unreadable files are skipped (a manifest that cannot be parsed
/// is a cache miss to its consumers too).
fn manifest_content_digests(pipeline: &Pipeline) -> CliResult<Vec<Digest>> {
    let cache = ActionCache::open(&pipeline.cache_dir).map_err(|error| CliError::CacheFailed {
        detail: error.to_string(),
    })?;
    let mut digests = Vec::new();
    let Ok(tokens) = hbr_fs::walk_sorted(cache.root()) else {
        return Ok(digests);
    };
    for token in tokens {
        let path = cache.root().join(token.as_path());
        if !path.is_file() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(manifest) = serde_json::from_str::<OutputManifest>(&text) {
            digests.extend(manifest.entries().iter().map(|entry| entry.digest));
        }
    }
    Ok(digests)
}

/// Loads the project, probes the toolchain, fingerprints it and opens the
/// CAS. Shared by the plan-side commands (`plan`, `graph`) and the build.
pub(crate) fn prepare(pipeline: &Pipeline) -> CliResult<BuildContext> {
    prepare_with_scope(pipeline, None)
}

/// [`prepare`] with the HM-122 A1 scope: when `request` names a target,
/// the single-project load selects the target's transitive closure before
/// materialization (the instrumented count rides
/// [`LoadedProject::load_stats`]).
///
/// # Errors
///
/// [`CliError::ManifestInvalid`] for an invalid manifest;
/// [`CliError::Orchestration`] (`HBR-0902`) for probe, load or CAS
/// failures.
pub(crate) fn prepare_with_scope(
    pipeline: &Pipeline,
    request: Option<&str>,
) -> CliResult<BuildContext> {
    let env = effective_env(&pipeline.env);
    let loaded =
        load_project_with_dependencies_scoped(&pipeline.root, &env, &pipeline.driver, request)?;
    let (layout, fingerprints, cas) = probed(pipeline, &env)?;
    let settings = default_settings_context(&loaded, &layout);
    Ok(BuildContext {
        loaded,
        layout,
        fingerprints,
        cas,
        env,
        settings,
        edges: BTreeMap::new(),
    })
}

/// The probe + fingerprint + CAS stage both prepares share (the
/// workspace build reuses it without the single-project load).
fn probed(
    pipeline: &Pipeline,
    env: &BTreeMap<String, String>,
) -> CliResult<(ToolchainLayout, Fingerprints, Arc<CasStore>)> {
    let layout = probe(env, pipeline.driver.as_ref())
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    // The stat-guided probe cache (HM-16): the toolchain and SDK trees are
    // gigabytes on a real Xcode install, so a cold hash of both on every
    // command costs seconds. The cache keys each file by its stat
    // signature, so a warm probe re-hashes only what moved.
    let meta_dir = pipeline.cache_dir.join("toolchain-meta");
    let _ = std::fs::create_dir_all(&meta_dir);
    // The identity stamp's short-circuit (HM-16 A2, the corpus's warm half):
    // the stamp content-hashes the files an Xcode install rewrites, so a
    // matching stamp reuses the previous tree fingerprints and walks
    // NOTHING (a 36k-file walk per command measured ~450 ms pre-stamp).
    // A missing, corrupt or mismatched memo is the cold walk below.
    let stamp = hbr_toolchain::layout_stamp(&layout);
    if let Some(memo) = hbr_toolchain::load_fingerprint_memo(&meta_dir)
        && memo.stamp == stamp
    {
        let cas = open_cas(pipeline)?;
        return Ok((layout, memo.fingerprints, cas));
    }
    let cache = hbr_toolchain::ProbeCache::open(&meta_dir);
    let fingerprints = hbr_toolchain::fingerprint_cached(&layout, &cache)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    // A failed persist only costs re-hashes on the next probe.
    let _ = cache.persist();
    let _ = hbr_toolchain::store_fingerprint_memo(
        &meta_dir,
        &hbr_toolchain::FingerprintMemo {
            stamp,
            fingerprints: fingerprints.clone(),
        },
    );
    let cas = open_cas(pipeline)?;
    Ok((layout, fingerprints, cas))
}

/// The phase-1 settings context (HM-55 slice b): the `Debug`/`macosx`
/// tuple the selection-less commands resolve under; the v0.2 build
/// overwrites it from the selection flags.
fn default_settings_context(
    loaded: &LoadedProject,
    layout: &hbr_toolchain::ToolchainLayout,
) -> hbr_model::SettingsContext {
    hbr_model::SettingsContext {
        project_name: loaded.manifest.project.name.clone(),
        target_name: String::new(),
        configuration: "Debug".to_owned(),
        platform: hbr_model::Platform::MacOs,
        sdk: Some("macosx".to_owned()),
        sdk_version: probed_sdk_version(layout),
        arch: None,
    }
}

/// The probed SDK's version string (the `SDK_VERSION*` builtins' input):
/// the SDK probe's own `Version` (`"26.4"`), never invented when the SDK
/// is absent or its settings do not parse.
fn probed_sdk_version(layout: &hbr_toolchain::ToolchainLayout) -> Option<String> {
    let root = layout.sdk_root.as_deref()?;
    hbr_toolchain::Sdk::open("macosx", root)
        .settings()
        .ok()?
        .version
        .clone()
}

/// The pipeline re-rooted at the selection's project root (HM-55 slice b):
/// every field carries over, the worktree root moves — the build outputs
/// and the `.hobereau` state land under the selected project, the cache
/// stays where the config resolved it.
fn pipeline_at(pipeline: &Pipeline, root: &Path) -> Pipeline {
    Pipeline {
        root: root.to_path_buf(),
        driver: Arc::clone(&pipeline.driver),
        env: pipeline.env.clone(),
        jobs: pipeline.jobs,
        cache_dir: pipeline.cache_dir.clone(),
        backend: pipeline.backend,
        verify_cas: pipeline.verify_cas,
        swift_incremental: pipeline.swift_incremental,
        progress: pipeline.progress.clone(),
        chaos: pipeline.chaos.clone(),
        unstable_features: pipeline.unstable_features.clone(),
    }
}

/// The compiled workspace state: the action graph, the per-target object
/// entries (the link stage's inputs) and the actions themselves (the
/// `--verify-cas` re-run evidence).
type CompiledWorkspace = (ActionGraph, Vec<ObjectEntry>, Vec<Arc<dyn Action>>);

/// Builds the compile-action graph for every target (HM-25) over `driver`
/// — the journalled wrapper during a build, the pipeline driver for plan
/// — and returns it with the per-target object entries and the actions.
/// `cli_overrides` is the settings stack's CLI layer (HM-60 A2: the
/// `--profile dev-loop` preset rides here; the `plan`/`graph` callers pass
/// an empty map).
pub(crate) fn compile_graph(
    pipeline: &Pipeline,
    context: &BuildContext,
    driver: Arc<dyn ToolDriver>,
    cli_overrides: &BTreeMap<String, String>,
) -> CliResult<CompiledWorkspace> {
    let config = CompileConfig {
        root: pipeline.root.clone(),
        build_dir_prefix: None,
        driver,
        toolchain_fingerprint: context.fingerprints.toolchain.clone(),
        sdk_fingerprint: context.fingerprints.sdk.clone(),
        // The probed SDK root reaches the compile argv: without `-sdk`
        // swiftc cannot load the standard library for the target triple.
        sdk_root: context.layout.sdk_root.clone(),
        sdk: None,
        settings_stack: None,
        // HM-44 A4: the toolchain plugins come from the real probe — the
        // same layout the fingerprint rode.
        toolchain_plugins: hbr_compile::discover_toolchain_plugins(&context.layout),
        link_backend: match pipeline.backend {
            hbr_link::BackendConfig::Peregrine => hbr_compile::LinkBackend::Peregrine,
            hbr_link::BackendConfig::Ld64 => hbr_compile::LinkBackend::Ld64,
            // The §5.5 auto policy cannot prove its backend at compile
            // plan time; the flags catalog refuses LTO under it (HM-45 A3).
            hbr_link::BackendConfig::Auto => hbr_compile::LinkBackend::Auto,
        },
        toolchain_dir: Some(context.layout.toolchain_dir.clone()),
        swift_incremental: pipeline.swift_incremental,
        // The §6 constructed PATH leads with the resolved toolchain's
        // `usr/bin` (the xcodebuild parity: bare `swiftc` resolves to the
        // probed toolchain, then the system paths) — HM-56: the real
        // binary's tool children must resolve the probed tools, which a
        // bare `/usr/bin:/bin` cannot do on a host without Xcode.
        env_path: format!(
            "{}:/usr/bin:/bin",
            context.layout.toolchain_dir.join("usr/bin").display()
        ),
        platform: "macos".to_owned(),
        min_os: context.loaded.manifest.project.min_os.clone(),
        destination: None,
        arch: None,
        // HM-25 A1: pass one fills the per-target swift-module closure on
        // the cloned config below.
        swift_module_closure: Vec::new(),
        jobs: pipeline.jobs,
    };
    let mut graph = ActionGraph::default();
    let mut objects = Vec::new();
    let mut actions: Vec<Arc<dyn Action>> = Vec::new();
    // The canonical settings stack composes per target (HM-55 slice b):
    // platform defaults, the hermetic builtins of the selection's tuple,
    // the project and target layers, then the (empty) CLI layer — the
    // same composition `show-settings` resolves through.
    let project = project_view(&context.loaded);
    // Pass one: plan every target, remembering its action ids (the
    // cross-target edges of HM-55 A3 reference them).
    let mut planned: Vec<(String, hbr_compile::TargetCompilePlan)> = Vec::new();
    // The merged target graph (HM-55 A3, the intra-project half the
    // 24-module corpus exposed): the manifest's OWN declared edges compose
    // with the cross-project workspace edges, so a module never compiles
    // before the modules it imports and the swift search path carries the
    // whole dependency closure (HM-25 A1). Cross-project edges extend
    // (never replace) the declared ones.
    let mut set_edges = hbr_model::declared_edges(&context.loaded.targets);
    for (dependent, deps) in &context.edges {
        set_edges
            .entry(dependent.clone())
            .or_default()
            .extend(deps.iter().cloned());
    }
    let ordering_edges: BTreeMap<String, Vec<String>> = set_edges
        .iter()
        .map(|(name, deps)| (name.clone(), deps.iter().cloned().collect()))
        .collect();
    // HM-55: SwiftPM `.macro` targets are compiler-plugin executables —
    // they build as host tools first, then their consumers carry
    // `-load-plugin-executable` (HM-44 A1). The planning pass walks the
    // target graph dependency-first so each macro sees its compiled
    // dependency closure and each consumer sees the macro's action key.
    let trust = hbr_compile::MacroTrust::from_manifest(&context.loaded.manifest);
    let target_by_name: BTreeMap<&str, &Target> = context
        .loaded
        .targets
        .iter()
        .map(|target| (target.name.as_str(), target))
        .collect();
    let mut plans: BTreeMap<String, hbr_compile::TargetCompilePlan> = BTreeMap::new();
    let mut macro_plugins: BTreeMap<String, Vec<hbr_compile::MacroPluginInput>> = BTreeMap::new();
    for name in target_order(&context.loaded.targets, &ordering_edges) {
        let Some(target) = target_by_name.get(name.as_str()).copied() else {
            continue;
        };
        let mut context_settings = context.settings.clone();
        context_settings.target_name.clone_from(&target.name);
        let stack =
            hbr_model::target_settings_stack(&project, target, &context_settings, cli_overrides);
        let mut config = config.clone();
        config.settings_stack = Some(stack);
        // HM-25 A1: the target's transitive swift-module closure rides the
        // config — swiftc_action renders the direct deps' dirs first, then
        // the closure's, so two-level imports resolve through the search
        // path. Swift-module dirs only: a C-only dependency contributes no
        // searchable swiftmodule.
        let closure = hbr_model::select_closure(&target.name, &set_edges)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        config.swift_module_closure = closure
            .selected
            .iter()
            .filter(|name| {
                name.as_str() != target.name
                    && context
                        .loaded
                        .targets
                        .iter()
                        .any(|loaded| loaded.name == **name && swift_target(loaded))
            })
            .map(|name| {
                context
                    .loaded
                    .targets
                    .iter()
                    .find(|loaded| loaded.name == **name)
                    .map_or_else(
                        || hbr_model::swift_module_name(name),
                        hbr_compile::target_module_name,
                    )
            })
            .collect();
        if target.product == hbr_model::Product::Macro {
            let package = target
                .settings
                .get("SWIFT_PACKAGE_IDENTITY")
                .or_else(|| target.settings.get("SWIFT_PACKAGE_NAME"))
                .cloned()
                .unwrap_or_else(|| context.loaded.manifest.project.name.clone());
            let mut dependencies = Vec::new();
            for dep in &closure.selected {
                if dep == &target.name {
                    continue;
                }
                let Some(dep_plan) = plans.get(dep) else {
                    continue;
                };
                let search_dir = if target_by_name
                    .get(dep.as_str())
                    .is_some_and(|dep_target| swift_target(dep_target))
                {
                    format!("build/{dep}")
                } else {
                    String::new()
                };
                dependencies.push(hbr_compile::MacroDependency {
                    module: dep.clone(),
                    search_dir,
                    objects: dep_plan
                        .objects
                        .iter()
                        .map(|object| object.path.clone())
                        .collect(),
                    keys: dep_plan.actions.iter().map(|action| action.key()).collect(),
                    action_ids: dep_plan.actions.iter().map(|action| action.id()).collect(),
                });
            }
            let action =
                hbr_compile::macro_target_action(&config, target, &package, dependencies, &trust)
                    .map_err(|error| CliError::Failure(error.diagnostic()))?;
            macro_plugins.insert(
                target.name.clone(),
                vec![hbr_compile::MacroPluginInput {
                    module: target.name.clone(),
                    executable: format!("build/macros/{}/{}", target.name, target.name),
                    key: action.key(),
                }],
            );
            let plan = hbr_compile::TargetCompilePlan {
                actions: vec![Arc::new(action) as Arc<dyn Action>],
                objects: Vec::new(),
                notices: Vec::new(),
            };
            plans.insert(target.name.clone(), plan.clone());
            planned.push((target.name.clone(), plan));
            continue;
        }
        let plugins: Vec<hbr_compile::MacroPluginInput> = closure
            .selected
            .iter()
            .filter_map(|dep| macro_plugins.get(dep))
            .flatten()
            .cloned()
            .collect();
        let plan = hbr_compile::target_compile_plan_with_plugins(&config, target, &plugins)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        plans.insert(target.name.clone(), plan.clone());
        planned.push((target.name.clone(), plan));
    }
    // Pass two: add the actions to the graph in dependency-first order
    // (deterministic), wrapping a dependent target's actions so the
    // scheduler settles its dependency targets' actions first (HM-55 A3:
    // the graph carries the merged declared + cross-project edges, not
    // insertion order).
    let action_ids: BTreeMap<String, Vec<ActionId>> = planned
        .iter()
        .map(|(name, plan)| {
            (
                name.clone(),
                plan.actions.iter().map(|action| action.id()).collect(),
            )
        })
        .collect();
    for (name, plan) in ordered_plans(&mut planned, &ordering_edges) {
        let extra: Vec<ActionId> = ordering_edges
            .get(&name)
            .map(|deps| {
                deps.iter()
                    .filter_map(|dep| action_ids.get(dep))
                    .flat_map(|ids| ids.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        for action in plan.actions {
            let action: Arc<dyn Action> = if extra.is_empty() {
                action
            } else {
                Arc::new(DepOrderedAction::new(action, extra.clone()))
            };
            actions.push(Arc::clone(&action));
            graph
                .add(action)
                .map_err(|error| CliError::Failure(error.diagnostic()))?;
        }
        // The declared object artifacts ride the plan (HM-25): one entry
        // per swift object (the module action's bundle payload decodes per
        // object) and one per clang object.
        for artifact in plan.objects {
            objects.push(ObjectEntry {
                target_name: name.clone(),
                out_rel: artifact.path,
                key: artifact.key,
                bundle: artifact.module_bundle,
            });
        }
    }
    Ok((graph, objects, actions))
}

/// Whether the target compiles swift sources — its `build/<module>` dir
/// carries a swiftmodule and belongs on the HM-25 `-I` search path (a
/// C-only dependency contributes no searchable module).
fn swift_target(target: &Target) -> bool {
    target.sources.iter().any(|source| {
        std::path::Path::new(source)
            .extension()
            .is_some_and(|extension| extension == "swift")
    })
}

/// The link stage's per-target result: target name, binary digest and the
/// executable's repo-relative path.
type LinkedTarget = (String, String, String);

/// The per-target link shape for `plan`: output path, backend policy and
/// input count. Digests do not exist at plan time (no object has run), so
/// the shape reports the deterministic output and the compile plan's
/// object count — the same objects `build` will link.
fn link_shapes(
    pipeline: &Pipeline,
    context: &BuildContext,
    objects: &[ObjectEntry],
) -> CliResult<Vec<serde_json::Value>> {
    let mut shapes = Vec::new();
    for target in &context.loaded.targets {
        if target.product.to_string() != "Application" {
            continue;
        }
        let inputs = objects
            .iter()
            .filter(|entry| entry.target_name == target.name)
            .count();
        if inputs == 0 {
            return Err(CliError::Orchestration {
                detail: format!("target {} has no objects to link", target.name),
            });
        }
        shapes.push(serde_json::json!({
            "target": target.name,
            "output": format!("build/bin/{}", target.name),
            "backend": pipeline.backend.as_str(),
            "inputs": inputs,
        }));
    }
    Ok(shapes)
}

/// The target with the bundle-relevant settings expanded through the
/// canonical settings stack: `INFOPLIST_FILE`, `INFOPLIST_KEY_*`,
/// `PRODUCT_BUNDLE_IDENTIFIER`, the version keys and the device family
/// arrive from xcconfigs as raw templates (`$(TARGET_NAME)/Info.plist`)
/// and the bundle stage consumes the resolved values.
fn resolved_bundle_target(context: &BuildContext, target: &Target) -> CliResult<Target> {
    let project = project_view(&context.loaded);
    let mut context_settings = context.settings.clone();
    context_settings.target_name.clone_from(&target.name);
    let cli = BTreeMap::new();
    let stack = hbr_model::target_settings_stack(&project, target, &context_settings, &cli);
    let wanted = |key: &str| {
        key == "INFOPLIST_FILE"
            || key.starts_with("INFOPLIST_KEY_")
            || matches!(
                key,
                "PRODUCT_BUNDLE_IDENTIFIER"
                    | "PRODUCT_NAME"
                    | "MARKETING_VERSION"
                    | "CURRENT_PROJECT_VERSION"
                    | "TARGETED_DEVICE_FAMILY"
            )
    };
    let mut keys = BTreeSet::new();
    for layer in stack.layers() {
        for key in layer.values().keys() {
            if !key.contains('[') && wanted(key) {
                keys.insert(key.clone());
            }
        }
    }
    let mut settings = BTreeMap::new();
    for key in keys {
        if let Some(value) = stack
            .resolve_for(&key, &context_settings)
            .map_err(|error| CliError::Failure(error.diagnostic()))?
        {
            settings.insert(key, value);
        }
    }
    let mut resolved = target.clone();
    resolved.settings = settings;
    Ok(resolved)
}

/// The per-target bundle shape for `plan`: the app dir, resource count
/// and Info.plist digest, computed from the real plan construction.
fn bundle_shapes(pipeline: &Pipeline, context: &BuildContext) -> CliResult<Vec<serde_json::Value>> {
    let mut shapes = Vec::new();
    for target in &context.loaded.targets {
        if target.product.to_string() != "Application" {
            continue;
        }
        let executable = format!("build/bin/{}", target.name);
        let resolved = resolved_bundle_target(context, target)?;
        let plan = BundlePlan::for_target_in_workspace(
            &resolved,
            executable.clone(),
            &pipeline.root,
            None,
        )
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
        shapes.push(serde_json::json!({
            "target": target.name,
            "app_dir": format!("build/{}", plan.app_dir_name()),
            "resources": plan.resources.len(),
            "info_plist_digest": plan
                .info_plist
                .digest_hex()
                .map_err(|error| CliError::Failure(error.diagnostic()))?,
        }));
    }
    Ok(shapes)
}

/// The HM-119 chaos plan the `--chaos` flag installs on a build: the
/// seed the fault schedule derives from and the hook the CAS write path
/// consults. The schedule itself is derived at scheduler time from the
/// build's action ids, so the same seed over the same graph reproduces
/// the same faults (A.6: the seed is the schedule).
#[derive(Clone)]
pub struct ChaosPlan {
    /// The logged seed (`--chaos [SEED]`, default 0).
    pub seed: u64,
    /// The store write hook the build's CAS consults.
    pub hook: Arc<ChaosFaultHook>,
}

/// One progress line (HM-30 scope: progress lines): a marker
/// (`ok`/`FAIL`, NO_COLOR-aware) and the stage text, buffered for the CLI
/// to drain to stderr — `--json` is unaffected, progress never touches
/// stdout, and direct library calls without a buffer stay silent.
fn progress(pipeline: &Pipeline, stage: &str, detail: &str) {
    let Some(buffer) = &pipeline.progress else {
        return;
    };
    let line = format!(
        "[{}] {}: {}\n",
        style::ok_marker(&pipeline.env),
        stage,
        detail
    );
    if let Ok(mut guard) = buffer.lock() {
        guard.extend_from_slice(line.as_bytes());
    }
}

/// The scheduler run's inputs beyond the pipeline and the context: the
/// journalled driver every action's [`ExecCtx`] sees, the open journal,
/// the bounded concurrency and the externally owned cancellation token
/// (HM-108 A4 passes the MCP session's token here).
struct SchedulerRun {
    graph: ActionGraph,
    journal: Arc<Journal>,
    jobs: usize,
    build_id: BuildId,
    driver: Arc<dyn ToolDriver>,
    cancel: CancelToken,
}

/// Runs the §5.3 scheduler over the graph (ready-queue, bounded
/// concurrency, `CacheProvider` short-circuit, cancellation and a
/// jobserver when one is configured — HM-13).
fn run_scheduler(
    pipeline: &Pipeline,
    context: &BuildContext,
    run: SchedulerRun,
) -> CliResult<RunReport> {
    let jobs = run.jobs.max(1);
    let scratch = scratch_dir_for(pipeline)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(jobs.min(4))
        .enable_all()
        .build()
        .map_err(|error| CliError::Orchestration {
            detail: format!("scheduler runtime failed: {error}"),
        })?;
    // HM-14: the provider participates in the two-level lookup; the
    // manifest store lives under the cache dir and repo dependencies are
    // verified against the worktree root. Actions without a preimage keep
    // the single-level seam; SDK/toolchain roots join with the v2
    // toolchain wiring (HM-16/HM-17).
    let cache = CasCache::new(
        Arc::clone(&context.cas),
        ActionCache::open(&pipeline.cache_dir)
            .map_err(|error| CliError::Failure(error.diagnostic()))?,
    )
    .with_discovery(&pipeline.cache_dir, DiscoveryConfig::new(&pipeline.root))
    .map_err(|error| CliError::Failure(error.diagnostic()))?;
    // HM-15: the per-repo action-record state (`.hobereau/state`, A.11)
    // feeds the rebuild reasons and is rewritten at the end of the run;
    // a corrupt state file is discarded with a diagnostic, never trusted.
    let state = StateStore::open(&pipeline.root.join(".hobereau").join("state"))
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    // HM-119 chaos mode: the seeded fault schedule rides the real seams
    // (crashes on the driver, partitions on the provider, torn writes and
    // disk-fulls through the store hook `open_cas` installed), the run
    // reports what fired, and the cache integrity sweep runs over every
    // key the faulted build stored. A violated invariant fails the build
    // with HBR-0215 — under chaos that is the tool finding a bug, exactly
    // what it exists for.
    let mut chaos_faulty: Option<Arc<hbr_graph::sim::FaultyCache>> = None;
    let (cache_provider, driver): (Arc<dyn hbr_graph::CacheProvider>, Arc<dyn ToolDriver>) =
        match &pipeline.chaos {
            Some(plan) => {
                let targets: Vec<ActionId> = run.graph.actions().iter().map(|a| a.id()).collect();
                let schedule = hbr_graph::sim::ChaosSchedule::seeded(plan.seed, 6, &targets);
                for fault in &schedule {
                    match fault {
                        hbr_graph::sim::Fault::PartialWrite { at_write, keep } => {
                            plan.hook.arm(
                                *at_write,
                                hbr_cas::sim::CasFault::PartialWrite { keep: *keep },
                            );
                        }
                        hbr_graph::sim::Fault::DiskFull { at_write } => {
                            plan.hook.arm(*at_write, hbr_cas::sim::CasFault::DiskFull);
                        }
                        hbr_graph::sim::Fault::ProcessCrash { .. }
                        | hbr_graph::sim::Fault::RemotePartition { .. } => {}
                    }
                }
                let keys: BTreeMap<String, ActionKey> = run
                    .graph
                    .actions()
                    .iter()
                    .map(|a| (a.id().as_str().to_owned(), a.key()))
                    .collect();
                let faulty = Arc::new(hbr_graph::sim::FaultyCache::new(
                    Arc::new(cache),
                    &schedule,
                    &keys,
                ));
                let chaotic = Arc::new(hbr_graph::sim::ChaoticDriver::new(
                    Arc::clone(&run.driver),
                    &schedule,
                ));
                progress(
                    pipeline,
                    "chaos",
                    &format!(
                        "seed {} over {} faults on {} actions",
                        plan.seed,
                        schedule.len(),
                        targets.len()
                    ),
                );
                chaos_faulty = Some(Arc::clone(&faulty));
                let provider: Arc<dyn hbr_graph::CacheProvider> = faulty;
                let driver: Arc<dyn ToolDriver> = chaotic;
                (provider, driver)
            }
            None => (Arc::new(cache), Arc::clone(&run.driver)),
        };
    let scheduler = Scheduler::new(
        Arc::new(run.graph),
        cache_provider,
        run.journal,
        jobs,
        run.build_id,
        &scratch,
    )
    .with_state(state)
    .with_cancel(run.cancel)
    .with_driver(driver);
    let report = runtime
        .block_on(scheduler.run())
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    if let Some(faulty) = chaos_faulty {
        let crashes = faulty_stored_crashes(&report);
        let partitions = faulty.fired();
        let store_faults = pipeline
            .chaos
            .as_ref()
            .map(|plan| plan.hook.fired())
            .unwrap_or_default();
        progress(
            pipeline,
            "chaos",
            &format!(
                "fired crashes={} partitions={} store_faults={}",
                crashes,
                partitions.len(),
                store_faults.len()
            ),
        );
        let stored = faulty.stored_keys();
        if !stored.is_empty() {
            let sweep = context
                .cas
                .verify_keys(stored.iter().collect::<Vec<_>>())
                .map_err(|error| CliError::Failure(error.diagnostic()))?;
            if sweep.quarantined.is_empty() {
                progress(pipeline, "chaos", "cache integrity clean");
            } else {
                return Err(CliError::Failure(
                    hbr_graph::sim::SimError::InvariantViolated {
                        detail: format!(
                            "the faulted build left corrupt cache entries: {:?}",
                            sweep.quarantined
                        ),
                    }
                    .diagnostic(),
                ));
            }
        }
    }
    Ok(report)
}
/// The injected crashes the report carries (the `ChaoticDriver`'s failures
/// The injected crashes the report carries (the `ChaoticDriver`'s failures
/// surface as the registered `HBR-0214` diagnostics the scheduler
/// journalled); the count is the crash evidence the chaos line reports.
fn faulty_stored_crashes(report: &RunReport) -> usize {
    report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code().to_string() == "HBR-0214")
        .count()
}

/// The scratch root for one build: `<cache>/tmp`.
fn scratch_dir_for(pipeline: &Pipeline) -> CliResult<PathBuf> {
    let dir = pipeline.cache_dir.join("tmp");
    std::fs::create_dir_all(&dir).map_err(|error| CliError::Orchestration {
        detail: format!("cannot create the scratch root {}: {error}", dir.display()),
    })?;
    Ok(dir)
}

/// Opens the journal for one build (ADR-0007): a time-sortable
/// `hbr-events` build id, one NDJSON file under `<cache>/journals`.
fn open_journal(pipeline: &Pipeline) -> (BuildId, Arc<Journal>) {
    let build_id = BuildId::now();
    let journal = Journal::open(&pipeline.cache_dir, &build_id)
        .expect("the journal opens under the cache dir");
    (build_id, Arc::new(journal))
}

/// A no-op event sink for the `--verify-cas` re-runs: they are verified
/// against the CAS, not journalled as build events (they are not part of
/// the build the journal belongs to).
struct NullSink;

impl hbr_events::EventSink for NullSink {
    fn emit(&self, _event: Event) {}
}

/// The §5.2 `--verify-cas` check: re-executes cache-hit compile actions
/// and compares the re-run payload digests against the CAS blobs; a
/// mismatch is a hard error. The re-runs ride the journalled driver, so
/// they are invocation evidence like any other.
fn verify_cached_compile_actions(
    pipeline: &Pipeline,
    context: &BuildContext,
    actions: &[Arc<dyn Action>],
    build_id: &str,
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<()> {
    let ctx = ExecCtx {
        build_id: build_id.to_owned(),
        scratch_dir: pipeline.cache_dir.join("tmp/verify"),
        driver: Arc::clone(driver),
        sink: Arc::new(NullSink),
        cancel: CancelToken::new(),
    };
    for action in actions {
        let key = action.key();
        let bytes = match context
            .cas
            .get(&key)
            .map_err(|error| CliError::Failure(error.diagnostic()))?
        {
            Get::Hit(bytes) => bytes,
            // Not cached (it ran this build): its fresh output already
            // went through the scheduler's own put.
            Get::Miss => continue,
        };
        let rerun = action.run(&ctx).map_err(CliError::Failure)?;
        if blake3::hash(&rerun.payload).to_hex().to_string()
            != blake3::hash(&bytes).to_hex().to_string()
        {
            return Err(CliError::Orchestration {
                detail: format!(
                    "--verify-cas mismatch for {}: the cached blob does not reproduce",
                    action.id()
                ),
            });
        }
    }
    Ok(())
}

/// Links every application target under the §5.5 policy: the CAS `link`
/// key short-circuits a no-change rebuild (A2), otherwise the session
/// runs and the output bytes enter the CAS. Returns
/// `(target name, binary digest, executable repo-relative path)`.
fn link_targets(
    pipeline: &Pipeline,
    context: &BuildContext,
    journal: &Journal,
    objects: &[ObjectEntry],
    driver: &Arc<dyn ToolDriver>,
) -> CliResult<Vec<LinkedTarget>> {
    let ld = context.layout.toolchain_dir.join("usr/bin/ld");
    let peregrine = PeregrineLinker::locate(
        peregrine_config_path(&context.loaded.manifest),
        &context.env,
        Arc::clone(driver),
        pipeline.root.clone(),
    )
    .ok();
    let session = LinkSession {
        ld64: Ld64Linker::new(ld.clone(), pipeline.root.clone(), Arc::clone(driver)),
        peregrine,
        journal,
        key_config: LinkKeyConfig {
            root: pipeline.root.clone(),
            toolchain_fingerprint: context.fingerprints.toolchain.clone(),
            sdk_fingerprint: context.fingerprints.sdk.clone(),
            backend: pipeline.backend,
        },
    };
    // The fixture set the §5.5 session consumes: forced by hbr-link's
    // public API (`LinkSession::link` takes `&FixtureSet`) — documented
    // drift (A.5 wants fixtures dev-only; the seam fix belongs to a link
    // milestone).
    let fx = FixtureSet::build().map_err(|error| CliError::Failure(error.diagnostic()))?;

    let mut linked = Vec::new();
    let mut link_keys: Vec<(String, ActionKey)> = Vec::new();
    for target in &context.loaded.targets {
        if target.product.to_string() != "Application" {
            continue;
        }
        let request = link_request(pipeline, context, target, objects)?;
        let key = link_key_for_pipeline(pipeline, context, &request)?;
        let output_rel = request.output.clone();
        link_keys.push((target.name.clone(), key.clone()));
        if context.cas.contains(&key) {
            // Cache hit: the link never runs again (A2). The binary
            // materializes from the CAS with identical bytes.
            let bytes = match context
                .cas
                .get(&key)
                .map_err(|error| CliError::Failure(error.diagnostic()))?
            {
                Get::Hit(bytes) => bytes,
                Get::Miss => {
                    return Err(CliError::Orchestration {
                        detail: format!(
                            "the link cache claims a hit but the blob is missing: {key}"
                        ),
                    });
                }
            };
            let destination = pipeline.root.join(&output_rel);
            // The cache hit materializes the binary itself: `build/bin`
            // must exist before the atomic write (the uncached path's
            // directory creation does not run here).
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|error| CliError::Orchestration {
                    detail: format!(
                        "cannot create the link output directory {}: {error}",
                        parent.display()
                    ),
                })?;
            }
            write_atomic(&destination, &bytes)
                .map_err(|error| CliError::Failure(error.diagnostic()))?;
            journal.emit(Event::CacheHit {
                action_id: format!("link:{}", target.name),
                key: key.to_string(),
                tier: CacheTier::Local,
                cost_ms: None,
            });
            progress(
                pipeline,
                "link",
                &format!("{} {} (cache hit)", target.name, bytes_hex_prefix(&bytes)),
            );
            linked.push((
                target.name.clone(),
                blake3::hash(&bytes).to_hex().to_string(),
                output_rel.display().to_string(),
            ));
            continue;
        }
        let run = LinkRun {
            pipeline,
            context,
            session: &session,
            journal,
            fx: &fx,
        };
        let output = run.run(target.name.as_str(), &key, &request)?;
        linked.push((
            target.name.clone(),
            output,
            output_rel.display().to_string(),
        ));
    }
    record_link_keys(pipeline, &link_keys)?;
    Ok(linked)
}

/// Persists the link stage's action keys into the per-repo state (A.11):
/// the scheduler records the compile graph; the link stage runs outside
/// it, so its keys are merged here — the `cache gc` roots need them, and
/// the state remains the one place the repo's action history lives.
///
/// # Errors
///
/// [`CliError::Failure`] rides the state-store diagnostics (`HBR-02xx`).
fn record_link_keys(pipeline: &Pipeline, link_keys: &[(String, ActionKey)]) -> CliResult<()> {
    if link_keys.is_empty() {
        return Ok(());
    }
    let state = StateStore::open(&pipeline.root.join(".hobereau").join("state"))
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let mut records = state.load().records;
    for (name, key) in link_keys {
        let id = hbr_graph::ActionId::new(format!("link:{name}"))
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        records.insert(
            id,
            hbr_graph::ActionRecord::from_declared(
                &hbr_graph::ActionId::new(format!("link:{name}"))
                    .map_err(|error| CliError::Failure(error.diagnostic()))?,
                key,
            ),
        );
    }
    state
        .save(&records)
        .map_err(|error| CliError::Failure(error.diagnostic()))
}

/// The short digest prefix a progress line shows (12 hex chars).
fn bytes_hex_prefix(bytes: &[u8]) -> String {
    blake3::hash(bytes)
        .to_hex()
        .to_string()
        .chars()
        .take(12)
        .collect()
}

/// One uncached link run: the shared wiring (`pipeline`, `context`,
/// `session`, `journal`, fixture set) held once, with the per-target
/// pieces (`target`, `key`, `request`) riding [`LinkRun::run`] — the
/// §5.5 session runs, the output bytes enter the CAS and the keyed
/// start/end pair lands in the journal (HM-26 A2).
struct LinkRun<'a> {
    pipeline: &'a Pipeline,
    context: &'a BuildContext,
    session: &'a LinkSession<'a>,
    journal: &'a Journal,
    fx: &'a FixtureSet,
}

impl LinkRun<'_> {
    /// Runs one uncached link and returns the binary digest.
    ///
    /// # Errors
    ///
    /// [`CliError::Failure`] with the link diagnostics; the output bytes
    /// enter the CAS under `key` before the end event journals.
    fn run(&self, target: &str, key: &ActionKey, request: &LinkRequest) -> CliResult<String> {
        self.journal.emit(Event::ActionStart {
            action_id: format!("link:{target}"),
            domain: "link".to_owned(),
            key: key.to_string(),
            deps: Vec::new(),
        });
        // ld64 writes the binary itself without creating its directory:
        // `build/bin` must exist before the tool runs.
        if let Some(parent) = self.pipeline.root.join(&request.output).parent() {
            std::fs::create_dir_all(parent).map_err(|error| CliError::Orchestration {
                detail: format!(
                    "cannot create the link output directory {}: {error}",
                    parent.display()
                ),
            })?;
        }
        let output = self
            .session
            .link(self.pipeline.backend, request, self.fx)
            .map_err(CliError::Failure)?;
        // LinkOutput.path is repo-relative (HM-26 A3); read it under the
        // worktree root.
        let bytes = std::fs::read(self.pipeline.root.join(&output.path)).map_err(|error| {
            CliError::Orchestration {
                detail: format!("link output is unreadable: {error}"),
            }
        })?;
        self.context
            .cas
            .put(key, &bytes, output.dur_ms)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        self.journal.emit(Event::ActionEnd {
            action_id: format!("link:{target}"),
            domain: "link".to_owned(),
            key: key.to_string(),
            dur_ms: 0,
        });
        Ok(output.digest)
    }
}

/// Assembles every linked application target into its `.app` through the
/// HM-29 cached action: a consult under the bundle state key — a miss
/// assembles and stores, a hit replays the stored manifest, re-normalizes
/// and re-digests. No tool runs in this stage either way (A3 of the v1
/// bundle milestone; HM-29 supplies the cached action the CLI consumes).
fn bundle_targets(
    pipeline: &Pipeline,
    context: &BuildContext,
    journal: &Journal,
    linked: &[LinkedTarget],
) -> CliResult<Vec<TargetOutputs>> {
    let copy = FileCopy::new();
    let action_cache = ActionCache::open(&pipeline.cache_dir)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let mut outputs = Vec::with_capacity(linked.len());
    for (name, binary_digest, executable_rel) in linked {
        let target = context
            .loaded
            .targets
            .iter()
            .find(|target| &target.name == name)
            .ok_or_else(|| CliError::Orchestration {
                detail: format!("linked target {name} vanished from the model"),
            })?;
        let resolved = resolved_bundle_target(context, target)?;
        let plan = BundlePlan::for_target_in_workspace(
            &resolved,
            executable_rel.clone(),
            &pipeline.root,
            None,
        )
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
        let key_input = bundle_key_input(
            &pipeline.root,
            context,
            &resolved,
            &plan,
            executable_rel,
            binary_digest,
        )?;
        journal.emit(Event::ActionStart {
            action_id: format!("bundle:{name}"),
            domain: "bundle".to_owned(),
            key: String::new(),
            deps: Vec::new(),
        });
        let cached = assemble_cached(
            &plan,
            &pipeline.root,
            &copy,
            &key_input,
            &action_cache,
            &context.cas,
        )
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
        journal.emit(Event::ActionEnd {
            action_id: format!("bundle:{name}"),
            domain: "bundle".to_owned(),
            key: cached.key.to_string(),
            dur_ms: 0,
        });
        if cached.hit {
            journal.emit(Event::CacheHit {
                action_id: format!("bundle:{name}"),
                key: cached.key.to_string(),
                tier: CacheTier::Local,
                cost_ms: None,
            });
        }
        progress(
            pipeline,
            "bundle",
            &format!(
                "{} {} ({})",
                name,
                &cached.output.digest[..12],
                if cached.hit { "cache hit" } else { "assembled" }
            ),
        );
        outputs.push(TargetOutputs {
            name: name.clone(),
            product: target.product.to_string(),
            binary_digest: binary_digest.clone(),
            bundle_digest: cached.output.digest.clone(),
            app_dir: cached
                .output
                .app_dir
                .strip_prefix(&pipeline.root)
                .unwrap_or(&cached.output.app_dir)
                .display()
                .to_string(),
            bundle_hit: cached.hit,
        });
    }
    Ok(outputs)
}

/// The code-signing stage (HM-60 A3 phase boundary): phase-1 bundles carry
/// no ad-hoc signing on Linux — the macOS-only `codesign` action is HM-69's
/// T3 territory (blocked-external, nightly CI only). The stage journals an
/// `ActionStart`/`ActionEnd` pair per target so `build --timing` reports
/// the `sign` phase's presence, and passes the bundled outputs through
/// unchanged (the phase boundary is the observable noun; the real signing
/// lands when the toolchain gate opens).
fn sign_targets(
    pipeline: &Pipeline,
    context: &BuildContext,
    journal: &Journal,
    bundled: Vec<TargetOutputs>,
) -> CliResult<Vec<TargetOutputs>> {
    for output in &bundled {
        let target = context
            .loaded
            .targets
            .iter()
            .find(|target| target.name == output.name)
            .ok_or_else(|| CliError::Orchestration {
                detail: format!("bundled target {} vanished from the model", output.name),
            })?;
        let _ = target;
        journal.emit(Event::ActionStart {
            action_id: format!("sign:{}", output.name),
            domain: "sign".to_owned(),
            key: String::new(),
            deps: Vec::new(),
        });
        // HM-60: the phase-1 sign action is a no-op boundary (the real
        // codesign lands with HM-69 under the macOS gate). The action
        // journals its boundary so the `sign` phase appears in
        // `build --timing`; no signing key, no entitlement, no notarization
        // is touched here.
        journal.emit(Event::ActionEnd {
            action_id: format!("sign:{}", output.name),
            domain: "sign".to_owned(),
            key: String::new(),
            dur_ms: 0,
        });
    }
    let _ = pipeline;
    Ok(bundled)
}

/// The bundle key input for one target: the fingerprints, the executable
/// and resource digests, the plist digest and the product-shaped
/// settings (HM-29's `BundleKeyInput`).
fn bundle_key_input(
    root: &Path,
    context: &BuildContext,
    target: &Target,
    plan: &BundlePlan,
    executable_rel: &str,
    binary_digest: &str,
) -> CliResult<BundleKeyInput> {
    let executable_token = PathToken::new(executable_rel).map_err(|_| CliError::Orchestration {
        detail: format!("executable path {executable_rel:?} is not a repo-relative token"),
    })?;
    let stat_cache = StatCache::new();
    let mut resources = BTreeMap::new();
    for resource in &plan.resources {
        let token = PathToken::new(resource).map_err(|_| CliError::Orchestration {
            detail: format!("resource {resource:?} is not a repo-relative token"),
        })?;
        let digest = stat_cache
            .digest(root, &token)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        resources.insert(token, digest.to_hex());
    }
    let info_plist_digest = plan
        .info_plist
        .digest_hex()
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    // The SwiftPM resource bundles (HM-47) ride the key by their whole
    // tree digests (symlink targets included) over the real bundle
    // digest function.
    let mut resource_bundles = BTreeMap::new();
    for bundle in &plan.resource_bundles {
        let token = PathToken::new(bundle).map_err(|_| CliError::Orchestration {
            detail: format!("resource bundle {bundle:?} is not a repo-relative token"),
        })?;
        let digest = hbr_bundle::bundle_digest(&root.join(bundle))
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        resource_bundles.insert(token, digest);
    }
    Ok(BundleKeyInput {
        toolchain_fingerprint: context.fingerprints.toolchain.clone(),
        sdk_fingerprint: context.fingerprints.sdk.clone().unwrap_or_default(),
        executable: (executable_token, binary_digest.to_owned()),
        resources,
        resource_bundles,
        info_plist_digest,
        companion: None,
        embeds: Vec::new(),
        product: target.product.to_string(),
        platform: plan.platform.clone(),
        min_os: plan.min_os.clone(),
    })
}

/// The link request for one application target: the target's compile
/// objects (token + digest) as inputs, deterministic `build/bin/<name>`
/// output.
fn link_request(
    pipeline: &Pipeline,
    context: &BuildContext,
    target: &Target,
    objects: &[ObjectEntry],
) -> CliResult<LinkRequest> {
    // HM-55 A3, the closure half the 24-module corpus exposed: the
    // executable links EVERY library target it transitively depends on —
    // the link's inputs are the closure over the merged declared +
    // cross-project edges, not the target alone (the intra-project half:
    // a single package's App links MathLib's object too).
    let mut edges = hbr_model::declared_edges(&context.loaded.targets);
    for (dependent, deps) in &context.edges {
        edges
            .entry(dependent.clone())
            .or_default()
            .extend(deps.iter().cloned());
    }
    let closure = hbr_model::select_closure(&target.name, &edges)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let linked_names: std::collections::BTreeSet<&String> = context
        .loaded
        .targets
        .iter()
        .filter(|loaded| {
            closure.selected.contains(&loaded.name) && loaded.product.to_string() != "Application"
        })
        .map(|loaded| &loaded.name)
        .collect();
    let inputs: Vec<LinkInput> = objects
        .iter()
        .filter(|entry| {
            entry.target_name == target.name || linked_names.contains(&entry.target_name)
        })
        .map(|entry| {
            Ok(LinkInput {
                token: PathToken::new(&entry.out_rel).map_err(|_| CliError::Orchestration {
                    detail: format!(
                        "object path {:?} is not a repo-relative token",
                        entry.out_rel
                    ),
                })?,
                digest: digest_object(pipeline, context, entry)?,
            })
        })
        .collect::<CliResult<_>>()?;
    if inputs.is_empty() {
        return Err(CliError::Orchestration {
            detail: format!("target {} has no objects to link", target.name),
        });
    }
    // The real Swift executable link's System libraries: without
    // `-lSystem`/`-lobjc` the ld64 argv leaves `_strerror`/`_strcmp`
    // class symbols undefined (HM-55 link lane). The Swift runtime
    // search paths derive from the probed toolchain/SDK roots on the
    // request and stay out of the action key.
    let mut libraries = vec![
        LinkLibrary::Dylib {
            name: "System".to_owned(),
        },
        LinkLibrary::Dylib {
            name: "objc".to_owned(),
        },
    ];
    let mut search_paths = Vec::new();
    let mut rpaths = Vec::new();
    consume_link_settings(target, &mut libraries, &mut search_paths, &mut rpaths);
    Ok(LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs,
        libraries,
        search_paths,
        sdk_root: context.layout.sdk_root.clone(),
        toolchain_root: Some(context.layout.toolchain_dir.clone()),
        platform: "macos".to_owned(),
        min_os: target.min_os.clone(),
        rpaths,
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from(format!("build/bin/{}", target.name)),
        flags: LinkFlags::parse(&[]).map_err(|error| CliError::Failure(error.diagnostic()))?,
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    })
}

/// Reads the target's link settings into the link request: the typed
/// framework/library/rpath tokens of `OTHER_LDFLAGS` (the shape the
/// binary-target wiring appends, e.g. `-framework Sparkle`) and every
/// repo-relative `FRAMEWORK_SEARCH_PATHS` entry (`-F<slice>`), so a
/// prebuilt xcframework slice resolves at link time. Unresolved macro
/// tokens are not path tokens and are left to the settings stack.
fn consume_link_settings(
    target: &Target,
    libraries: &mut Vec<LinkLibrary>,
    search_paths: &mut Vec<SearchPath>,
    rpaths: &mut Vec<String>,
) {
    let tokens: Vec<&str> = target
        .settings
        .get("OTHER_LDFLAGS")
        .map(|value| value.split_whitespace().collect())
        .unwrap_or_default();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        let argument = tokens
            .get(index + 1)
            .map(|raw| raw.trim_matches('"').to_owned());
        match token {
            "-framework" => {
                if let Some(name) = argument {
                    libraries.push(LinkLibrary::Framework { name });
                    index += 2;
                    continue;
                }
            }
            "-weak_framework" => {
                if let Some(name) = argument {
                    libraries.push(LinkLibrary::FrameworkWeak { name });
                    index += 2;
                    continue;
                }
            }
            "-weak_library" => {
                if let Some(name) = argument {
                    libraries.push(LinkLibrary::DylibWeak { name });
                    index += 2;
                    continue;
                }
            }
            "-rpath" => {
                if let Some(path) = argument {
                    rpaths.push(path);
                    index += 2;
                    continue;
                }
            }
            other => {
                if let Some(name) = other.strip_prefix("-l")
                    && !name.is_empty()
                {
                    libraries.push(LinkLibrary::Dylib {
                        name: name.to_owned(),
                    });
                }
            }
        }
        index += 1;
    }
    for entry in target
        .settings
        .get("FRAMEWORK_SEARCH_PATHS")
        .map(|value| value.split_whitespace())
        .into_iter()
        .flatten()
    {
        if entry.contains('$') {
            continue;
        }
        let Ok(token) = PathToken::new(entry) else {
            continue;
        };
        if !search_paths
            .iter()
            .any(|existing| existing.kind == SearchPathKind::Framework && existing.token == token)
        {
            search_paths.push(SearchPath {
                kind: SearchPathKind::Framework,
                token,
            });
        }
    }
}

/// Restores the compile stage's declared products onto disk after the
/// scheduler settled. A cache hit only materializes the action payload
/// into the scratch store; the link stage and the incremental driver read
/// the products at their declared repo-relative paths, so a cached build
/// must put them back (`HM-13` "materialize outputs"). Every entry is
/// read from the object's CAS blob — a swift module bundle decodes to its
/// whole product set, a clang object is the blob itself — and is skipped
/// when the file is already on disk with the payload's bytes.
///
/// # Errors
///
/// [`CliError::Orchestration`] when a declared product is neither on disk
/// nor in the CAS, or its bundle does not carry the declared entry.
fn materialize_objects(
    pipeline: &Pipeline,
    context: &BuildContext,
    objects: &[ObjectEntry],
) -> CliResult<()> {
    let mut restored: BTreeSet<String> = BTreeSet::new();
    for entry in objects {
        let out_rel = entry.out_rel.as_str();
        if restored.contains(out_rel) || pipeline.root.join(out_rel).is_file() {
            continue;
        }
        let bytes = match context
            .cas
            .get(&entry.key)
            .map_err(|error| CliError::Failure(error.diagnostic()))?
        {
            Get::Hit(bytes) => bytes,
            Get::Miss => {
                return Err(CliError::Orchestration {
                    detail: format!("object {out_rel} is neither on disk nor in the CAS"),
                });
            }
        };
        if entry.bundle {
            let product = ModuleProduct::decode(&bytes)
                .map_err(|error| CliError::Failure(error.diagnostic()))?;
            for (path, content) in product.entries() {
                let destination = pipeline.root.join(path);
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| CliError::Orchestration {
                        detail: format!(
                            "cannot create the product directory {}: {error}",
                            parent.display()
                        ),
                    })?;
                }
                write_atomic(&destination, content)
                    .map_err(|error| CliError::Failure(error.diagnostic()))?;
                restored.insert(path.clone());
            }
            if !restored.contains(out_rel) {
                return Err(CliError::Orchestration {
                    detail: format!("the module product bundle carries no {out_rel} entry"),
                });
            }
        } else {
            let destination = pipeline.root.join(out_rel);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|error| CliError::Orchestration {
                    detail: format!(
                        "cannot create the object directory {}: {error}",
                        parent.display()
                    ),
                })?;
            }
            write_atomic(&destination, &bytes)
                .map_err(|error| CliError::Failure(error.diagnostic()))?;
            restored.insert(out_rel.to_owned());
        }
    }
    Ok(())
}

/// Digests one object: the file when it is on disk, the CAS payload
/// otherwise (a cache-hit rebuild never wrote it — same bytes, same
/// digest). A swift module entry (HM-25) decodes the canonical
/// [`ModuleProduct`] bundle the payload carries and digests the requested
/// object's bytes, so a module action's per-object digests stay exact on
/// cache-hit rebuilds.
fn digest_object(
    pipeline: &Pipeline,
    context: &BuildContext,
    entry: &ObjectEntry,
) -> CliResult<String> {
    let out_rel = entry.out_rel.as_str();
    let token = PathToken::new(out_rel).map_err(|_| CliError::Orchestration {
        detail: format!("object path {out_rel:?} is not a repo-relative token"),
    })?;
    if pipeline.root.join(out_rel).is_file() {
        return StatCache::new()
            .digest(&pipeline.root, &token)
            .map(|digest| digest.to_hex())
            .map_err(|error| CliError::Failure(error.diagnostic()));
    }
    let bytes = match context
        .cas
        .get(&entry.key)
        .map_err(|error| CliError::Failure(error.diagnostic()))?
    {
        Get::Hit(bytes) => bytes,
        Get::Miss => {
            return Err(CliError::Orchestration {
                detail: format!("object {out_rel} is neither on disk nor in the CAS"),
            });
        }
    };
    if entry.bundle {
        let product =
            ModuleProduct::decode(&bytes).map_err(|error| CliError::Failure(error.diagnostic()))?;
        let object = product
            .entry(out_rel)
            .ok_or_else(|| CliError::Orchestration {
                detail: format!("the module product bundle carries no {out_rel} entry"),
            })?;
        return Ok(blake3::hash(object).to_hex().to_string());
    }
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// The A.6 `link`-domain key for one request, computed by the HM-26
/// public seam (`hbr_link::link_key`): the tokenized ld64-shaped argv
/// over the canonical tool name `ld`, the ORDERED object digests (A2:
/// reordering archive inputs changes the key), the toolchain/SDK
/// fingerprints and the typed flags. The SDK path sits outside the
/// worktree root; SDK identity rides the key's `sdk_fingerprint`, so the
/// key argv drops `-syslibroot`.
fn link_key_for_pipeline(
    pipeline: &Pipeline,
    context: &BuildContext,
    request: &LinkRequest,
) -> CliResult<ActionKey> {
    let config = LinkKeyConfig {
        root: pipeline.root.clone(),
        toolchain_fingerprint: context.fingerprints.toolchain.clone(),
        sdk_fingerprint: context.fingerprints.sdk.clone(),
        backend: pipeline.backend,
    };
    hbr_link::link_key(request, &config).map_err(|error| CliError::Failure(error.diagnostic()))
}

/// The `[link].peregrine` config path, when set.
fn peregrine_config_path(manifest: &Manifest) -> Option<&Path> {
    let configured = manifest.link.peregrine.trim();
    if configured.is_empty() {
        None
    } else {
        Some(Path::new(configured))
    }
}

/// The per-target plan summary line.
fn target_summaries(targets: &[Target]) -> Vec<serde_json::Value> {
    targets
        .iter()
        .map(|target| {
            serde_json::json!({
                "name": target.name,
                "product": target.product.to_string(),
                "sources": target.sources.len(),
                "resources": target.resources.len(),
            })
        })
        .collect()
}

/// The per-target build summary with the digests and the bundle-stage
/// evidence.
fn target_output_summaries(outputs: &[TargetOutputs]) -> Vec<serde_json::Value> {
    outputs
        .iter()
        .map(|output| {
            serde_json::json!({
                "name": output.name,
                "product": output.product,
                "binary_digest": output.binary_digest,
                "bundle_digest": output.bundle_digest,
                "bundle": output.app_dir,
                "bundle_cache": if output.bundle_hit { "hit" } else { "miss" },
            })
        })
        .collect()
}
