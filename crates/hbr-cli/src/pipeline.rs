//! The command pipeline (docs/ARCHITECTURE.md §12 HM-12): the orchestration
//! behind `hobereau doctor | plan | build | link | verify | clean` — the
//! fingerprint (HM-06), compile actions over the canonical model
//! (HM-09), the §5.3 scheduler with CAS short-circuit, the §5.5 link
//! policy (HM-10), the HM-11 bundle assembly, and the §9 journal that
//! proves every claim. Every command returns ONE final JSON object (§7).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use hbr_bundle::{BundlePlan, assemble, bundle_digest};
use hbr_cas::{ActionCache, ActionKey, CasStore, Domain, Get, KeyBuilder, KeyRewriter};
use hbr_compile::{CompileConfig, ModuleProduct, target_compile_plan};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};
use hbr_exec::ToolDriver;
use hbr_fixtures::FixtureSet;
use hbr_fs::{Digest, FileCopy, PathToken, StatCache, write_atomic};
use hbr_graph::{
    Action, ActionGraph, CancelToken, CasCache, DiscoveryConfig, ExecCtx, RunReport, Scheduler,
    StateStore, plan_json,
};
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkRequest, LinkSession, OutputKind,
    PeregrineLinker, build_ld64_argv,
};
use hbr_model::{Manifest, Target};
use hbr_sign::{SealMechanism, reseal};
use hbr_toolchain::{Fingerprints, ToolchainLayout, fingerprint, probe};

use crate::error::{CliError, CliResult};
use crate::project::{LoadedProject, effective_env, load_project};

/// One configured command run: the repo root, the §5.4 driver, the raw
/// env, scheduler concurrency, the cache dir and the link backend.
pub struct Pipeline {
    /// The worktree root (`--repo`, default `.`).
    pub root: PathBuf,
    /// Every tool invocation rides this driver (§5.4); the binary installs
    /// the `RealDriver`, tests install the `FakeDriver`.
    pub driver: Arc<dyn ToolDriver>,
    /// The raw env (the §7 `HBR_*` contract maps out of it).
    pub env: BTreeMap<String, String>,
    /// Bounded scheduler concurrency (`--jobs`, 0 = `num_cpus`).
    pub jobs: usize,
    /// The cache dir (`HBR_CACHE_DIR` / §7 `[cache].dir`).
    pub cache_dir: PathBuf,
    /// The §5.5 backend policy (`--linker` / `[link].backend`).
    pub backend: BackendConfig,
    /// The §5.2 `--verify-cas` flag: re-execute cache-hit compile actions
    /// and compare output digests.
    pub verify_cas: bool,
}

/// One compiled object of one target: its repo-relative path and the CAS
/// key its bytes live under (the link stage's evidence). For a swift
/// module action (HM-25) the payload under the key is the canonical
/// [`ModuleProduct`] bundle of the whole module's products — `bundle`
/// marks the entries that decode it for their per-object digests.
struct ObjectEntry {
    target_name: String,
    out_rel: String,
    key: ActionKey,
    bundle: bool,
}

/// The per-target result of a build: the linked binary digest and the
/// assembled bundle digest.
struct TargetOutputs {
    name: String,
    product: String,
    binary_digest: String,
    bundle_digest: String,
    /// The HM-13 re-seal evidence, when the target carries a bundle.
    signature: Option<SignatureSummary>,
}

/// The re-seal evidence of one signed bundle: the blob digest, the
/// `CodeResources` digest and how the blob was written.
struct SignatureSummary {
    blob_sha256: String,
    code_resources_sha256: String,
    mechanism: &'static str,
}

/// The shared prologue of every command: the loaded project, probed
/// layout, fingerprints and the CAS.
struct BuildContext {
    loaded: LoadedProject,
    layout: ToolchainLayout,
    fingerprints: Fingerprints,
    cas: Arc<CasStore>,
    env: BTreeMap<String, String>,
}

/// `hobereau doctor` (HM-17 A1/A3 at the CLI level): per-check ok|warn|fail
/// with HBR codes and remediation, as one final JSON object.
///
/// # Errors
///
/// Never fails: an unhealthy toolchain is a valid doctor report (the
/// caller maps `healthy` to the exit code).
pub fn doctor(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let env = effective_env(&pipeline.env);
    let tmp = pipeline.root.join(".hobereau/tmp");
    let _ = std::fs::create_dir_all(&tmp);
    let context =
        hbr_toolchain::doctor::DoctorContext::minimal(&env, pipeline.driver.as_ref(), &tmp);
    let report = hbr_toolchain::doctor::DoctorReport::run(&context);
    let checks: Vec<serde_json::Value> = report
        .checks()
        .iter()
        .map(|check| {
            serde_json::json!({
                "name": check.name,
                "status": check.status.name(),
                "note": check.note,
                "code": check.diagnostic.as_ref().map(|d| d.code().to_string()),
                "remediation": check.diagnostic.as_ref().map(hbr_diag::Diagnostic::remediation),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "command": "doctor",
        "healthy": report.is_healthy(),
        "checks": checks,
    }))
}

/// `hobereau plan` (§5.3 `--dry-run`): the deterministic sorted JSON dump
/// of the compile-action DAG, stable across runs.
///
/// # Errors
///
/// [`CliError::Orchestration`] (`HBR-0902`) when the project, probe or
/// action graph cannot be built.
pub fn plan(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let context = prepare(pipeline)?;
    let (graph, _, _) = compile_graph(pipeline, &context)?;
    let dump = plan_json(&graph).map_err(|error| CliError::Failure(error.diagnostic()))?;
    Ok(serde_json::json!({
        "command": "plan",
        "targets": target_summaries(&context.loaded.targets),
        "actions": graph.actions().len(),
        "plan": dump,
    }))
}

/// `hobereau build` (§12 HM-12 A1/A2): compiles, links and assembles the
/// fixture app through the fake tools on Linux — with a no-change rebuild
/// performing zero tool invocations (the journal proves it).
///
/// # Errors
///
/// [`CliError::Failure`] with the workspace crates' diagnostics, or
/// [`CliError::Orchestration`] (`HBR-0902`) for wiring failures.
pub fn build(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let context = prepare(pipeline)?;
    let (graph, objects, actions) = compile_graph(pipeline, &context)?;
    let (build_id, journal) = open_journal(pipeline);
    let report = run_scheduler(
        pipeline,
        &context,
        graph,
        Arc::clone(&journal),
        pipeline.jobs,
        build_id.clone(),
    )?;
    if !report.is_success() {
        let diagnostic = report.diagnostics.first().cloned().unwrap_or_else(|| {
            Diagnostic::new(
                hbr_diag::Code::new(902),
                "the build failed",
                "inspect the journal for the failing action",
            )
        });
        return Err(CliError::Failure(diagnostic));
    }
    if pipeline.verify_cas {
        verify_cached_compile_actions(&context, &actions, build_id.as_str(), pipeline)?;
    }
    let linked = link_targets(pipeline, &context, &journal, &objects)?;
    let bundled = bundle_targets(pipeline, &context, &journal, &linked)?;
    Ok(serde_json::json!({
        "command": "build",
        "build_id": build_id.as_str(),
        "journal": journal.path().display().to_string(),
        "ran": report.ran,
        "cached": report.cached,
        "targets": target_output_summaries(&bundled),
    }))
}

/// `hobereau link` (§5.5 at the CLI level): runs the link stage only,
/// under the backend policy, with every choice journalled.
///
/// # Errors
///
/// [`CliError::Failure`] with the link diagnostics; the forced-peregrine
/// probe failure fails closed (HM-10 A1).
pub fn link_cmd(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let context = prepare(pipeline)?;
    let (_, objects, _) = compile_graph(pipeline, &context)?;
    let (build_id, journal) = open_journal(pipeline);
    let linked = link_targets(pipeline, &context, &journal, &objects)?;
    let outputs: Vec<TargetOutputs> = linked
        .iter()
        .map(|(name, digest, _)| {
            let product = context
                .loaded
                .targets
                .iter()
                .find(|target| target.name == *name)
                .map_or_else(
                    || "Application".to_owned(),
                    |target| target.product.to_string(),
                );
            TargetOutputs {
                name: name.clone(),
                product,
                binary_digest: digest.clone(),
                bundle_digest: String::new(),
                signature: None,
            }
        })
        .collect();
    Ok(serde_json::json!({
        "command": "link",
        "build_id": build_id.as_str(),
        "journal": journal.path().display().to_string(),
        "targets": target_output_summaries(&outputs),
    }))
}

/// `hobereau verify` (§6.5, HM-12 A3/R0): re-runs the build into a scratch
/// mirror root and diffs the final binary digests.
///
/// # Errors
///
/// [`CliError::VerifyMirror`] (`HBR-0903`) when the mirror fails;
/// [`CliError::Failure`] when either build fails outright.
pub fn verify(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let scratch = mirror_root(pipeline)?;
    let mirrored = Pipeline {
        root: scratch.clone(),
        driver: Arc::clone(&pipeline.driver),
        env: pipeline.env.clone(),
        jobs: pipeline.jobs,
        cache_dir: scratch.join("cache"),
        backend: pipeline.backend,
        verify_cas: pipeline.verify_cas,
    };
    let main_build = build(pipeline)?;
    let scratch_build = build(&mirrored)?;
    let main_digests = digests_of(&main_build);
    let scratch_digests = digests_of(&scratch_build);
    // R0 covers the FINAL binary: the link digest and the HM-13 sealed
    // blob digest must both be cross-root identical.
    let main_sealed = sealed_digests_of(&main_build);
    let scratch_sealed = sealed_digests_of(&scratch_build);
    let mut differing: Vec<String> = main_digests
        .iter()
        .filter(|(name, digest)| {
            scratch_digests.get(name.as_str()).map(String::as_str) != Some(digest.as_str())
        })
        .chain(main_sealed.iter().filter(|(name, digest)| {
            scratch_sealed.get(name.as_str()).map(String::as_str) != Some(digest.as_str())
        }))
        .map(|(name, _)| name.clone())
        .collect();
    differing.sort();
    differing.dedup();
    Ok(serde_json::json!({
        "command": "verify",
        "reproducible": differing.is_empty(),
        "differing": differing,
        "main": main_digests,
        "scratch": scratch_digests,
    }))
}

/// `hobereau clean` (§7): removes `<repo>/build` and `<repo>/.hobereau`;
/// the global cache is never touched.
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

/// Loads the project, probes the toolchain, fingerprints it and opens the
/// CAS.
fn prepare(pipeline: &Pipeline) -> CliResult<BuildContext> {
    let env = effective_env(&pipeline.env);
    let loaded = load_project(&pipeline.root, &env, &pipeline.driver)?;
    let layout = probe(&env, pipeline.driver.as_ref())
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let fingerprints =
        fingerprint(&layout).map_err(|error| CliError::Failure(error.diagnostic()))?;
    let cas = Arc::new(
        CasStore::open(&pipeline.cache_dir)
            .map_err(|error| CliError::Failure(error.diagnostic()))?,
    );
    Ok(BuildContext {
        loaded,
        layout,
        fingerprints,
        cas,
        env,
    })
}

/// The compiled workspace state: the action graph, the per-target object
/// entries (the link stage's inputs) and the actions themselves (the
/// `--verify-cas` re-run evidence).
type CompiledWorkspace = (ActionGraph, Vec<ObjectEntry>, Vec<Arc<dyn Action>>);

/// Builds the compile-action graph for every target (HM-09) and returns it
/// with the per-target object entries (the link stage's inputs) and the
/// actions themselves (the `--verify-cas` re-run evidence).
fn compile_graph(pipeline: &Pipeline, context: &BuildContext) -> CliResult<CompiledWorkspace> {
    let config = CompileConfig {
        root: pipeline.root.clone(),
        driver: Arc::clone(&pipeline.driver),
        toolchain_fingerprint: context.fingerprints.toolchain.clone(),
        sdk_fingerprint: context.fingerprints.sdk.clone(),
        sdk_root: None,
        settings_stack: None,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: context.loaded.manifest.project.min_os.clone(),
    };
    let mut graph = ActionGraph::default();
    let mut objects = Vec::new();
    let mut actions: Vec<Arc<dyn Action>> = Vec::new();
    for target in &context.loaded.targets {
        let plan = target_compile_plan(&config, target)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        for action in plan.actions {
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
                target_name: target.name.clone(),
                out_rel: artifact.path,
                key: artifact.key,
                bundle: artifact.module_bundle,
            });
        }
    }
    Ok((graph, objects, actions))
}

/// The link stage's per-target result: target name, binary digest and the
/// executable's repo-relative path.
type LinkedTarget = (String, String, String);

/// Runs the §5.3 scheduler over the graph (ready-queue, bounded
/// concurrency, `CacheProvider` short-circuit, cancellation and a
/// jobserver when one is configured — HM-13).
fn run_scheduler(
    pipeline: &Pipeline,
    context: &BuildContext,
    graph: ActionGraph,
    journal: Arc<Journal>,
    jobs: usize,
    build_id: BuildId,
) -> CliResult<RunReport> {
    let jobs = jobs.max(1);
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
    let scheduler = Scheduler::new(
        Arc::new(graph),
        Arc::new(cache),
        journal,
        jobs,
        build_id,
        &scratch,
    )
    .with_state(state);
    runtime
        .block_on(scheduler.run())
        .map_err(|error| CliError::Failure(error.diagnostic()))
}

/// The §7 scratch root for one build: `<cache>/tmp`.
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

/// A no-op event sink for the verify path: re-runs are verified against
/// the CAS, not journalled as build events (they are not part of the
/// build the journal belongs to).
struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: Event) {}
}

/// The §5.2 `--verify-cas` check: re-executes cache-hit compile actions
/// and compares the re-run payload digests against the CAS blobs; a
/// mismatch is a hard error.
fn verify_cached_compile_actions(
    context: &BuildContext,
    actions: &[Arc<dyn Action>],
    build_id: &str,
    pipeline: &Pipeline,
) -> CliResult<()> {
    let ctx = ExecCtx {
        build_id: build_id.to_owned(),
        scratch_dir: pipeline.cache_dir.join("tmp/verify"),
        driver: Arc::clone(&pipeline.driver),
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
) -> CliResult<Vec<LinkedTarget>> {
    let fx = FixtureSet::build().map_err(|error| CliError::Failure(error.diagnostic()))?;
    let ld = context.layout.toolchain_dir.join("usr/bin/ld");
    let peregrine = PeregrineLinker::locate(
        peregrine_config_path(&context.loaded.manifest),
        &context.env,
        Arc::clone(&pipeline.driver),
        pipeline.root.clone(),
    )
    .ok();
    let session = LinkSession {
        ld64: Ld64Linker::new(
            ld.clone(),
            pipeline.root.clone(),
            Arc::clone(&pipeline.driver),
        ),
        peregrine,
        journal,
    };

    let mut linked = Vec::new();
    for target in &context.loaded.targets {
        if target.product.to_string() != "Application" {
            continue;
        }
        let request = link_request(pipeline, context, target, objects)?;
        let key = link_key(pipeline, context, &request)?;
        let output_rel = request
            .output
            .strip_prefix(&pipeline.root)
            .map_or_else(|_| request.output.clone(), Path::to_path_buf);
        if context.cas.contains(&key) {
            // Cache hit: the link never runs again (HM-12 A2). The binary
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
            write_atomic(&destination, &bytes)
                .map_err(|error| CliError::Failure(error.diagnostic()))?;
            journal_event(
                journal,
                Event::CacheHit {
                    action_id: format!("link:{}", target.name),
                    key: key.to_string(),
                    tier: CacheTier::Local,
                },
            );
            linked.push((
                target.name.clone(),
                blake3::hash(&bytes).to_hex().to_string(),
                output_rel.display().to_string(),
            ));
            continue;
        }
        journal_event(
            journal,
            Event::ActionStart {
                action_id: format!("link:{}", target.name),
                domain: "link".to_owned(),
                key: String::new(),
                deps: Vec::new(),
            },
        );
        let output = session
            .link(pipeline.backend, &request, &fx)
            .map_err(CliError::Failure)?;
        let bytes = std::fs::read(&output.path).map_err(|error| CliError::Orchestration {
            detail: format!("link output is unreadable: {error}"),
        })?;
        context
            .cas
            .put(&key, &bytes, output.dur_ms)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        journal_event(
            journal,
            Event::ActionEnd {
                action_id: format!("link:{}", target.name),
                domain: "link".to_owned(),
                key: String::new(),
                dur_ms: 0,
            },
        );
        linked.push((
            target.name.clone(),
            output.digest,
            output_rel.display().to_string(),
        ));
    }
    Ok(linked)
}

/// Assembles every linked application target into its `.app` (HM-11): a
/// resource-only edit re-assembles without re-linking (A3) because no
/// tool runs here.
fn bundle_targets(
    pipeline: &Pipeline,
    context: &BuildContext,
    journal: &Journal,
    linked: &[(String, String, String)],
) -> CliResult<Vec<TargetOutputs>> {
    let copy = FileCopy::new();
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
        journal_event(
            journal,
            Event::ActionStart {
                action_id: format!("bundle:{name}"),
                domain: "bundle".to_owned(),
                key: String::new(),
                deps: Vec::new(),
            },
        );
        let plan = BundlePlan::for_target(target, executable_rel.clone())
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        let out = assemble(&plan, &pipeline.root, &copy)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        journal_event(
            journal,
            Event::ActionEnd {
                action_id: format!("bundle:{name}"),
                domain: "bundle".to_owned(),
                key: String::new(),
                dur_ms: 0,
            },
        );

        // The HM-13 re-seal: after every mutation (re-link, resource
        // edit, plist edit) the assembled tree re-seals deterministically
        // and with zero tool invocations (docs/HM-13-SIGN.md §4). The
        // reported bundle digest covers the SEALED tree.
        journal_event(
            journal,
            Event::ActionStart {
                action_id: format!("sign:{name}"),
                domain: "sign".to_owned(),
                key: String::new(),
                deps: Vec::new(),
            },
        );
        let seal = reseal(&out.app_dir).map_err(|error| CliError::Failure(error.diagnostic()))?;
        let digest =
            bundle_digest(&out.app_dir).map_err(|error| CliError::Failure(error.diagnostic()))?;
        journal_event(
            journal,
            Event::ActionEnd {
                action_id: format!("sign:{name}"),
                domain: "sign".to_owned(),
                key: String::new(),
                dur_ms: 0,
            },
        );
        outputs.push(TargetOutputs {
            name: name.clone(),
            product: target.product.to_string(),
            binary_digest: binary_digest.clone(),
            bundle_digest: digest,
            signature: Some(SignatureSummary {
                blob_sha256: seal.blob_sha256,
                code_resources_sha256: seal.code_resources_sha256,
                mechanism: mechanism_name(seal.mechanism),
            }),
        });
    }
    Ok(outputs)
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
    let inputs: Vec<LinkInput> = objects
        .iter()
        .filter(|entry| entry.target_name == target.name)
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
    Ok(LinkRequest {
        output_kind: OutputKind::Execute,
        inputs,
        libraries: Vec::new(),
        sdk_root: context.layout.sdk_root.clone(),
        platform: "macos".to_owned(),
        min_os: target.min_os.clone(),
        output: pipeline.root.join(format!("build/bin/{}", target.name)),
        flags: LinkFlags::parse(&[]).map_err(|error| CliError::Failure(error.diagnostic()))?,
    })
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

/// The A.6 `link`-domain key for one request, keyed through the HM-09 TLV
/// preimage: the ld64-shaped argv is tokenized by the [`KeyRewriter`] with
/// the CANONICAL tool name `ld` (the real ld lives under the fingerprinted
/// toolchain, so tool identity rides the fingerprint, and an absolute path
/// outside the worktree root must never enter a preimage), the sorted typed
/// object digests and the toolchain/SDK fingerprints.
fn link_key(
    pipeline: &Pipeline,
    context: &BuildContext,
    request: &LinkRequest,
) -> CliResult<ActionKey> {
    // The SDK path sits outside the worktree root; SDK identity rides the
    // A.6 `sdk_fingerprint` instead, so the key argv drops `-syslibroot`.
    let mut key_request = request.clone();
    key_request.sdk_root = None;
    let argv = build_ld64_argv(Path::new("ld"), &key_request, &pipeline.root);
    let mut builder = KeyBuilder::new(Domain::Link)
        .toolchain_fingerprint(context.fingerprints.toolchain.clone())
        .sdk_fingerprint(context.fingerprints.sdk.clone().unwrap_or_default());
    let rewriter = KeyRewriter::new(&pipeline.root);
    builder = builder.args(
        rewriter
            .rewrite_argv(&argv)
            .map_err(|error| CliError::Failure(error.diagnostic()))?,
    );
    for input in &request.inputs {
        let digest = Digest::from_str(&input.digest)
            .map_err(|error| CliError::Failure(error.diagnostic()))?;
        builder = builder.input(input.token.clone(), digest);
    }
    let backend = match pipeline.backend {
        BackendConfig::Auto => "auto",
        BackendConfig::Peregrine => "peregrine",
        BackendConfig::Ld64 => "ld64",
    };
    builder = builder
        .setting("platform", request.platform.clone())
        .setting("min_os", request.min_os.clone())
        .setting("backend", backend);
    Ok(ActionKey::of(&builder.build()))
}

/// Journals one pipeline-stage event (§9 schema).
/// Emits one typed journal event through the hbr-events sink (ADR-0007;
/// the v1 §9 string schema migrated into hbr-events at HM-11).
fn journal_event(journal: &Journal, event: Event) {
    journal.emit(event);
}

/// Mirrors the repo inputs into a fresh scratch root (§6.5): every file
/// except `build/`, `.hobereau/` and the cache dir.
fn mirror_root(pipeline: &Pipeline) -> CliResult<PathBuf> {
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-verify-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).map_err(|error| CliError::VerifyMirror {
        detail: format!("cannot create {}: {error}", scratch.display()),
    })?;
    for entry in walk_files(&pipeline.root) {
        let relative = entry
            .strip_prefix(&pipeline.root)
            .map_err(|_| CliError::VerifyMirror {
                detail: "the mirror walk escaped the root".to_owned(),
            })?;
        let first = relative
            .components()
            .next()
            .map(|component| component.as_os_str().to_string_lossy().to_string());
        if matches!(first.as_deref(), Some("build" | ".hobereau")) {
            continue;
        }
        if first.as_deref() == Some("cache") && pipeline.cache_dir.starts_with(&pipeline.root) {
            continue;
        }
        let destination = scratch.join(relative);
        std::fs::create_dir_all(
            destination
                .parent()
                .expect("mirror destinations always have a parent"),
        )
        .map_err(|error| CliError::VerifyMirror {
            detail: format!("cannot create {}: {error}", destination.display()),
        })?;
        std::fs::copy(&entry, &destination).map_err(|error| CliError::VerifyMirror {
            detail: format!("cannot copy {}: {error}", entry.display()),
        })?;
    }
    Ok(scratch)
}

/// Every file under `root`, sorted (the mirror's walk).
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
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

/// The per-target build/link summary with the digests.
fn target_output_summaries(outputs: &[TargetOutputs]) -> Vec<serde_json::Value> {
    outputs
        .iter()
        .map(|output| {
            let signature = output.signature.as_ref().map(|signature| {
                serde_json::json!({
                    "blob_sha256": signature.blob_sha256,
                    "code_resources_sha256": signature.code_resources_sha256,
                    "mechanism": signature.mechanism,
                })
            });
            serde_json::json!({
                "name": output.name,
                "product": output.product,
                "binary_digest": output.binary_digest,
                "bundle_digest": output.bundle_digest,
                "code_signature": signature,
            })
        })
        .collect()
}

/// The wire name of a seal mechanism (§5.2 `sign`-domain evidence).
fn mechanism_name(mechanism: SealMechanism) -> &'static str {
    match mechanism {
        SealMechanism::Patched { .. } => "patched",
        SealMechanism::Appended => "appended",
    }
}

/// The (name → binary digest) map of a build/link summary.
fn digests_of(summary: &serde_json::Value) -> BTreeMap<String, String> {
    summary["targets"]
        .as_array()
        .map(|targets| {
            targets
                .iter()
                .filter_map(|entry| {
                    let name = entry["name"].as_str()?.to_owned();
                    let digest = entry["binary_digest"].as_str()?.to_owned();
                    Some((name, digest))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The (name → sealed-blob digest) map of a build summary: the R0
/// evidence of the FINAL binary (the sealed bundle executable). Targets
/// without a bundle are absent.
fn sealed_digests_of(summary: &serde_json::Value) -> BTreeMap<String, String> {
    summary["targets"]
        .as_array()
        .map(|targets| {
            targets
                .iter()
                .filter_map(|entry| {
                    let name = entry["name"].as_str()?.to_owned();
                    let digest = entry["code_signature"]["blob_sha256"].as_str()?.to_owned();
                    Some((name, digest))
                })
                .collect()
        })
        .unwrap_or_default()
}
