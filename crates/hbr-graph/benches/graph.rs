//! HM-04 graph benchmarks (criterion, `sample_size(10)` per §10): the
//! deterministic plan dump and a scheduler run over a chain DAG.

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::{ActionKey, CasStore, Domain, KeyInput};
use hbr_diag::Diagnostic;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionOutput, ExecCtx, Journal, Scheduler, plan_json,
};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-graph-bench-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn key_for(id: &str) -> ActionKey {
    let input = KeyInput {
        domain: Domain::Module,
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: "bench-sdk".to_owned(),
        argv: vec!["fake".to_owned(), format!("@repo/{id}")],
        inputs: BTreeMap::new(),
        settings: BTreeMap::new(),
    };
    ActionKey::build(&input, Path::new("/")).expect("key builds")
}

/// A no-op action whose output is its own id (cheap, deterministic).
struct BenchAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
}

impl BenchAction {
    fn new(id: &str, deps: &[&str]) -> Self {
        BenchAction {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
        }
    }
}

impl Action for BenchAction {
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
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

/// A 24-node chain: every action depends on the previous one, so the
/// scheduler exercises 24 sequential waves.
fn chain() -> ActionGraph {
    let mut graph = ActionGraph::new();
    let mut previous: Option<String> = None;
    for index in 0..24 {
        let id = format!("chain-{index:02}");
        let deps: Vec<String> = previous.take().into_iter().collect();
        let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
        graph
            .add(std::sync::Arc::new(BenchAction::new(&id, &deps)))
            .expect("added");
        previous = Some(id);
    }
    graph
}

fn bench_plan(c: &mut Criterion) {
    let graph = chain();
    let mut group = c.benchmark_group("graph_plan");
    group.sample_size(10);
    group.bench_function("plan_json_24_chain", |b| {
        b.iter(|| plan_json(black_box(&graph)).expect("plan emits"));
    });
    group.finish();
}

fn bench_schedule(c: &mut Criterion) {
    let mut group = c.benchmark_group("graph_schedule");
    group.sample_size(10);
    group.bench_function("run_24_chain", |b| {
        b.iter_batched(
            || scratch("run"),
            |cache| {
                let cas = std::sync::Arc::new(CasStore::open(&cache).expect("store opens"));
                let journal =
                    std::sync::Arc::new(Journal::open(&cache, "bench-build").expect("journal"));
                let report = tokio::runtime::Runtime::new()
                    .expect("runtime")
                    .block_on(async {
                        Scheduler::new(
                            std::sync::Arc::new(chain()),
                            cas,
                            journal,
                            4,
                            "bench-build",
                            &cache,
                        )
                        .run()
                        .await
                        .expect("runs")
                    });
                assert!(report.is_success(), "bench run succeeds");
            },
            criterion::BatchSize::LargeInput,
        );
    });
    group.finish();
}

criterion_group!(benches, bench_plan, bench_schedule);
criterion_main!(benches);
