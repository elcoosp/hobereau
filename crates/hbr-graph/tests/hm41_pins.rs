//! HM-41 acceptance pins (milestones/HM-41.md), each quoted verbatim in a
//! comment above the test that encodes it (ARCHITECTURE testing-tiers
//! convention), plus one test per HM-41 scope bullet that has no pin:
//! the seeded deterministic scheduler (tie interleavings), the recorded
//! cost history flowing through the state store, the CPU pool, and the
//! resolve-dynamic pass.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, ActionWeight, CacheLookup,
    CacheProvider, ExecCtx, OutputSlot, ResourcePool, Scheduler, StateStore,
};

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-hm41-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The handles one [`FakeScan`] hands to its test: the scan (with its
/// shared counters inside), the scan's run counter, the expanded batch's
/// run counter and the expanded batch's start log.
type ScanParts = (
    FakeScan,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<String>>>,
);

/// A deterministic key for a fake action (token-shaped argv only).
fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("hm41-test-toolchain")
        .sdk_fingerprint("hm41-test-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// Instrumentation for the A4 pin: tracks the sum of memory weights of the
/// actions running concurrently, and their peak.
#[derive(Clone, Default)]
struct MemProbe {
    live_mb: Arc<AtomicU64>,
    max_mb: Arc<AtomicU64>,
    live_count: Arc<AtomicUsize>,
    max_count: Arc<AtomicUsize>,
}

impl MemProbe {
    fn enter(&self, weight: ActionWeight) {
        let mem = self
            .live_mb
            .fetch_add(u64::from(weight.mem_mb), Ordering::SeqCst)
            + u64::from(weight.mem_mb);
        self.max_mb.fetch_max(mem, Ordering::SeqCst);
        let count = self.live_count.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_count.fetch_max(count, Ordering::SeqCst);
    }

    fn exit(&self, weight: ActionWeight) {
        self.live_mb
            .fetch_sub(u64::from(weight.mem_mb), Ordering::SeqCst);
        self.live_count.fetch_sub(1, Ordering::SeqCst);
    }

    /// The peak concurrent memory weight observed, MiB.
    fn max_mem(&self) -> u64 {
        self.max_mb.load(Ordering::SeqCst)
    }

    /// The peak concurrent action count observed.
    fn max_count(&self) -> usize {
        self.max_count.load(Ordering::SeqCst)
    }
}

/// A fake action produced by an expansion (or added as a plain base
/// action): counts invocations, records start/end into a shared log and
/// optionally instruments the A4 memory probe.
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    weight: ActionWeight,
    outputs: Vec<OutputSlot>,
    runs: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
    probe: Option<MemProbe>,
}

impl FakeAction {
    fn new(id: &str, deps: &[&str], runs: Arc<AtomicUsize>, log: Arc<Mutex<Vec<String>>>) -> Self {
        FakeAction {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
            weight: ActionWeight::single_core(),
            outputs: Vec::new(),
            runs,
            log,
            probe: None,
        }
    }

    fn with_weight(mut self, weight: ActionWeight) -> Self {
        self.weight = weight;
        self
    }

    fn with_output(mut self, path: &str) -> Self {
        self.outputs
            .push(OutputSlot::new(0, path).expect("valid output slot"));
        self
    }

    fn with_probe(mut self, probe: MemProbe) -> Self {
        self.probe = Some(probe);
        self
    }
}

impl Action for FakeAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("fake")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn weight(&self) -> ActionWeight {
        self.weight
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        self.outputs.clone()
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        if let Some(probe) = &self.probe {
            probe.enter(self.weight);
        }
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.log
            .lock()
            .expect("log lock")
            .push(format!("start:{}", self.id));
        std::thread::sleep(Duration::from_millis(2));
        self.log
            .lock()
            .expect("log lock")
            .push(format!("end:{}", self.id));
        if let Some(probe) = &self.probe {
            probe.exit(self.weight);
        }
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

/// What an expansion point expands into after it settles. The `Modules`
/// plan is the honest scan: one `compile:<module>` action per module, each
/// depending on the scan itself, chained in module order — a deterministic
/// function of the action's settled state, identical on the run and the
/// cache-hit path. The other plans plant the A1 validation faults.
enum ExpansionPlan {
    /// One compile action per module, chained in order.
    Modules(&'static [&'static str]),
    /// Two actions depending on each other (`dx -> dy -> dx`).
    Cycle,
    /// One action re-using a base action's id.
    DuplicateOf(&'static str),
    /// One action depending on a never-added action.
    UnknownDep,
    /// One action declaring an output path a base action already owns.
    OutputConflict,
    /// One action whose weight exceeds any sane pool (A4 fail-closed).
    Overweight,
}

/// A fake scan action: the HM-41 expansion point. Its `expand` derives the
/// batch from the plan above; the expanded actions share one run counter
/// and one log so tests can prove exactly-once execution and ordering.
struct FakeScan {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    plan: ExpansionPlan,
    runs: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
    expanded_runs: Arc<AtomicUsize>,
    expanded_log: Arc<Mutex<Vec<String>>>,
}

impl FakeScan {
    fn new(id: &str, deps: &[&str], plan: ExpansionPlan) -> Self {
        FakeScan {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
            plan,
            runs: Arc::new(AtomicUsize::new(0)),
            log: Arc::new(Mutex::new(Vec::new())),
            expanded_runs: Arc::new(AtomicUsize::new(0)),
            expanded_log: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn into_parts(self) -> ScanParts {
        let runs = Arc::clone(&self.runs);
        let expanded_runs = Arc::clone(&self.expanded_runs);
        let expanded_log = Arc::clone(&self.expanded_log);
        (self, runs, expanded_runs, expanded_log)
    }

    /// Builds one expanded compile action (shared counters and log).
    fn expanded(&self, id: &str, deps: Vec<ActionId>) -> Arc<dyn Action> {
        let mut action = FakeAction::new(
            id,
            &[],
            Arc::clone(&self.expanded_runs),
            Arc::clone(&self.expanded_log),
        );
        action.deps = deps;
        Arc::new(action)
    }
}

impl Action for FakeScan {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("scan")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    /// HM-41 A2: the expansion point is declared, so the plan dump lists it.
    fn may_expand(&self) -> bool {
        true
    }

    /// HM-41 A1: the batch the scheduler validates and absorbs after the
    /// scan settles (after a run *or* a cache hit — the batch is a
    /// deterministic function of the settled state).
    fn expand(&self, _ctx: &ExecCtx) -> Vec<Arc<dyn Action>> {
        match &self.plan {
            ExpansionPlan::Modules(modules) => {
                let mut batch: Vec<Arc<dyn Action>> = Vec::new();
                let mut previous: Option<ActionId> = None;
                for module in *modules {
                    let mut deps = vec![self.id.clone()];
                    if let Some(prev) = previous.clone() {
                        deps.push(prev);
                    }
                    let action = self.expanded(&format!("compile:{module}"), deps);
                    previous = Some(ActionId::new(format!("compile:{module}")).expect("valid id"));
                    batch.push(action);
                }
                batch
            }
            ExpansionPlan::Cycle => {
                let x = self.expanded("dx", vec![ActionId::new("dy").expect("valid id")]);
                let y = self.expanded("dy", vec![ActionId::new("dx").expect("valid id")]);
                vec![x, y]
            }
            ExpansionPlan::DuplicateOf(base) => {
                vec![self.expanded(base, Vec::new())]
            }
            ExpansionPlan::UnknownDep => {
                vec![self.expanded("ghostly", vec![ActionId::new("ghost").expect("valid id")])]
            }
            ExpansionPlan::OutputConflict => {
                let mut action = FakeAction::new(
                    "conflicter",
                    &[],
                    Arc::clone(&self.expanded_runs),
                    Arc::clone(&self.expanded_log),
                );
                action
                    .outputs
                    .push(OutputSlot::new(0, "@repo/build/owned.bin").expect("valid slot"));
                vec![Arc::new(action)]
            }
            ExpansionPlan::Overweight => {
                let mut action = FakeAction::new(
                    "heavy",
                    &[],
                    Arc::clone(&self.expanded_runs),
                    Arc::clone(&self.expanded_log),
                );
                action.weight = ActionWeight {
                    cpu: 1,
                    mem_mb: 5_000,
                };
                vec![Arc::new(action)]
            }
        }
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.log
            .lock()
            .expect("log lock")
            .push(format!("start:{}", self.id));
        std::thread::sleep(Duration::from_millis(2));
        self.log
            .lock()
            .expect("log lock")
            .push(format!("end:{}", self.id));
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

struct Fixture {
    cache: Arc<CountingCache>,
    journal: Arc<Journal>,
    cache_dir: PathBuf,
}

/// A counting wrapper that proves the scheduler drives the
/// [`CacheProvider`] seam (the HM-13 double, reused).
struct CountingCache {
    inner: hbr_graph::CasCache,
}

impl CacheProvider for CountingCache {
    fn lookup(&self, key: &ActionKey) -> CacheLookup {
        self.inner.lookup(key)
    }

    fn materialize(
        &self,
        key: &ActionKey,
        scratch_dir: &std::path::Path,
    ) -> Result<(), Diagnostic> {
        self.inner.materialize(key, scratch_dir)
    }

    fn store(
        &self,
        key: &ActionKey,
        output: &ActionOutput,
        cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        self.inner.store(key, output, cost_ms)
    }
}

fn fixture(label: &str) -> Fixture {
    let cache_dir = scratch(label);
    let cache = Arc::new(CountingCache {
        inner: hbr_graph::CasCache::new(
            Arc::new(CasStore::open(&cache_dir).expect("store opens")),
            ActionCache::open(&cache_dir).expect("action cache opens"),
        ),
    });
    let journal = Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("hm41-test").expect("id"))
            .expect("journal opens"),
    );
    Fixture {
        cache,
        journal,
        cache_dir,
    }
}

fn scheduler(graph: ActionGraph, fx: &Fixture, jobs: usize, build_id: &str) -> Scheduler {
    Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.cache) as Arc<dyn CacheProvider>,
        Arc::clone(&fx.journal),
        jobs,
        BuildId::parse(build_id).expect("id"),
        &fx.cache_dir,
    )
}

fn starts_of(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    log.lock()
        .expect("log lock")
        .iter()
        .filter(|line| line.starts_with("start:"))
        .map(|line| line[6..].to_owned())
        .collect()
}

// HM-41 A1: "An action may expand into new actions after it runs; expanded
// actions obey cycle and output-conflict validation."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_expansion_lands_validated_actions_and_runs_them_end_to_end() {
    let fx = fixture("a1-dynamic");
    let (scan, scan_runs, expanded_runs, expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::Modules(&["alpha", "beta"])).into_parts();
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let report = scheduler(graph, &fx, 2, "a1-build")
        .run()
        .await
        .expect("runs");

    assert_eq!(scan_runs.load(Ordering::SeqCst), 1, "the scan ran once");
    assert_eq!(
        expanded_runs.load(Ordering::SeqCst),
        2,
        "A1: both expanded actions ran exactly once"
    );
    assert_eq!(report.ran, 3, "scan + two expanded actions");
    assert_eq!(report.expanded, 2, "the report counts the expanded actions");
    assert!(report.is_success(), "{:?}", report.diagnostics);

    // The expanded batch carries the declared dependencies: the chain
    // compile:alpha -> compile:beta executed in dependency order.
    let starts = starts_of(&expanded_log);
    let alpha = starts
        .iter()
        .position(|id| id == "compile:alpha")
        .expect("compile:alpha started");
    let beta = starts
        .iter()
        .position(|id| id == "compile:beta")
        .expect("compile:beta started");
    assert!(
        alpha < beta,
        "A1: expanded actions honor their declared dependency order ({starts:?})"
    );
}

// HM-41 A1 (cycle half): an expansion that would close a cycle is rejected
// with the cycle diagnostic and none of the batch runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_expanded_cycle_is_rejected_with_hbr_0202() {
    let fx = fixture("a1-cycle");
    let (scan, _scan_runs, expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::Cycle).into_parts();
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let report = scheduler(graph, &fx, 2, "a1-cycle-build")
        .run()
        .await
        .expect("the run itself completes");

    assert_eq!(report.expanded, 0, "the invalid batch never landed");
    assert_eq!(
        expanded_runs.load(Ordering::SeqCst),
        0,
        "the batch never ran"
    );
    assert_eq!(
        report.failed, 1,
        "the expansion point reports the rejection"
    );
    assert_eq!(
        report.diagnostics[0].code().to_string(),
        "HBR-0202",
        "A1: expanded actions obey cycle validation"
    );
    assert!(!report.is_success());
}

// HM-41 A1 (output-conflict half): an expanded action claiming an output a
// base action already owns is rejected with HBR-0205.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_expanded_output_conflict_is_rejected_with_hbr_0205() {
    let fx = fixture("a1-conflict");
    let (scan, _scan_runs, expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::OutputConflict).into_parts();
    let owner = FakeAction::new(
        "owner",
        &[],
        Arc::new(AtomicUsize::new(0)),
        Arc::new(Mutex::new(Vec::new())),
    )
    .with_output("@repo/build/owned.bin");
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(owner)).expect("added");
    graph.add(Arc::new(scan)).expect("added");
    let report = scheduler(graph, &fx, 2, "a1-conflict-build")
        .run()
        .await
        .expect("the run itself completes");

    assert_eq!(report.expanded, 0, "the conflicting batch never landed");
    assert_eq!(expanded_runs.load(Ordering::SeqCst), 0);
    assert_eq!(
        report.diagnostics[0].code().to_string(),
        "HBR-0205",
        "A1: expanded actions obey output-conflict validation"
    );
    assert_eq!(report.failed, 1);
}

// HM-41 A1 (shape faults): a duplicate id and an unknown dependency are
// rejected with the invalid-graph diagnostic.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_expanded_duplicate_id_and_unknown_dep_are_rejected_with_hbr_0201() {
    let fx = fixture("a1-dup");
    let (scan, _scan_runs, expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::DuplicateOf("existing")).into_parts();
    let existing = FakeAction::new(
        "existing",
        &[],
        Arc::new(AtomicUsize::new(0)),
        Arc::new(Mutex::new(Vec::new())),
    );
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(existing)).expect("added");
    graph.add(Arc::new(scan)).expect("added");
    let report = scheduler(graph, &fx, 2, "a1-dup-build")
        .run()
        .await
        .expect("the run itself completes");
    assert_eq!(report.expanded, 0);
    assert_eq!(expanded_runs.load(Ordering::SeqCst), 0);
    assert_eq!(report.diagnostics[0].code().to_string(), "HBR-0201");

    let fx = fixture("a1-ghost");
    let (scan, _scan_runs, expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::UnknownDep).into_parts();
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let report = scheduler(graph, &fx, 2, "a1-ghost-build")
        .run()
        .await
        .expect("the run itself completes");
    assert_eq!(report.expanded, 0);
    assert_eq!(expanded_runs.load(Ordering::SeqCst), 0);
    assert_eq!(report.diagnostics[0].code().to_string(), "HBR-0201");
}

// HM-41 A1 (cache half): an expansion point served from the cache still
// expands — the batch is a deterministic function of the settled output,
// so a no-change rebuild schedules the expanded actions without running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_cached_expansion_point_still_expands_and_hits() {
    let fx = fixture("a1-cached");
    let (scan, _scan_runs, _expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::Modules(&["alpha"])).into_parts();
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let first = scheduler(graph, &fx, 2, "a1-cache-1")
        .run()
        .await
        .expect("runs");
    assert_eq!(first.ran, 2, "scan + compile:alpha ran");

    let (scan, scan_runs, expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::Modules(&["alpha"])).into_parts();
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let second = scheduler(graph, &fx, 2, "a1-cache-2")
        .run()
        .await
        .expect("runs");
    assert_eq!(second.cached, 2, "scan + compile:alpha came from the cache");
    assert_eq!(second.expanded, 1, "the cache hit still expanded");
    assert_eq!(scan_runs.load(Ordering::SeqCst), 0, "run() never called");
    assert_eq!(
        expanded_runs.load(Ordering::SeqCst),
        0,
        "the expanded action's run() never called either"
    );
}

// HM-41 A2: "plan --dry-run is stable and lists dynamic expansion points."
#[test]
fn a2_plan_json_lists_expansion_points_and_is_stable() {
    let mut graph = ActionGraph::new();
    graph
        .add(Arc::new(FakeScan::new(
            "scan",
            &[],
            ExpansionPlan::Modules(&[]),
        )))
        .expect("added");
    graph
        .add(Arc::new(FakeScan::new(
            "scan2",
            &[],
            ExpansionPlan::Modules(&[]),
        )))
        .expect("added");
    graph
        .add(Arc::new(FakeAction::new(
            "plain",
            &[],
            Arc::new(AtomicUsize::new(0)),
            Arc::new(Mutex::new(Vec::new())),
        )))
        .expect("added");

    let first = hbr_graph::plan_json(&graph).expect("plan emits");
    let second = hbr_graph::plan_json(&graph).expect("plan emits");
    assert_eq!(first, second, "A2: the plan dump is stable across runs");

    let value: serde_json::Value = serde_json::from_str(&first).expect("plan is JSON");
    let points: Vec<&str> = value["expansion_points"]
        .as_array()
        .expect("expansion_points array")
        .iter()
        .map(|v| v.as_str().expect("point is a string"))
        .collect();
    assert_eq!(
        points,
        vec!["scan", "scan2"],
        "A2: the plan lists the dynamic expansion points, sorted"
    );

    let ids: Vec<String> = graph
        .expansion_points()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(ids, vec!["scan", "scan2"]);

    let mut plain = ActionGraph::new();
    plain
        .add(Arc::new(FakeAction::new(
            "plain",
            &[],
            Arc::new(AtomicUsize::new(0)),
            Arc::new(Mutex::new(Vec::new())),
        )))
        .expect("added");
    let value: serde_json::Value =
        serde_json::from_str(&hbr_graph::plan_json(&plain).expect("plan emits"))
            .expect("plan is JSON");
    assert_eq!(
        value["expansion_points"]
            .as_array()
            .expect("expansion_points array")
            .len(),
        0,
        "a graph without expansion points lists none"
    );
}

// HM-41 A2 (scope: "--resolve-dynamic runs scan actions only"): the
// resolve pass runs exactly the expansion points and their dependency
// closure, collects the validated expansions and runs nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_resolve_dynamic_runs_only_the_scan_closure_and_collects_expansions() {
    let fx = fixture("a2-resolve");
    let (scan, scan_runs, expanded_runs, _expanded_log) = FakeScan::new(
        "scan",
        &["setup"],
        ExpansionPlan::Modules(&["alpha", "beta"]),
    )
    .into_parts();
    let independent_runs = Arc::new(AtomicUsize::new(0));
    let independent = FakeAction::new(
        "independent",
        &[],
        Arc::clone(&independent_runs),
        Arc::new(Mutex::new(Vec::new())),
    );
    let setup_runs = Arc::new(AtomicUsize::new(0));
    let setup = FakeAction::new(
        "setup",
        &[],
        Arc::clone(&setup_runs),
        Arc::new(Mutex::new(Vec::new())),
    );
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(setup)).expect("added");
    graph.add(Arc::new(scan)).expect("added");
    graph.add(Arc::new(independent)).expect("added");

    let report = scheduler(graph, &fx, 2, "a2-resolve-build")
        .resolve_dynamic()
        .await
        .expect("resolves");

    assert_eq!(setup_runs.load(Ordering::SeqCst), 1, "the closure ran");
    assert_eq!(scan_runs.load(Ordering::SeqCst), 1, "the scan point ran");
    assert_eq!(
        expanded_runs.load(Ordering::SeqCst),
        0,
        "resolve-dynamic runs scan actions only — never the expansions"
    );
    assert_eq!(
        independent_runs.load(Ordering::SeqCst),
        0,
        "actions outside the scan closure never ran"
    );
    let expansions: BTreeMap<String, Vec<String>> = report
        .expansions
        .iter()
        .map(|(point, batch)| {
            (
                point.as_str().to_owned(),
                batch.iter().map(ToString::to_string).collect(),
            )
        })
        .collect();
    assert_eq!(
        expansions.get("scan").map_or(&[][..], Vec::as_slice),
        ["compile:alpha", "compile:beta"],
        "the validated expansion batch is collected per point"
    );
    assert!(report.is_success(), "{:?}", report.diagnostics);
    assert_eq!(report.ran, 2, "setup + scan ran; nothing else");
}

// HM-41 A3: "With cost history, the scheduler starts the critical-path
// action before off-path actions (seeded simulation test)."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a3_recorded_cost_history_starts_the_critical_path_first_across_seeds() {
    let history: BTreeMap<ActionId, u64> = BTreeMap::from([
        (ActionId::new("z").expect("id"), 50),
        (ActionId::new("c").expect("id"), 1),
    ]);
    for seed in [0u64, 1, 2, 7, 1337] {
        let fx = fixture(&format!("a3-seed-{seed}"));
        let log = Arc::new(Mutex::new(Vec::new()));
        let build = |id: &str, deps: &[&str]| {
            FakeAction::new(id, deps, Arc::new(AtomicUsize::new(0)), Arc::clone(&log))
        };
        let actions = vec![
            build("a", &[]),
            build("z", &["a"]),
            build("c", &["a"]),
            build("d", &["z", "c"]),
        ];
        let mut graph = ActionGraph::new();
        for action in actions {
            graph.add(Arc::new(action)).expect("added");
        }
        let report = scheduler(graph, &fx, 1, "a3-build")
            .with_seed(seed)
            .with_cost_history(history.clone())
            .run()
            .await
            .expect("runs");
        assert!(report.is_success());

        let starts = starts_of(&log);
        assert_eq!(
            starts,
            ["a", "z", "c", "d"],
            "A3: with cost history the critical-path action starts before the \
             off-path ones (seed {seed}); got {starts:?}"
        );
    }
}

// HM-41 A3 (history source): the scheduler records every executed action's
// duration into the state store, and the recorded costs drive the
// critical-path priority on the next planning pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a3_costs_are_recorded_into_state_and_drive_the_priority() {
    let state_dir = scratch("a3-state");
    let store = StateStore::open(&state_dir).expect("state opens");
    let fx = fixture("a3-record");
    let log = Arc::new(Mutex::new(Vec::new()));
    let build = |id: &str, deps: &[&str]| {
        FakeAction::new(id, deps, Arc::new(AtomicUsize::new(0)), Arc::clone(&log))
    };
    let actions = vec![
        build("a", &[]),
        build("z", &["a"]),
        build("c", &["a"]),
        build("d", &["z", "c"]),
    ];
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(Arc::new(action)).expect("added");
    }
    let report = scheduler(graph, &fx, 1, "a3-record-build")
        .with_state(StateStore::open(&state_dir).expect("reopens"))
        .run()
        .await
        .expect("runs");
    assert!(report.is_success());

    let loaded = store.load();
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    for id in ["a", "z", "c", "d"] {
        let record = &loaded.records[&ActionId::new(id).expect("id")];
        assert!(
            record.cost_ms > 0,
            "the executed action's recorded duration is persisted ({id})"
        );
    }

    // Hand-seeded history: z cost 50 ms, c cost 1 ms, everything else
    // unrecorded. The dry schedule (planning pass) must start the
    // critical-path branch first even though every cost_hint is zero.
    let mut records = BTreeMap::new();
    for (id, cost) in [("a", 5), ("z", 50), ("c", 1), ("d", 2)] {
        records.insert(
            ActionId::new(id).expect("id"),
            hbr_graph::ActionRecord {
                action_id: id.to_owned(),
                declared_key: format!("hbr:v1:module:{id}"),
                output_digest: String::new(),
                toolchain: String::new(),
                sdk: String::new(),
                inputs: BTreeMap::new(),
                dep_outputs: BTreeMap::new(),
                cost_ms: cost,
            },
        );
    }
    store.save(&records).expect("records saved");

    let build = |id: &str, deps: &[&str]| {
        FakeAction::new(
            id,
            deps,
            Arc::new(AtomicUsize::new(0)),
            Arc::new(Mutex::new(Vec::new())),
        )
    };
    let actions = vec![
        build("a", &[]),
        build("z", &["a"]),
        build("c", &["a"]),
        build("d", &["z", "c"]),
    ];
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(Arc::new(action)).expect("added");
    }
    let order: Vec<String> = scheduler(graph, &fx, 1, "a3-priority-build")
        .with_state(StateStore::open(&state_dir).expect("reopens"))
        .dry_schedule()
        .expect("dags schedule")
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        order,
        ["a", "z", "c", "d"],
        "recorded costs, not the zero hints, drive the critical-path priority"
    );
}

// HM-41 scope: "Seeded deterministic scheduler for tests exploring
// interleavings" — the same seed reproduces the same admission order
// (`--jobs 1` makes the start order equal the admission order), the
// unseeded scheduler keeps the HM-13 id tie-break, and different seeds
// explore different (valid) orders of equal-priority work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seeded_scheduler_is_deterministic_per_seed_and_explores_tie_orders() {
    let wide = |log: Arc<Mutex<Vec<String>>>| {
        let mut graph = ActionGraph::new();
        for i in 0..8 {
            graph
                .add(Arc::new(FakeAction::new(
                    &format!("n{i}"),
                    &[],
                    Arc::new(AtomicUsize::new(0)),
                    Arc::clone(&log),
                )))
                .expect("added");
        }
        graph
    };
    let mut orders: Vec<Vec<String>> = Vec::new();
    for seed in [0u64, 1, 2, 3, 4] {
        let log = Arc::new(Mutex::new(Vec::new()));
        let graph = wide(Arc::clone(&log));
        let fx = fixture(&format!("seed-{seed}"));
        let first = scheduler(graph, &fx, 1, "seeded-1")
            .with_seed(seed)
            .run()
            .await
            .expect("runs");
        assert!(first.is_success());
        let order = starts_of(&log);
        assert_eq!(order.len(), 8, "every root started");

        let log = Arc::new(Mutex::new(Vec::new()));
        let graph = wide(Arc::clone(&log));
        let fx = fixture(&format!("seed-{seed}-again"));
        scheduler(graph, &fx, 1, "seeded-2")
            .with_seed(seed)
            .run()
            .await
            .expect("runs");
        assert_eq!(
            order,
            starts_of(&log),
            "the same seed reproduces the same admission order"
        );
        orders.push(order);
    }
    let distinct: std::collections::BTreeSet<Vec<String>> = orders.clone().into_iter().collect();
    assert!(
        distinct.len() >= 2,
        "different seeds explore different tie orders: {orders:?}"
    );

    // Unseeded: the HM-13 deterministic tie-break (smallest id first).
    let log = Arc::new(Mutex::new(Vec::new()));
    let graph = wide(Arc::clone(&log));
    let fx = fixture("unseeded");
    scheduler(graph, &fx, 1, "unseeded-build")
        .run()
        .await
        .expect("runs");
    let starts = starts_of(&log);
    let mut sorted = starts.clone();
    sorted.sort();
    assert_eq!(starts, sorted, "without a seed ties break by smallest id");
}

// HM-41 A4: "Memory-weighted actions never exceed the configured memory
// pool (instrumented test)."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a4_memory_weighted_actions_never_exceed_the_pool() {
    let fx = fixture("a4-mem");
    let probe = MemProbe::default();
    let mut graph = ActionGraph::new();
    for i in 0..6 {
        graph
            .add(Arc::new(
                FakeAction::new(
                    &format!("m{i}"),
                    &[],
                    Arc::new(AtomicUsize::new(0)),
                    Arc::new(Mutex::new(Vec::new())),
                )
                .with_weight(ActionWeight {
                    cpu: 1,
                    mem_mb: 300,
                })
                .with_probe(probe.clone()),
            ))
            .expect("added");
    }
    let report = scheduler(graph, &fx, 4, "a4-mem-build")
        .with_pool(ResourcePool::new(4, 1_000))
        .run()
        .await
        .expect("runs");
    assert!(report.is_success(), "{:?}", report.diagnostics);
    assert_eq!(report.ran, 6, "every action ran eventually");
    let peak = probe.max_mem();
    assert!(
        peak <= 1_000,
        "A4: the concurrent memory weight never exceeds the pool (peak {peak})"
    );
    assert!(
        peak > 300,
        "the actions actually ran concurrently (peak {peak})"
    );
}

// HM-41 scope: "ResourcePool (cpu slots, memory MB) with action weights" —
// the CPU slots bind even when the jobs bound is generous.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a4_cpu_pool_never_exceeded_even_with_generous_jobs() {
    let fx = fixture("a4-cpu");
    let probe = MemProbe::default();
    let mut graph = ActionGraph::new();
    for i in 0..6 {
        graph
            .add(Arc::new(
                FakeAction::new(
                    &format!("c{i}"),
                    &[],
                    Arc::new(AtomicUsize::new(0)),
                    Arc::new(Mutex::new(Vec::new())),
                )
                .with_weight(ActionWeight { cpu: 1, mem_mb: 0 })
                .with_probe(probe.clone()),
            ))
            .expect("added");
    }
    let report = scheduler(graph, &fx, 8, "a4-cpu-build")
        .with_pool(ResourcePool::new(2, 100_000))
        .run()
        .await
        .expect("runs");
    assert!(report.is_success());
    assert_eq!(report.ran, 6);
    let peak = probe.max_count();
    assert!(
        peak <= 2,
        "the CPU slots bound the concurrency even with --jobs 8 (peak {peak})"
    );
}

// HM-41 scope (fail-closed): an action whose declared weight exceeds the
// pool's total capacity can never start — the run refuses before any
// action runs instead of deadlocking the pool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a4_overweight_action_fails_closed_before_running_anything() {
    let fx = fixture("a4-overweight");
    let runs = Arc::new(AtomicUsize::new(0));
    let heavy = FakeAction::new(
        "heavy",
        &[],
        Arc::clone(&runs),
        Arc::new(Mutex::new(Vec::new())),
    )
    .with_weight(ActionWeight {
        cpu: 1,
        mem_mb: 5_000,
    });
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(heavy)).expect("added");
    let error = scheduler(graph, &fx, 4, "a4-overweight-build")
        .with_pool(ResourcePool::new(4, 1_000))
        .run()
        .await
        .expect_err("the overweight action refuses the run");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0213",
        "the overweight diagnostic is registered"
    );
    assert_eq!(runs.load(Ordering::SeqCst), 0, "nothing ran");
}

// HM-41 scope (fail-closed): an expanded action whose weight exceeds the
// pool is rejected like any other invalid batch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a4_expanded_overweight_batch_is_rejected_with_hbr_0213() {
    let fx = fixture("a4-expanded-overweight");
    let (scan, _scan_runs, expanded_runs, _expanded_log) =
        FakeScan::new("scan", &[], ExpansionPlan::Overweight).into_parts();
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let report = scheduler(graph, &fx, 4, "a4-expanded-build")
        .with_pool(ResourcePool::new(4, 1_000))
        .run()
        .await
        .expect("the run itself completes");
    assert_eq!(report.expanded, 0);
    assert_eq!(
        expanded_runs.load(Ordering::SeqCst),
        0,
        "the batch never ran"
    );
    assert_eq!(report.diagnostics[0].code().to_string(), "HBR-0213");
    assert_eq!(report.failed, 1);
}
