//! HM-14 demo: the two-level key lookup end to end on a fake workspace —
//! phase 1 (the declared-input pre-key) misses, the fake "compiler" writes
//! a depfile, the discovered inputs are recorded into the bounded LRU
//! manifest store under the pre-key, and the outputs land under the
//! concrete key; a header edit then invalidates exactly the TU that
//! discovered it while the unrelated TU stays cached (all fakes, no real
//! tools).
//!
//! Run with: `cargo run -p hbr-graph --example depfile_manifest`

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Journal};
use hbr_fs::{Digest, PathToken};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CasCache,
    DiscoveryConfig, ExecCtx, ManifestStore, RunReport, Scheduler,
};

/// A fake worktree: one shared header and two sources.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "hbr-graph-hm14-demo-{label}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        std::fs::create_dir_all(root.join("include")).expect("include dir");
        std::fs::write(root.join("include/shared.h"), b"shared v1").expect("shared.h");
        std::fs::write(root.join("src/left.c"), b"left v1").expect("left.c");
        std::fs::write(root.join("src/right.c"), b"right v1").expect("right.c");
        Workspace { root }
    }
}

/// A fake compile action: declared input is its `.c` file, the depfile it
/// writes names the header it actually included.
struct FakeCompile {
    id: ActionId,
    preimage: KeyPreimage,
    depfile: (PathToken, String),
    runs: Arc<AtomicUsize>,
}

impl FakeCompile {
    fn new(id: &str, ws: &Workspace, depfile: &str, runs: Arc<AtomicUsize>) -> Self {
        let source_digest =
            Digest::of_file(&ws.root.join("src").join(id)).expect("source readable");
        let preimage = KeyBuilder::new(Domain::Clang)
            .toolchain_fingerprint("example-toolchain")
            .sdk_fingerprint("example-sdk")
            .arg(ArgToken::lit("clang"))
            .arg(ArgToken::Path(
                PathToken::new(format!("src/{id}")).expect("token"),
            ))
            .input(
                PathToken::new(format!("src/{id}")).expect("token"),
                source_digest,
            )
            .build();
        FakeCompile {
            id: ActionId::new(id).expect("valid id"),
            preimage,
            depfile: (
                PathToken::new(format!("{id}.d")).expect("token"),
                depfile.replace('%', &ws.root.to_string_lossy()),
            ),
            runs,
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
        ActionKey::of(&self.preimage)
    }

    /// HM-14: the preimage behind `key()` opts the action into the
    /// two-level lookup.
    fn preimage(&self) -> Option<KeyPreimage> {
        Some(self.preimage.clone())
    }

    /// HM-14: the depfile this action writes into its scratch dir.
    fn depfile(&self) -> Option<PathToken> {
        Some(self.depfile.0.clone())
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        std::fs::write(
            ctx.scratch_dir.join(self.depfile.0.as_path()),
            &self.depfile.1,
        )
        .expect("depfile is writable");
        println!("  ran {}", self.id);
        Ok(ActionOutput {
            payload: format!("output of {}", self.id).into_bytes(),
        })
    }
}

/// The demo actions: `left.c` includes the shared header (its depfile
/// discovers it), `right.c` does not.
struct Demo {
    graph: Arc<ActionGraph>,
    left_runs: Arc<AtomicUsize>,
    right_runs: Arc<AtomicUsize>,
}

impl Demo {
    fn build(ws: &Workspace, left_dep: &str, right_dep: &str) -> Self {
        let left_runs = Arc::new(AtomicUsize::new(0));
        let right_runs = Arc::new(AtomicUsize::new(0));
        let mut graph = ActionGraph::new();
        graph
            .add(Arc::new(FakeCompile::new(
                "left.c",
                ws,
                left_dep,
                Arc::clone(&left_runs),
            )))
            .expect("added");
        graph
            .add(Arc::new(FakeCompile::new(
                "right.c",
                ws,
                right_dep,
                Arc::clone(&right_runs),
            )))
            .expect("added");
        Demo {
            graph: Arc::new(graph),
            left_runs,
            right_runs,
        }
    }

    fn print_runs(&self, label: &str) {
        println!(
            "  run() invocations: left={} right={} ({label})",
            self.left_runs.load(Ordering::SeqCst),
            self.right_runs.load(Ordering::SeqCst)
        );
    }
}

/// Runs one build over the demo graph and prints the report counts.
fn run_build(
    provider: &Arc<CasCache>,
    cache_dir: &std::path::Path,
    demo: &Demo,
    label: &str,
) -> RunReport {
    let build_id = BuildId::now();
    let journal = Arc::new(Journal::open(cache_dir, &build_id).expect("journal opens"));
    let report = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(
            Scheduler::new(
                Arc::clone(&demo.graph),
                Arc::clone(provider) as Arc<dyn CacheProvider>,
                journal,
                2,
                build_id,
                cache_dir,
            )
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
    report
}

fn main() {
    let ws = Workspace::new("demo");
    let cache_dir =
        std::env::temp_dir().join(format!("hbr-graph-hm14-demo-cache-{}", std::process::id()));
    std::fs::create_dir_all(&cache_dir).expect("cache dir is creatable");

    // The provider with discovery: the manifest store lives under
    // <cache>/manifests/v1, bounded per pre-key (LRU).
    let provider = Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(&cache_dir).expect("store opens")),
            ActionCache::open(&cache_dir).expect("action cache opens"),
        )
        .with_discovery(&cache_dir, DiscoveryConfig::new(&ws.root))
        .expect("manifest store opens"),
    );

    // Build 1: both TUs run, depfiles are parsed and recorded as manifests
    // under their pre-keys; outputs land under the concrete keys.
    let left_dep = "build/left.o: %/src/left.c %/include/shared.h\n";
    let right_dep = "build/right.o: %/src/right.c\n";
    println!("build 1 (cold):");
    run_build(
        &provider,
        &cache_dir,
        &Demo::build(&ws, left_dep, right_dep),
        "build 1",
    );

    // Build 2: no edits — both manifests verify and both TUs stay cached.
    println!("build 2 (no edits, both manifest-verified):");
    let demo = Demo::build(&ws, left_dep, right_dep);
    run_build(&provider, &cache_dir, &demo, "build 2");
    demo.print_runs("both cached");

    // Build 3: edit the shared header — only the TU whose depfile
    // discovered it re-runs; right's manifest still verifies.
    println!("build 3 (shared.h edited):");
    std::fs::write(ws.root.join("include/shared.h"), b"shared v2").expect("edit");
    let demo = Demo::build(&ws, left_dep, right_dep);
    run_build(&provider, &cache_dir, &demo, "build 3");
    demo.print_runs("left re-ran, right stayed cached");

    // The record side, visible: left's pre-key now carries two manifests
    // (the pre-edit and post-edit discovered-input lists), most recent
    // first, LRU-bounded.
    let prekey = {
        let source_digest = Digest::of_file(&ws.root.join("src/left.c")).expect("source readable");
        KeyBuilder::new(Domain::Clang)
            .toolchain_fingerprint("example-toolchain")
            .sdk_fingerprint("example-sdk")
            .arg(ArgToken::lit("clang"))
            .arg(ArgToken::Path(PathToken::new("src/left.c").expect("token")))
            .input(PathToken::new("src/left.c").expect("token"), source_digest)
            .build()
            .key()
    };
    let manifest_store = ManifestStore::open(&cache_dir).expect("manifest store opens");
    let manifests = manifest_store.get(&prekey);
    println!(
        "manifest store for left's pre-key: {} manifest(s); latest discovered inputs: {:?}",
        manifests.len(),
        manifests
            .first()
            .map(|manifest| manifest
                .inputs()
                .iter()
                .map(|input| input.token.to_string())
                .collect::<Vec<_>>())
            .unwrap_or_default()
    );

    let _ = std::fs::remove_dir_all(&cache_dir);
    let _ = std::fs::remove_dir_all(&ws.root);
}
