//! HM-13 demo: the ready-queue scheduler end to end on a fake diamond
//! graph — the dry schedule, the `--jobs`-bounded run, cache
//! short-circuit with output materialization, the GNU jobserver (fifo
//! style) and the cancellation token (all fakes, no real tools).
//!
//! Run with: `cargo run -p hbr-graph --example graph_run`

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CancelToken, CasCache,
    ExecCtx, Jobserver, Scheduler,
};

/// A fake action (§10 T1/T2): derives its payload from its id and tracks
/// the number of `run` invocations, so the second build proves A1 (a
/// cached action's `run` is never called).
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    cost_hint_ms: u64,
    runs: Arc<AtomicUsize>,
}

impl FakeAction {
    fn new(id: &str, deps: &[&str], cost_hint_ms: u64, runs: &Arc<AtomicUsize>) -> Self {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("example-toolchain")
            .sdk_fingerprint("example-sdk")
            .arg(ArgToken::lit("fake"))
            .arg(ArgToken::lit(format!("@repo/{id}")))
            .build();
        FakeAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::of(&preimage),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
            cost_hint_ms,
            runs: Arc::clone(runs),
        }
    }
}

impl Action for FakeAction {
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

    fn cost_hint(&self) -> u64 {
        self.cost_hint_ms
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        println!(
            "  ran {} (scratch {}, cancelled={})",
            self.id,
            ctx.scratch_dir.display(),
            ctx.cancel.is_cancelled()
        );
        std::thread::sleep(Duration::from_millis(5));
        Ok(ActionOutput {
            payload: format!("output of {}", self.id).into_bytes(),
        })
    }
}

/// The diamond: `root -> (heavy, light) -> sink`, the heavy branch named
/// `z` with a cost hint so the priority order is not the id order.
fn diamond() -> (ActionGraph, Vec<(&'static str, Arc<AtomicUsize>)>) {
    let per_action: Vec<(&'static str, Arc<AtomicUsize>)> = ["root", "z", "light", "sink"]
        .iter()
        .map(|id| (*id, Arc::new(AtomicUsize::new(0))))
        .collect();
    let counter = |name: &str| {
        Arc::clone(
            &per_action
                .iter()
                .find(|(id, _)| *id == name)
                .expect("known name")
                .1,
        )
    };
    let mut graph = ActionGraph::new();
    graph
        .add(Arc::new(FakeAction::new("root", &[], 0, &counter("root"))))
        .expect("added");
    graph
        .add(Arc::new(FakeAction::new("z", &["root"], 10, &counter("z"))))
        .expect("added");
    graph
        .add(Arc::new(FakeAction::new(
            "light",
            &["root"],
            0,
            &counter("light"),
        )))
        .expect("added");
    graph
        .add(Arc::new(FakeAction::new(
            "sink",
            &["z", "light"],
            0,
            &counter("sink"),
        )))
        .expect("added");
    (graph, per_action)
}

/// Builds the scheduler for one run over `cache`: `CacheProvider` seam,
/// fifo-style jobserver, shared cancellation token (HM-13 scope).
fn build_scheduler(
    graph: ActionGraph,
    cache: &Path,
    cache_provider: Arc<dyn CacheProvider>,
    journal: Arc<Journal>,
    build_id: &BuildId,
) -> (Scheduler, CancelToken) {
    let jobserver = Arc::new(Jobserver::serve(2, cache).expect("jobserver serves"));
    println!("jobserver auth: {}", jobserver.auth_flag());
    let cancel = CancelToken::new();
    let scheduler = Scheduler::new(
        Arc::new(graph),
        cache_provider,
        journal,
        2,
        build_id.clone(),
        cache,
    )
    .with_jobserver(jobserver)
    .with_cancel(cancel.clone());
    (scheduler, cancel)
}

fn main() {
    let cache = std::env::temp_dir().join(format!("hbr-graph-run-{}", std::process::id()));
    std::fs::create_dir_all(&cache).expect("cache dir is creatable");
    let build_id = BuildId::now();

    let cas = Arc::new(CasStore::open(&cache).expect("store opens"));
    let cache_provider = Arc::new(CasCache::new(
        Arc::clone(&cas),
        ActionCache::open(&cache).expect("action cache opens"),
    )) as Arc<dyn CacheProvider>;
    let journal = Arc::new(Journal::open(&cache, &build_id).expect("journal opens"));

    let (graph, _runs_meta) = diamond();

    // The dry schedule (HM-13 Performance pass): deterministic ready-queue
    // order, critical-path priority, nothing executed.
    let scheduler = Scheduler::new(
        Arc::new(graph),
        Arc::clone(&cache_provider),
        Arc::clone(&journal),
        2,
        build_id.clone(),
        &cache,
    );
    let order: Vec<String> = scheduler
        .dry_schedule()
        .expect("the diamond is a DAG")
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    println!("dry schedule: {order:?} (never the alphabetical order)");
    drop(scheduler);

    // Run 1: cache misses, bounded by --jobs 2, jobserver-bracketed.
    let (graph, _runs1) = diamond();
    let (scheduler, _cancel) = build_scheduler(
        graph,
        &cache,
        Arc::clone(&cache_provider),
        Arc::clone(&journal),
        &build_id,
    );
    let report = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(scheduler.run())
        .expect("the diamond is a DAG");
    println!(
        "run 1: ran={} cached={} skipped={} failed={} cancelled={}",
        report.ran, report.cached, report.skipped, report.failed, report.cancelled
    );
    println!("run 1 outcome success: {}", report.is_success());

    // Run 2: every action hits the cache (A1: run() is never called) and
    // the cached outputs materialize into the per-build scratch.
    let (graph, runs2) = diamond();
    let (scheduler, cancel) = build_scheduler(
        graph,
        &cache,
        Arc::clone(&cache_provider),
        journal,
        &build_id,
    );
    let report = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(scheduler.run())
        .expect("the diamond is a DAG");
    println!(
        "run 2: ran={} cached={} failed={} (cancel usable after: {})",
        report.ran,
        report.cached,
        report.failed,
        cancel.is_cancelled()
    );
    let total_runs: usize = runs2
        .iter()
        .map(|(_, counter)| counter.load(Ordering::SeqCst))
        .sum();
    println!("run 2 total run() invocations: {total_runs} (A1: 0)");

    let _ = PathBuf::from(&cache);
    let _ = std::fs::remove_dir_all(&cache);
}
