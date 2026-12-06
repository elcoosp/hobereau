//! HM-04 demo (docs/ARCHITECTURE.md §12): the `Action` trait, the DAG
//! scheduler with cache short-circuit and cancellation, the NDJSON journal
//! and the deterministic plan dump — exercised on a diamond graph.
//!
//! Run with: `cargo run -p hbr-graph --example graph_diamond`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionKey, CasStore, Domain, KeyInput};
use hbr_diag::Diagnostic;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionOutput, ExecCtx, Journal, RunReport, Scheduler, plan_json,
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
        let input = KeyInput {
            domain: Domain::Module,
            toolchain_fingerprint: "example-toolchain".to_owned(),
            sdk_fingerprint: "example-sdk".to_owned(),
            argv: vec!["fake".to_owned(), format!("@repo/{id}")],
            inputs: BTreeMap::new(),
            settings: BTreeMap::new(),
        };
        FakeAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::build(&input, Path::new("/")).expect("key builds"),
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
    cas: Arc<CasStore>,
    journal: Arc<Journal>,
    cache: &Path,
) -> RunReport {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(async {
            Scheduler::new(Arc::new(graph), cas, journal, 2, "diamond-build", cache)
                .run()
                .await
                .expect("the scheduler runs")
        })
}

fn main() {
    let cache = std::env::temp_dir().join(format!("hbr-graph-example-{}", std::process::id()));

    // `plan --dry-run` wire format: deterministic sorted JSON (A3).
    println!("plan:\n{}\n", plan_json(&diamond()).expect("plan emits"));

    let cas = Arc::new(CasStore::open(&cache).expect("store opens"));
    let journal = Arc::new(Journal::open(&cache, "diamond-build").expect("journal opens"));
    println!("journal: {}", journal.path().display());

    println!("run 1 (cache misses):");
    let report = run_once(diamond(), Arc::clone(&cas), Arc::clone(&journal), &cache);
    println!(
        "  report: ran={} cached={} skipped={} failed={}",
        report.ran, report.cached, report.skipped, report.failed
    );

    // Second run over the same CAS: every action short-circuits (A1) and no
    // run() body executes.
    println!("run 2 (cache hits, run() never called):");
    let report = run_once(diamond(), cas, journal, &cache);
    println!(
        "  report: ran={} cached={} skipped={} failed={}",
        report.ran, report.cached, report.skipped, report.failed
    );

    let _ = PathBuf::from(&cache);
    let _ = std::fs::remove_dir_all(&cache);
}
