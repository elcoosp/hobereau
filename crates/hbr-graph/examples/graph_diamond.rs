//! HM-04 demo (docs/ARCHITECTURE.md §12): the `Action` trait, the DAG
//! scheduler with cache short-circuit and cancellation, the NDJSON journal
//! and the deterministic plan dump — exercised on a diamond graph.
//!
//! Run with: `cargo run -p hbr-graph --example graph_diamond`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CasCache, ExecCtx, RunReport,
    Scheduler, plan_dot, plan_json,
};

/// A pure fake action (no real tools, §10 T1/T2): the output payload is
/// derived from its id, so the second run short-circuits on the CAS.
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
}

impl FakeAction {
    fn new(id: &str, deps: &[&str]) -> Self {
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

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        println!("  ran {}", self.id);
        Ok(ActionOutput {
            payload: format!("output of {}", self.id).into_bytes(),
        })
    }
}

fn diamond() -> ActionGraph {
    let mut graph = ActionGraph::new();
    for action in [
        FakeAction::new("root", &[]),
        FakeAction::new("left", &["root"]),
        FakeAction::new("right", &["root"]),
        FakeAction::new("sink", &["left", "right"]),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }
    graph
}

/// Runs one build on a current-thread runtime (enough for a 4-node diamond).
fn run_once(
    graph: ActionGraph,
    cache_provider: Arc<CasCache>,
    journal: Arc<Journal>,
    build_id: BuildId,
    cache: &Path,
) -> RunReport {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(async {
            Scheduler::new(Arc::new(graph), cache_provider, journal, 2, build_id, cache)
                .run()
                .await
                .expect("the scheduler runs")
        })
}

fn main() {
    let cache = std::env::temp_dir().join(format!("hbr-graph-example-{}", std::process::id()));
    let build_id = BuildId::now();

    // `plan --dry-run` wire formats: deterministic sorted JSON (HM-12 A4)
    // plus the DOT rendering.
    println!("plan:\n{}\n", plan_json(&diamond()).expect("plan emits"));
    println!("dot:\n{}\n", plan_dot(&diamond()).expect("dot emits"));

    let cas = Arc::new(CasStore::open(&cache).expect("store opens"));
    let cache_provider = Arc::new(CasCache::new(
        Arc::clone(&cas),
        ActionCache::open(&cache).expect("action cache opens"),
    ));
    let journal = Arc::new(Journal::open(&cache, &build_id).expect("journal opens"));
    println!("journal: {}", journal.path().display());

    println!("run 1 (cache misses):");
    let report = run_once(
        diamond(),
        Arc::clone(&cache_provider),
        Arc::clone(&journal),
        build_id.clone(),
        &cache,
    );
    println!(
        "  report: ran={} cached={} skipped={} failed={}",
        report.ran, report.cached, report.skipped, report.failed
    );

    // Second run over the same cache: every action short-circuits (A1) and
    // no run() body executes; the cached outputs materialize into the
    // per-build scratch (HM-13).
    println!("run 2 (cache hits, run() never called):");
    let report = run_once(diamond(), cache_provider, journal, build_id, &cache);
    println!(
        "  report: ran={} cached={} skipped={} failed={}",
        report.ran, report.cached, report.skipped, report.failed
    );

    let _ = PathBuf::from(&cache);
    let _ = std::fs::remove_dir_all(&cache);
}
