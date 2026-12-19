//! HM-04 graph benchmarks (criterion, `sample_size(10)` per §10): the
//! deterministic plan dump and a scheduler run over a chain DAG.

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CasCache,
    DepfileParser, DiscoveryConfig, ExecCtx, ResolvedKey, Scheduler, plan_dot, plan_json,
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

criterion_group!(
    benches,
    bench_plan,
    bench_schedule,
    bench_hm13,
    bench_hm14,
    bench_hm15,
    bench_hm41
);
criterion_main!(benches);

/// A bench expansion point (HM-41): settles once, then expands into
/// `count` chained compile actions (each depending on the scan and the
/// previous expanded action, so the dynamic batch exercises the
/// incremental planning pass).
struct BenchScan {
    id: ActionId,
    key: ActionKey,
    count: usize,
}

impl BenchScan {
    fn new(id: &str, count: usize) -> Self {
        BenchScan {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            count,
        }
    }

    fn expanded(&self, index: usize) -> std::sync::Arc<dyn Action> {
        let id = format!("dyn-{index:02}");
        let mut deps = vec![self.id.as_str().to_owned()];
        if index > 0 {
            deps.push(format!("dyn-{:02}", index - 1));
        }
        let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
        std::sync::Arc::new(BenchAction::new(&id, &deps))
    }
}

impl Action for BenchScan {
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

    fn expand(&self, _ctx: &ExecCtx) -> Vec<std::sync::Arc<dyn Action>> {
        (0..self.count).map(|index| self.expanded(index)).collect()
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

fn bench_hm41(c: &mut Criterion) {
    // The dynamic run (HM-41 A1): the scan settles, its batch of 64
    // chained compiles validates over the union graph, joins the live
    // planning data and executes — the iteration is the whole
    // scan + expand + run pipeline under a resource pool, the throughput
    // counts the 65 settled actions.
    let mut group = c.benchmark_group("graph_dynamic_hm41");
    group.sample_size(10);
    group.throughput(criterion::Throughput::Elements(65));
    group.bench_function("run_scan_expand_64_pool", |b| {
        b.iter_batched(
            || scratch("dynamic"),
            |cache| {
                let provider = std::sync::Arc::new(CasCache::new(
                    std::sync::Arc::new(CasStore::open(&cache).expect("store opens")),
                    ActionCache::open(&cache).expect("action cache opens"),
                )) as std::sync::Arc<dyn CacheProvider>;
                let journal = std::sync::Arc::new(
                    Journal::open(&cache, &BuildId::parse("bench-dynamic").expect("id"))
                        .expect("journal"),
                );
                let mut graph = ActionGraph::new();
                graph
                    .add(std::sync::Arc::new(BenchScan::new("scan", 64)))
                    .expect("added");
                let report = tokio::runtime::Runtime::new()
                    .expect("runtime")
                    .block_on(async {
                        Scheduler::new(
                            std::sync::Arc::new(graph),
                            provider,
                            journal,
                            4,
                            BuildId::parse("bench-dynamic").expect("id"),
                            &cache,
                        )
                        .with_pool(hbr_graph::ResourcePool::new(4, 8_000))
                        .run()
                        .await
                        .expect("runs")
                    });
                assert!(report.is_success(), "bench run succeeds");
                assert_eq!(report.expanded, 64, "the batch landed");
            },
            criterion::BatchSize::LargeInput,
        );
    });
    group.finish();
}

/// A bench producer: a preimage over one fake input, payload = its id.
struct BenchProducer {
    id: ActionId,
    preimage: KeyPreimage,
}

impl Action for BenchProducer {
    fn id(&self) -> ActionId {
        self.id.clone()
    }
    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }
    fn key(&self) -> ActionKey {
        ActionKey::of(&self.preimage)
    }
    fn preimage(&self) -> Option<KeyPreimage> {
        Some(self.preimage.clone())
    }
    fn deps(&self) -> &[ActionId] {
        &[]
    }
    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: format!("{} output", self.id).into_bytes(),
        })
    }
}

/// A bench dependent declaring every producer's slot 0 as an
/// [`hbr_graph::ActionInput::Output`] input, so its key is re-keyed from
/// all 512 producer output digests (HM-15 constructive traces).
struct BenchDependent {
    id: ActionId,
    preimage: KeyPreimage,
    producers: Vec<ActionId>,
}

impl Action for BenchDependent {
    fn id(&self) -> ActionId {
        self.id.clone()
    }
    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }
    fn key(&self) -> ActionKey {
        ActionKey::of(&self.preimage)
    }
    fn preimage(&self) -> Option<KeyPreimage> {
        Some(self.preimage.clone())
    }
    fn deps(&self) -> &[ActionId] {
        &self.producers
    }
    fn inputs(&self) -> Vec<hbr_graph::ActionInput> {
        self.producers
            .iter()
            .map(|producer| hbr_graph::ActionInput::Output {
                action: producer.clone(),
                slot: 0,
            })
            .collect()
    }
    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: format!("{} output", self.id).into_bytes(),
        })
    }
}

/// HM-15 benchmarks (the no-op rebuild path: the plan's A.8 strategy is
/// "do not do the work" — cutoff, stat pass, records): a 512-producer
/// graph plus one dependent re-keyed from all 512 output digests. The
/// measured iteration is the second build with the state store attached:
/// state load, constructive-trace re-key, two-level resolve (every action
/// cutoffs to a cache hit), record rewrite and stat-cache persist.
const PRODUCERS: usize = 512;

/// The HM-15 cutoff graph: `PRODUCERS` independent producers plus one
/// dependent re-keyed from every producer's slot 0 output digest.
fn cutoff_graph() -> std::sync::Arc<ActionGraph> {
    std::sync::Arc::new({
        let mut graph = ActionGraph::new();
        let mut producer_ids = Vec::with_capacity(PRODUCERS);
        for index in 0..PRODUCERS {
            let id = format!("prod-{index:04}");
            let preimage = KeyBuilder::new(Domain::Clang)
                .toolchain_fingerprint("bench-toolchain")
                .sdk_fingerprint("bench-sdk")
                .arg(ArgToken::lit(format!("clang {id}")))
                .input(
                    hbr_fs::PathToken::new(format!("src/file_{index:04}.c")).expect("token"),
                    hbr_fs::Digest::of_bytes(format!("content {index}").as_bytes()),
                )
                .build();
            producer_ids.push(ActionId::new(&id).expect("id"));
            graph
                .add(std::sync::Arc::new(BenchProducer {
                    id: ActionId::new(&id).expect("id"),
                    preimage,
                }))
                .expect("added");
        }
        let dependent = KeyBuilder::new(Domain::Clang)
            .toolchain_fingerprint("bench-toolchain")
            .sdk_fingerprint("bench-sdk")
            .arg(ArgToken::lit("link"))
            .input(
                hbr_fs::PathToken::new("build/app").expect("token"),
                hbr_fs::Digest::of_bytes(b"app"),
            )
            .build();
        graph
            .add(std::sync::Arc::new(BenchDependent {
                id: ActionId::new("app").expect("id"),
                preimage: dependent,
                producers: producer_ids,
            }))
            .expect("added");
        graph
    })
}

fn bench_hm15(c: &mut Criterion) {
    let mut group = c.benchmark_group("graph_cutoff_hm15");
    group.sample_size(10);

    let cache_dir = scratch("hm15-cutoff");

    let graph = cutoff_graph();
    // Seed: build 1 runs everything and stores under the (re-keyed) keys.
    let provider = std::sync::Arc::new(
        CasCache::new(
            std::sync::Arc::new(CasStore::open(&cache_dir).expect("store opens")),
            ActionCache::open(&cache_dir).expect("action cache opens"),
        )
        .with_discovery(&cache_dir, DiscoveryConfig::new(&cache_dir))
        .expect("discovery opens"),
    ) as std::sync::Arc<dyn CacheProvider>;
    let state = hbr_graph::StateStore::open(&cache_dir.join("state")).expect("state opens");
    let seed_journal = std::sync::Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("bench-hm15-seed").expect("id"))
            .expect("journal"),
    );
    let seed_report = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            Scheduler::new(
                std::sync::Arc::clone(&graph),
                std::sync::Arc::clone(&provider),
                seed_journal,
                4,
                BuildId::parse("bench-hm15-seed").expect("id"),
                &cache_dir,
            )
            .with_state(state)
            .run()
            .await
            .expect("runs")
        });
    assert_eq!(
        seed_report.ran,
        PRODUCERS + 1,
        "the seed build runs every action"
    );

    // The measured no-op rebuild: cutoffs everywhere, zero executions.
    group.throughput(criterion::Throughput::Elements(PRODUCERS as u64 + 1));
    group.bench_function("no_op_rebuild_513_cutoff", |b| {
        b.iter(|| {
            let journal = std::sync::Arc::new(
                Journal::open(&cache_dir, &BuildId::parse("bench-hm15-noop").expect("id"))
                    .expect("journal"),
            );
            let state = hbr_graph::StateStore::open(&cache_dir.join("state")).expect("state opens");
            let report = tokio::runtime::Runtime::new()
                .expect("runtime")
                .block_on(async {
                    Scheduler::new(
                        std::sync::Arc::clone(&graph),
                        std::sync::Arc::clone(&provider),
                        journal,
                        4,
                        BuildId::parse("bench-hm15-noop").expect("id"),
                        &cache_dir,
                    )
                    .with_state(state)
                    .run()
                    .await
                    .expect("runs")
                });
            assert_eq!(
                black_box(report).cached,
                PRODUCERS + 1,
                "every action cutoffs to a cache hit"
            );
        });
    });
    group.finish();
}

/// HM-14 benchmarks (HM-14 Performance: the two-level lookup is on the
/// no-op rebuild path, so both the depfile parse and the manifest verify
/// must stay cheap): a 1000-prerequisite depfile parse and a 512-input
/// manifest verify that ends in a concrete-key hit over a warm stat cache.
fn bench_hm14(c: &mut Criterion) {
    let mut group = c.benchmark_group("graph_manifest_hm14");
    group.sample_size(10);

    // The T1 side: make-syntax parsing plus token rewriting of a
    // 1000-prerequisite rule (reverse-sorted so the sorted inserts do real
    // work).
    let parse_root = scratch("hm14-parse");
    let parser = DepfileParser::new(DiscoveryConfig::new(&parse_root));
    let mut text = String::from("build/out.o: \\\n");
    for index in (0..1000).rev() {
        let line = format!("  src/file_{index:04}.c \\\n");
        text.push_str(&line);
    }
    group.throughput(criterion::Throughput::Elements(1000));
    group.bench_function("depfile_parse_1k_inputs", |b| {
        b.iter(|| {
            let parsed = parser.parse(black_box(&text)).expect("parses");
            assert_eq!(black_box(parsed).inputs().len(), 1000);
        });
    });

    // The phase-2 side: record a 512-repo-input manifest once, seed the
    // CAS under the concrete key, then measure the warm verify (stat-cache
    // re-hash of every input against the recorded digests) that ends in a
    // hit - the steady-state incremental cost of the two-level lookup.
    let verify_root = scratch("hm14-verify");
    std::fs::create_dir_all(verify_root.join("src")).expect("src dir");
    let mut depfile = String::from("build/out.o: \\\n");
    for index in 0..512 {
        std::fs::write(
            verify_root.join(format!("src/file_{index:04}.c")),
            format!("content {index}"),
        )
        .expect("fixture file");
        let line = format!("  src/file_{index:04}.c \\\n");
        depfile.push_str(&line);
    }
    let cache_dir = scratch("hm14-verify-cache");
    let cache = CasCache::new(
        std::sync::Arc::new(CasStore::open(&cache_dir).expect("store opens")),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    )
    .with_discovery(&cache_dir, DiscoveryConfig::new(&verify_root))
    .expect("manifest store opens");
    let preimage = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("bench-toolchain")
        .sdk_fingerprint("bench-sdk")
        .arg(ArgToken::lit("clang"))
        .input(
            hbr_fs::PathToken::new("src/file_0000.c").expect("token"),
            hbr_fs::Digest::of_file(&verify_root.join("src/file_0000.c")).expect("readable"),
        )
        .build();
    let prekey = preimage.key();
    let concrete = CacheProvider::record(&cache, &prekey, &preimage, Some(depfile.as_str()))
        .expect("the manifest records");
    CacheProvider::store(
        &cache,
        &concrete,
        &ActionOutput {
            payload: b"bench output".to_vec(),
        },
        1,
    )
    .expect("seeds the CAS");
    group.throughput(criterion::Throughput::Elements(512));
    group.bench_function("manifest_verify_512_hit", |b| {
        b.iter(|| {
            let resolved = CacheProvider::resolve(&cache, black_box(&prekey), &preimage);
            assert!(
                matches!(resolved, ResolvedKey::Hit(ref key) if key == &concrete),
                "the verify resolves to the concrete key"
            );
        });
    });
    group.finish();
}
