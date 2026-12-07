//! HM-04 graph benchmarks (criterion, `sample_size(10)` per §10): the
//! deterministic plan dump and a scheduler run over a chain DAG.

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CasCache, ExecCtx,
    Scheduler, plan_dot, plan_json,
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
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("bench-toolchain")
        .sdk_fingerprint("bench-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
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
    group.bench_function("plan_dot_24_chain", |b| {
        b.iter(|| plan_dot(black_box(&graph)).expect("dot emits"));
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
                let provider = std::sync::Arc::new(CasCache::new(
                    std::sync::Arc::new(CasStore::open(&cache).expect("store opens")),
                    ActionCache::open(&cache).expect("action cache opens"),
                )) as std::sync::Arc<dyn CacheProvider>;
                let journal = std::sync::Arc::new(
                    Journal::open(&cache, &BuildId::parse("bench-build").expect("id"))
                        .expect("journal"),
                );
                let report = tokio::runtime::Runtime::new()
                    .expect("runtime")
                    .block_on(async {
                        Scheduler::new(
                            std::sync::Arc::new(chain()),
                            provider,
                            journal,
                            4,
                            BuildId::parse("bench-build").expect("id"),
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

/// A wide DAG of `count` independent no-op actions (HM-13 Performance:
/// "Scheduler overhead per no-op action").
fn wide(count: usize) -> ActionGraph {
    let mut graph = ActionGraph::new();
    for index in 0..count {
        let id = format!("noop-{index:05}");
        graph
            .add(std::sync::Arc::new(BenchAction::new(&id, &[])))
            .expect("added");
    }
    graph
}

fn bench_hm13(c: &mut Criterion) {
    // Scheduler overhead per no-op action: a 512-node independent DAG at
    // --jobs 4; the criterion iteration is the whole run, and the
    // per-action cost is the reported throughput.
    let mut group = c.benchmark_group("graph_schedule_hm13");
    group.sample_size(10);
    group.throughput(criterion::Throughput::Elements(512));
    group.bench_function("run_512_noop_jobs4", |b| {
        b.iter_batched(
            || scratch("noop"),
            |cache| {
                let provider = std::sync::Arc::new(CasCache::new(
                    std::sync::Arc::new(CasStore::open(&cache).expect("store opens")),
                    ActionCache::open(&cache).expect("action cache opens"),
                )) as std::sync::Arc<dyn CacheProvider>;
                let journal = std::sync::Arc::new(
                    Journal::open(&cache, &BuildId::parse("bench-build").expect("id"))
                        .expect("journal"),
                );
                let report = tokio::runtime::Runtime::new()
                    .expect("runtime")
                    .block_on(async {
                        Scheduler::new(
                            std::sync::Arc::new(wide(512)),
                            provider,
                            journal,
                            4,
                            BuildId::parse("bench-build").expect("id"),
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

    // The 100k-node dry schedule: the planning pass (ready-queue order
    // with critical-path priority) over a 100k-node chain, no execution.
    let dry_cache = scratch("dry");
    let scheduler = Scheduler::new(
        std::sync::Arc::new(wide(100_000)),
        std::sync::Arc::new(CasCache::new(
            std::sync::Arc::new(CasStore::open(&dry_cache).expect("store opens")),
            ActionCache::open(&dry_cache).expect("action cache opens"),
        )) as std::sync::Arc<dyn CacheProvider>,
        std::sync::Arc::new(
            Journal::open(&dry_cache, &BuildId::parse("bench-dry").expect("id")).expect("journal"),
        ),
        1,
        BuildId::parse("bench-dry").expect("id"),
        &dry_cache,
    );
    group.throughput(criterion::Throughput::Elements(100_000));
    group.bench_function("dry_schedule_100k", |b| {
        b.iter(|| {
            let order = scheduler.dry_schedule().expect("dags schedule");
            assert_eq!(black_box(order).len(), 100_000);
        });
    });
    group.finish();
}

criterion_group!(benches, bench_plan, bench_schedule, bench_hm13);
criterion_main!(benches);
