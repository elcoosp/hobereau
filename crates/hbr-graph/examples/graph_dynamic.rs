//! HM-41 demo: dynamic expansion, resource pools, recorded costs and the
//! resolve pass end to end on fakes — build 1 runs a module scan that
//! expands into a chained compile batch (the batch re-validates the HM-12
//! invariants over the union graph, joins the live planning data and
//! executes under a `ResourcePool`); build 2 serves everything from the
//! cache and still expands (the batch derives from the settled output);
//! a resolve pass runs the scan closure only and collects the validated
//! expansions without running them; the recorded `cost_ms` of build 1
//! drives build 2's critical-path priority (all fakes, no real tools).
//!
//! Run with: `cargo run -p hbr-graph --example graph_dynamic`

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, ActionWeight, CacheProvider, CasCache,
    ExecCtx, ResolveReport, ResourcePool, RunReport, Scheduler,
};

fn cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-hm41-demo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("cache dir");
    dir
}

fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("demo-toolchain")
        .sdk_fingerprint("demo-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// A fake compile action: sleeps 2 ms so the recorded costs are visible.
struct FakeCompile {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    runs: Arc<AtomicUsize>,
}

impl FakeCompile {
    fn new(id: &str, deps: Vec<ActionId>, runs: &Arc<AtomicUsize>) -> Self {
        FakeCompile {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            deps,
            runs: Arc::clone(runs),
        }
    }
}

impl Action for FakeCompile {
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

    /// A compile claims one core and 128 MiB of the pool.
    fn weight(&self) -> ActionWeight {
        ActionWeight {
            cpu: 1,
            mem_mb: 128,
        }
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(2));
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

/// The module scan (HM-41's expansion point): it "discovers" a fixed
/// module list and expands into one chained compile action per module —
/// a deterministic function of its settled output, identical on the run
/// and the cache-hit path.
struct ModuleScan {
    id: ActionId,
    key: ActionKey,
    modules: &'static [&'static str],
    runs: Arc<AtomicUsize>,
    expanded_runs: Arc<AtomicUsize>,
}

impl ModuleScan {
    fn new(modules: &'static [&'static str]) -> Self {
        ModuleScan {
            id: ActionId::new("scan").expect("valid id"),
            key: key_for("scan"),
            modules,
            runs: Arc::new(AtomicUsize::new(0)),
            expanded_runs: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl Action for ModuleScan {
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
        &[]
    }

    fn may_expand(&self) -> bool {
        true
    }

    fn expand(&self, _ctx: &ExecCtx) -> Vec<Arc<dyn Action>> {
        let mut batch: Vec<Arc<dyn Action>> = Vec::new();
        let mut previous: Option<ActionId> = None;
        for module in self.modules {
            let id = format!("compile:{module}");
            let mut deps = vec![self.id.clone()];
            if let Some(prev) = previous.clone() {
                deps.push(prev);
            }
            batch.push(Arc::new(FakeCompile::new(&id, deps, &self.expanded_runs)));
            previous = Some(ActionId::new(id).expect("valid id"));
        }
        batch
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(2));
        Ok(ActionOutput {
            payload: self.modules.join(",").into_bytes(),
        })
    }
}

/// One scheduler run over a fresh scan (same keys every build).
fn run_build(
    cache: &Arc<dyn CacheProvider>,
    cache_dir: &Path,
    scan: ModuleScan,
    scan_runs: &Arc<AtomicUsize>,
    expanded_runs: &Arc<AtomicUsize>,
    build: &str,
) -> RunReport {
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let journal =
        Arc::new(Journal::open(cache_dir, &BuildId::parse(build).expect("id")).expect("journal"));
    let report = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            Scheduler::new(
                Arc::new(graph),
                Arc::clone(cache),
                journal,
                4,
                BuildId::parse(build).expect("id"),
                cache_dir,
            )
            .with_pool(ResourcePool::new(4, 512))
            .with_cost_history([
                (ActionId::new("scan").expect("id"), 12),
                (ActionId::new("compile:swift-ui").expect("id"), 40),
                (ActionId::new("compile:swift-model").expect("id"), 6),
            ])
            .run()
            .await
            .expect("runs")
        });
    println!(
        "  {build}: ran={} cached={} expanded={} (scan {}x, expanded {}x)",
        report.ran,
        report.cached,
        report.expanded,
        scan_runs.swap(0, Ordering::SeqCst),
        expanded_runs.swap(0, Ordering::SeqCst),
    );
    report
}

fn main() {
    let cache_dir = cache_dir();
    let cache: Arc<dyn CacheProvider> = Arc::new(CasCache::new(
        Arc::new(CasStore::open(&cache_dir).expect("store opens")),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    ));

    let scan = ModuleScan::new(&["swift-model", "swift-ui"]);
    let (scan_runs, expanded_runs) = (Arc::clone(&scan.runs), Arc::clone(&scan.expanded_runs));
    println!("build 1 (cold, pool 4 slots / 512 MiB):");
    let report = run_build(
        &cache,
        &cache_dir,
        scan,
        &scan_runs,
        &expanded_runs,
        "build-1",
    );
    assert!(report.is_success(), "build 1 succeeds");
    assert_eq!(report.expanded, 2, "the scan expanded two compiles");

    println!("build 2 (fully cached, expansion still lands):");
    let scan = ModuleScan::new(&["swift-model", "swift-ui"]);
    let (scan_runs, expanded_runs) = (Arc::clone(&scan.runs), Arc::clone(&scan.expanded_runs));
    let report = run_build(
        &cache,
        &cache_dir,
        scan,
        &scan_runs,
        &expanded_runs,
        "build-2",
    );
    assert!(report.is_success(), "build 2 succeeds");
    assert_eq!(report.cached, 3, "scan + two compiles came from the cache");
    assert_eq!(report.expanded, 2, "the cache hit still expanded");

    println!("resolve pass (scan actions only, expansions collected):");
    let scan = ModuleScan::new(&["swift-model", "swift-ui"]);
    let expanded_runs = Arc::clone(&scan.expanded_runs);
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(scan)).expect("added");
    let journal = Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("resolve").expect("id")).expect("journal"),
    );
    let resolve: ResolveReport = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            Scheduler::new(
                Arc::new(graph),
                Arc::clone(&cache),
                journal,
                2,
                BuildId::parse("resolve").expect("id"),
                &cache_dir,
            )
            .resolve_dynamic()
            .await
            .expect("resolves")
        });
    let expanded_runs = expanded_runs.load(Ordering::SeqCst);
    assert!(resolve.is_success(), "the resolve pass succeeds");
    for (point, batch) in &resolve.expansions {
        println!(
            "  {point} -> [{}]",
            batch
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    assert_eq!(
        expanded_runs, 0,
        "the resolve pass collected the batch without running it"
    );

    let _ = std::fs::remove_dir_all(&cache_dir);
}
