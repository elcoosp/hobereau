//! HM-15 demo: early cutoff, rebuild reasons and the per-repo record state
//! end to end on a fake workspace — build 1 runs a producer and its
//! dependent (both journal `first_build` into the record state); build 2
//! re-runs the producer with a byte-identical output, so the dependent's
//! constructive-trace key is unchanged and it cuts off (A1); build 3
//! changes the producer's output, the dependent re-keys and runs with the
//! `dep_output_changed` reason naming the producer; the state store at
//! `<state>/graph.v1` carries every record between builds (all fakes, no
//! real tools).
//!
//! Run with: `cargo run -p hbr-graph --example cutoff_demo`

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Event, Journal, JournalReader};
use hbr_fs::{Digest, PathToken};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, CacheProvider, CasCache,
    DiscoveryConfig, ExecCtx, RunReport, Scheduler, StateStore,
};

/// A fake worktree: the producer's input, the dependent's own input and a
/// state directory under it (the A.11 `.hobereau/state` shape).
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("hbr-graph-hm15-demo-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        std::fs::write(root.join("src/lib.c"), b"lib v1").expect("lib.c");
        std::fs::write(root.join("src/main.c"), b"main v1").expect("main.c");
        Workspace { root }
    }
}

/// The producer: its key tracks the input digest it was built with, and
/// its payload is chosen per build — edit both between builds to make it
/// re-run with a byte-identical or a changed output.
struct Producer {
    id: ActionId,
    preimage: KeyPreimage,
    payload: &'static str,
    runs: Arc<AtomicUsize>,
}

impl Producer {
    fn new(_ws: &Workspace, lib_digest: Digest, payload: &'static str) -> Self {
        Producer {
            id: ActionId::new("lib").expect("valid id"),
            preimage: KeyBuilder::new(Domain::Clang)
                .toolchain_fingerprint("example-toolchain")
                .sdk_fingerprint("example-sdk")
                .arg(ArgToken::lit("clang"))
                .arg(ArgToken::Path(PathToken::new("src/lib.c").expect("token")))
                .input(PathToken::new("src/lib.c").expect("token"), lib_digest)
                .build(),
            payload,
            runs: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl Action for Producer {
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

    fn outputs(&self) -> Vec<hbr_graph::OutputSlot> {
        vec![hbr_graph::OutputSlot::new(0, "build/lib.o").expect("slot")]
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        println!("  ran {} (payload {:?})", self.id, self.payload);
        Ok(ActionOutput {
            payload: self.payload.as_bytes().to_vec(),
        })
    }
}

/// The dependent: declares the producer's slot 0 as an input, so the
/// scheduler re-keys it from the producer's output digest (HM-15
/// constructive traces).
struct Dependent {
    id: ActionId,
    preimage: KeyPreimage,
    producer: ActionId,
    runs: Arc<AtomicUsize>,
}

impl Dependent {
    fn new(ws: &Workspace, producer: ActionId) -> Self {
        Dependent {
            id: ActionId::new("main").expect("valid id"),
            preimage: KeyBuilder::new(Domain::Clang)
                .toolchain_fingerprint("example-toolchain")
                .sdk_fingerprint("example-sdk")
                .arg(ArgToken::lit("clang"))
                .arg(ArgToken::Path(PathToken::new("src/main.c").expect("token")))
                .input(
                    PathToken::new("src/main.c").expect("token"),
                    Digest::of_file(&ws.root.join("src/main.c")).expect("main.c readable"),
                )
                .build(),
            producer,
            runs: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl Action for Dependent {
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
        std::slice::from_ref(&self.producer)
    }

    fn inputs(&self) -> Vec<ActionInput> {
        vec![ActionInput::Output {
            action: self.producer.clone(),
            slot: 0,
        }]
    }

    fn outputs(&self) -> Vec<hbr_graph::OutputSlot> {
        vec![hbr_graph::OutputSlot::new(0, "build/main.o").expect("slot")]
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        println!("  ran {}", self.id);
        Ok(ActionOutput {
            payload: format!("{} output", self.id).into_bytes(),
        })
    }
}

/// Runs one build over the demo graph with the record state attached and
/// prints the report counts plus the rebuild reasons the journal carries.
fn run_build(
    cache: &Arc<CasCache>,
    cache_dir: &std::path::Path,
    state_dir: &std::path::Path,
    graph: Arc<ActionGraph>,
    label: &str,
) -> (RunReport, BuildId) {
    let build_id = BuildId::now();
    let journal = Arc::new(Journal::open(cache_dir, &build_id).expect("journal opens"));
    let state = StateStore::open(state_dir).expect("state opens");
    let report = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(
            Scheduler::new(
                graph,
                Arc::clone(cache) as Arc<dyn CacheProvider>,
                journal,
                2,
                build_id.clone(),
                cache_dir,
            )
            .with_state(state)
            .run(),
        )
        .expect("runs");
    println!(
        "{label}: ran={} cached={} failed={} notes={}",
        report.ran,
        report.cached,
        report.failed,
        report.diagnostics.len()
    );
    (report, build_id)
}

/// Prints the rebuild reasons one build's journal recorded.
fn print_reasons(cache_dir: &std::path::Path, build_id: &BuildId, label: &str) {
    let path = cache_dir
        .join("journals")
        .join(format!("{}.ndjson", build_id.as_str()));
    let reasons: Vec<String> = JournalReader::read_all(&path)
        .expect("journal readable")
        .into_iter()
        .filter_map(|entry| match entry.event {
            Event::ActionReason {
                action_id, detail, ..
            } => Some(format!("{action_id}: {detail}")),
            _ => None,
        })
        .collect();
    println!("  reasons ({label}): {reasons:?}");
}

fn main() {
    let ws = Workspace::new();
    let cache_dir =
        std::env::temp_dir().join(format!("hbr-graph-hm15-demo-cache-{}", std::process::id()));
    std::fs::create_dir_all(&cache_dir).expect("cache dir is creatable");
    let state_dir = cache_dir.join("state");

    let cache = Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(&cache_dir).expect("store opens")),
            hbr_cas::ActionCache::open(&cache_dir).expect("action cache opens"),
        )
        .with_discovery(&cache_dir, DiscoveryConfig::new(&ws.root))
        .expect("manifest store opens"),
    );

    let graph = |producer_digest: Digest, payload: &'static str| {
        let mut graph = ActionGraph::new();
        let producer = Producer::new(&ws, producer_digest, payload);
        let dependent = Dependent::new(&ws, ActionId::new("lib").expect("id"));
        graph.add(Arc::new(producer)).expect("added");
        graph.add(Arc::new(dependent)).expect("added");
        Arc::new(graph)
    };

    // Build 1: cold — both actions run and journal first_build; the
    // records land in <state>/graph.v1.
    println!("build 1 (cold):");
    let (report, build_id) = run_build(
        &cache,
        &cache_dir,
        &state_dir,
        graph(
            Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable"),
            "lib object v1",
        ),
        "build 1",
    );
    print_reasons(&cache_dir, &build_id, "build 1");
    let _ = report.ran;

    // Build 2: the producer's input changes (it re-runs) but its output is
    // byte-identical — the dependent's constructive-trace key is unchanged
    // and it never executes (A1).
    println!("build 2 (producer re-runs, byte-identical output):");
    let (_report, build_id) = run_build(
        &cache,
        &cache_dir,
        &state_dir,
        graph(Digest::of_bytes(b"lib v2"), "lib object v1"),
        "build 2",
    );
    print_reasons(&cache_dir, &build_id, "build 2");

    // Build 3: the producer's input changes again and its output changes
    // with it — the dependent re-keys and re-runs, journaling
    // dep_output_changed.
    println!("build 3 (producer output changes):");
    let (_report, build_id) = run_build(
        &cache,
        &cache_dir,
        &state_dir,
        graph(Digest::of_bytes(b"lib v3"), "lib object v2"),
        "build 3",
    );
    print_reasons(&cache_dir, &build_id, "build 3");

    // The record state, visible: one record per action, with the output
    // digest and the declared input digests the next build's reasons
    // derive from.
    let state = StateStore::open(&state_dir).expect("state opens");
    for (id, record) in state.load().records {
        println!(
            "  record {id}: output={} inputs={}",
            &record.output_digest[..12.min(record.output_digest.len())],
            record.inputs.len()
        );
    }

    let _ = std::fs::remove_dir_all(&cache_dir);
    let _ = std::fs::remove_dir_all(&ws.root);
}
