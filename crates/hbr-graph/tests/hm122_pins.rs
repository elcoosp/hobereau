//! HM-122 acceptance pins for `hbr-graph` (`milestones/HM-122.md`),
//! quoted verbatim in the comments above each test (A.12: every pin
//! quoted above its test).
//!
//! A3 pins:
//! - A3: "Interned ids replace string ids in the hot scheduler path
//!   (bench shows at least 2x fewer allocations)."
//!
//! The allocation comparison runs through a counting global allocator:
//! the REAL scheduler path (`Scheduler::dry_schedule`, the arena the
//! run loop shares) against the string-keyed control — the pre-rewrite
//! planning shape (`BTreeMap<ActionId, _>`, a ready queue cloning the id
//! per entry) kept in this file as the measurement control only; it is
//! never a production seam.

#![deny(missing_docs)]

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CasCache, ExecCtx,
    Scheduler,
};

/// The cumulative allocation counter (dhat's heap-stats allocator; the
/// workspace's `unsafe_code = forbid` rules out a first-party counting
/// allocator, and the measurement reads DELTAS around each phase, so
/// the setup allocations stay out of every count).
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

#[global_allocator]
static GLOBAL: dhat::Alloc = dhat::Alloc;

/// The testing-mode profiler guard (dhat refuses stats reads without
/// one; a single global instance serves every measuring test).
fn profiler() -> &'static dhat::Profiler {
    static PROFILER: std::sync::OnceLock<dhat::Profiler> = std::sync::OnceLock::new();
    PROFILER.get_or_init(|| dhat::Profiler::builder().testing().build())
}

/// Counts the allocations of `body`: the dhat stats delta around the
/// call (the scheduler sets up inside the measured phase — the honest,
/// self-contained count).
fn count_allocations(body: impl FnOnce()) -> u64 {
    profiler();
    let before = dhat::HeapStats::get();
    body();
    let after = dhat::HeapStats::get();
    ALLOCATIONS.store(after.total_blocks - before.total_blocks, Ordering::Relaxed);
    after.total_blocks - before.total_blocks
}

/// A no-op action whose output is its own id (the bench shape).
struct PinAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
}

impl PinAction {
    fn new(id: &str, deps: &[&str]) -> Self {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("hm122-toolchain")
            .sdk_fingerprint("hm122-sdk")
            .arg(ArgToken::lit("fake"))
            .arg(ArgToken::lit(format!("@repo/{id}")))
            .build();
        PinAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::of(&preimage),
            deps: deps
                .iter()
                .map(|dep| ActionId::new(*dep).expect("valid dep id"))
                .collect(),
        }
    }
}

impl Action for PinAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

/// A layered DAG of `layers * width` actions: layer `n > 0` actions each
/// depend on three actions of layer `n - 1` (deterministic ids).
fn layered(layers: usize, width: usize) -> ActionGraph {
    let mut graph = ActionGraph::new();
    for layer in 0..layers {
        for index in 0..width {
            let id = format!("act_{layer:03}_{index:03}");
            let deps: Vec<String> = if layer == 0 {
                Vec::new()
            } else {
                (0..3)
                    .map(|pick| {
                        let dep_index = (index * 7 + pick * 13) % width;
                        format!("act_{:03}_{:03}", layer - 1, dep_index)
                    })
                    .collect()
            };
            let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
            graph
                .add(std::sync::Arc::new(PinAction::new(&id, &deps)))
                .expect("added");
        }
    }
    graph
}

/// A ready-queue entry of the string-keyed control — the pre-rewrite
/// `ReadyEntry` shape faithfully: the entry carried the id AND the
/// unseeded `Tie::Id(ActionId)` duplicate (two string clones per
/// insertion). Highest critical path first, ties by the (duplicated) id
/// text.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ControlEntry {
    critical_path: u64,
    id: ActionId,
    tie: ActionId,
}

/// The string-keyed control of the dry schedule: the pre-rewrite
/// planning shapes (`BTreeMap<ActionId, _>`, the ready queue cloning the
/// id per entry). The measurement control only — the production path is
/// the interned arena.
fn control_schedule(graph: &ActionGraph) -> Vec<ActionId> {
    // The pre-rewrite dry schedule validated first — the control mirrors
    // it (the shared validate cost rides both paths).
    graph.validate().expect("valid graph");
    let mut indegree: std::collections::BTreeMap<ActionId, usize> =
        std::collections::BTreeMap::new();
    let mut dependents: std::collections::BTreeMap<ActionId, Vec<ActionId>> =
        std::collections::BTreeMap::new();
    let mut critical: std::collections::BTreeMap<ActionId, u64> = std::collections::BTreeMap::new();
    for action in graph.actions() {
        indegree.insert(action.id(), action.deps().len());
        for dep in action.deps() {
            dependents.entry(dep.clone()).or_default().push(action.id());
        }
    }
    let waves = graph.waves().expect("valid graph");
    for action in graph.actions() {
        critical.insert(action.id(), action.cost_hint());
    }
    for wave in waves.iter().rev() {
        for id in wave {
            let best = dependents
                .get(id)
                .into_iter()
                .flatten()
                .map(|dependent| critical[dependent])
                .max()
                .unwrap_or(0);
            let hint = graph.get(id).expect("wave actions exist").cost_hint();
            critical.insert(id.clone(), hint.saturating_add(best));
        }
    }
    let mut ready: std::collections::BTreeSet<ControlEntry> = indegree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(id, _)| ControlEntry {
            critical_path: critical[id],
            id: id.clone(),
            tie: id.clone(),
        })
        .collect();
    let mut order = Vec::with_capacity(graph.len());
    while let Some(entry) = ready.pop_first() {
        for dependent in dependents.get(&entry.id).into_iter().flatten() {
            let count = indegree
                .get_mut(dependent)
                .expect("dependents reference known ids");
            *count -= 1;
            if *count == 0 {
                ready.insert(ControlEntry {
                    critical_path: critical[dependent],
                    id: dependent.clone(),
                    tie: dependent.clone(),
                });
            }
        }
        order.push(entry.id);
    }
    order
}

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-hm122-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A3: "Interned ids replace string ids in the hot scheduler path (bench
/// shows at least 2x fewer allocations)."
///
/// The REAL scheduler path (`Scheduler::dry_schedule` — the planning and
/// ready-queue walk the run loop shares) allocates at least 2x fewer
/// times than the string-keyed control over the same 2,000-action graph,
/// and the two schedules are IDENTICAL (the interned u32 order is the
/// string order — the HM-13 deterministic tie-break is preserved).
#[test]
fn the_interned_hot_path_allocates_half_as_much_as_the_string_control() {
    let graph = layered(40, 50);
    assert_eq!(graph.len(), 2_000);

    let expected = control_schedule(&graph);
    let cache_dir = scratch("a3-journal");
    let scheduler_graph = std::sync::Arc::new(layered(40, 50));
    let scheduler = Scheduler::new(
        std::sync::Arc::clone(&scheduler_graph),
        std::sync::Arc::new(NoCache) as std::sync::Arc<dyn CacheProvider>,
        std::sync::Arc::new(
            Journal::open(&cache_dir, &BuildId::parse("hm122-a3").expect("id")).expect("journal"),
        ),
        1,
        BuildId::parse("hm122-a3").expect("id"),
        &cache_dir,
    );
    let interned = scheduler.dry_schedule().expect("the dry schedule emits");
    assert_eq!(interned, expected, "the interned order is the string order");

    // Both setups ran uncounted above (the scheduler is built once); the
    // counted phases are the schedule walks themselves — the same work on
    // both sides (validate + planning + ready-queue unlock walk).
    let control_allocations = count_allocations(|| {
        black_box(control_schedule(&graph));
    });
    let validate_allocations = count_allocations(|| {
        scheduler_graph.validate().expect("valid");
    });
    let waves_allocations = count_allocations(|| {
        black_box(scheduler_graph.waves().expect("waves"));
    });
    let interned_allocations = count_allocations(|| {
        black_box(scheduler.dry_schedule().expect("the dry schedule emits"));
    });
    println!("A3 breakdown: validate {validate_allocations}, waves {waves_allocations}");
    // The scheduler setup allocates too (the interner, the sorted views);
    // the pin compares the counts in exact integer math.
    let doubled = interned_allocations.max(1).saturating_mul(2);
    println!("A3 allocations: control {control_allocations}, interned {interned_allocations}");
    assert!(
        control_allocations >= doubled,
        "the interned hot path must allocate at least 2x fewer (control \
         {control_allocations} vs interned {interned_allocations})"
    );
}

/// The always-miss cache provider: the dry schedule consults no cache,
/// and the run path stores every output fresh.
struct NoCache;

impl CacheProvider for NoCache {
    fn lookup(&self, _key: &hbr_cas::ActionKey) -> hbr_graph::CacheLookup {
        hbr_graph::CacheLookup::Miss
    }

    fn materialize(
        &self,
        _key: &hbr_cas::ActionKey,
        _scratch_dir: &Path,
    ) -> Result<(), Diagnostic> {
        Ok(())
    }

    fn store(
        &self,
        _key: &hbr_cas::ActionKey,
        _output: &hbr_graph::ActionOutput,
        _cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        Ok(())
    }

    fn manifest_candidates(&self, _key: &hbr_cas::ActionKey) -> usize {
        0
    }

    fn persist(&self) {}
}

/// The interned hot path serves a REAL run end to end: the scheduler run
/// over the layered graph executes every action once and succeeds (the
/// arena carries the live loop, not just the dry pass).
#[tokio::test]
async fn the_interned_scheduler_runs_the_layered_graph_end_to_end() {
    let cache_dir = scratch("a3-run");
    let provider = std::sync::Arc::new(CasCache::new(
        std::sync::Arc::new(CasStore::open(&cache_dir).expect("store opens")),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    )) as std::sync::Arc<dyn CacheProvider>;
    let journal = std::sync::Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("hm122-a3-run").expect("id")).expect("journal"),
    );
    let report = Scheduler::new(
        std::sync::Arc::new(layered(40, 50)),
        provider,
        journal,
        4,
        BuildId::parse("hm122-a3-run").expect("id"),
        &cache_dir,
    )
    .run()
    .await
    .expect("the run completes");
    assert!(report.is_success(), "the run succeeds");
    assert_eq!(report.ran, 2_000, "every action ran once");
}
