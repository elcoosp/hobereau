// HM-15 acceptance pins (milestones/HM-15.md), each quoted verbatim in a
// comment above the test that encodes it (ARCHITECTURE testing-tiers
// convention), plus one test per HM-15 scope bullet that has no pin: the
// constructive-trace key derivation itself and the single-level fallback
// for dependents without a preimage.
//
// Slices (milestones/HM-15.md, size M, sliced a/b/c per ROADMAP C.4):
// - slice a: constructive-trace keys (early cutoff) — A1.
// - slice b: ActionRecord store + Reason enum + events — A2, A3.
// - slice c: state GC + corruption handling — A4.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Event, Journal};
use hbr_fs::{Digest, PathToken};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, CasCache,
    DiscoveryConfig, ExecCtx, OutputSlot, RunReport, Scheduler, StateStore,
};

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-hm15-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A fake worktree: one producer input and one dependent-owned input.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new(label: &str) -> Self {
        let root = scratch(label);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        std::fs::create_dir_all(root.join("include")).expect("include dir");
        std::fs::write(root.join("src/lib.c"), b"lib v1").expect("lib.c");
        std::fs::write(root.join("src/main.c"), b"main v1").expect("main.c");
        std::fs::write(root.join("include/common.h"), b"header v1").expect("common.h");
        Workspace { root }
    }
}

/// The declared-input preimage of the producer (keys on `src/lib.c`, with
/// the action id in the argv so two producers never share a CAS key).
fn producer_preimage(id: &str, lib_digest: Digest) -> KeyPreimage {
    KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("hm15-test-toolchain")
        .sdk_fingerprint("hm15-test-sdk")
        .arg(ArgToken::lit(id))
        .arg(ArgToken::Path(PathToken::new("src/lib.c").expect("token")))
        .input(PathToken::new("src/lib.c").expect("token"), lib_digest)
        .build()
}

/// The declared-input preimage of the dependent (keys on `src/main.c`; the
/// producer's output slot is a declared [`ActionInput::Output`], not a
/// preimage input — the constructive-trace layer folds its digest in).
fn dependent_preimage(ws: &Workspace) -> KeyPreimage {
    KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("hm15-test-toolchain")
        .sdk_fingerprint("hm15-test-sdk")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::Path(PathToken::new("src/main.c").expect("token")))
        .input(
            PathToken::new("src/main.c").expect("token"),
            Digest::of_file(&ws.root.join("src/main.c")).expect("main.c readable"),
        )
        .build()
}

/// The producer: its input digest keys the declared preimage; its payload
/// is chosen per build, so it can re-run byte-identical or changed output.
/// An optional depfile makes it participate in the HM-14 manifest level
/// (used by the A2 stat-pass pin).
struct Producer {
    id: ActionId,
    preimage: KeyPreimage,
    payload: &'static str,
    depfile: Option<(PathToken, String)>,
    runs: Arc<AtomicUsize>,
}

impl Producer {
    fn new(id: &str, lib_digest: Digest, payload: &'static str) -> Self {
        Producer {
            id: ActionId::new(id).expect("valid id"),
            preimage: producer_preimage(id, lib_digest),
            payload,
            depfile: None,
            runs: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Gives the producer a depfile that discovers one absolute include
    /// path (the `%` placeholder becomes the workspace root).
    fn with_depfile(mut self, text: &str, ws: &Workspace) -> Self {
        self.depfile = Some((
            PathToken::new(format!("{}.d", self.id)).expect("token"),
            text.replace('%', &ws.root.to_string_lossy()),
        ));
        self
    }
}

impl Action for Producer {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::Compile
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

    fn outputs(&self) -> Vec<OutputSlot> {
        vec![OutputSlot::new(0, &format!("build/{}.o", self.id)).expect("slot")]
    }

    fn depfile(&self) -> Option<PathToken> {
        self.depfile.as_ref().map(|(token, _text)| token.clone())
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        if let Some((token, text)) = &self.depfile {
            std::fs::write(ctx.scratch_dir.join(token.as_path()), text).expect("depfile writable");
        }
        Ok(ActionOutput {
            payload: self.payload.as_bytes().to_vec(),
        })
    }
}

/// The dependent: declares the producer's slot 0 as an input and exposes
/// its preimage, so the scheduler can re-key it from the producer's output
/// digest (HM-15 constructive traces).
struct Dependent {
    id: ActionId,
    preimage: KeyPreimage,
    producer: ActionId,
    runs: Arc<AtomicUsize>,
}

impl Dependent {
    fn new(id: &str, ws: &Workspace, producer: ActionId) -> Self {
        Dependent {
            id: ActionId::new(id).expect("valid id"),
            preimage: dependent_preimage(ws),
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
        ActionKind::Compile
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

    fn outputs(&self) -> Vec<OutputSlot> {
        vec![OutputSlot::new(0, "build/main.o").expect("slot")]
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(ActionOutput {
            payload: format!("{} output", self.id).into_bytes(),
        })
    }
}

struct Fixture {
    cache_dir: PathBuf,
}

fn fixture(label: &str) -> Fixture {
    Fixture {
        cache_dir: scratch(label),
    }
}

fn provider(fx: &Fixture) -> Arc<CasCache> {
    Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(&fx.cache_dir).expect("store opens")),
            ActionCache::open(&fx.cache_dir).expect("action cache opens"),
        )
        .with_discovery(&fx.cache_dir, DiscoveryConfig::new(&fx.cache_dir))
        .expect("discovery opens"),
    )
}

/// A provider whose discovery root is the workspace (the A2/A3 pins hash
/// workspace files through the manifest-verify stat cache).
fn provider_over(fx: &Fixture, ws: &Workspace) -> Arc<CasCache> {
    Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(&fx.cache_dir).expect("store opens")),
            ActionCache::open(&fx.cache_dir).expect("action cache opens"),
        )
        .with_discovery(&fx.cache_dir, DiscoveryConfig::new(&ws.root))
        .expect("discovery opens"),
    )
}

fn run(fx: &Fixture, actions: Vec<Arc<dyn Action>>, build_id: &str) -> RunReport {
    run_with(fx, provider(fx), actions, build_id, None, &[]).0
}

/// Runs the graph over an explicit provider with its own per-build
/// journal, optionally with a state store (HM-15 slice b) and forced
/// action ids. Returns the report and the journal — take the journal by
/// value to read it back (dropping the last Arc joins the writer thread).
fn run_with(
    fx: &Fixture,
    provider: Arc<CasCache>,
    actions: Vec<Arc<dyn Action>>,
    build_id: &str,
    state: Option<StateStore>,
    forced: &[&str],
) -> (RunReport, Arc<Journal>) {
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(action).expect("added");
    }
    let journal = Arc::new(
        Journal::open(&fx.cache_dir, &BuildId::parse(build_id).expect("id"))
            .expect("journal opens"),
    );
    let mut scheduler = Scheduler::new(
        Arc::new(graph),
        provider,
        Arc::clone(&journal),
        2,
        BuildId::parse(build_id).expect("id"),
        &fx.cache_dir,
    );
    if let Some(state) = state {
        scheduler = scheduler.with_state(state);
    }
    let forced_ids: Vec<ActionId> = forced
        .iter()
        .map(|id| ActionId::new(*id).expect("valid id"))
        .collect();
    scheduler = scheduler.with_forced(forced_ids);
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let report = runtime.block_on(scheduler.run()).expect("run completes");
    (report, journal)
}

/// One journal reason: `(kind, detail, token, old, new, dep_action)`.
type ReasonTuple = (String, String, String, String, String, String);

/// The `action_reason` events one build's journal carries for `action`.
/// Taking the journal by value drops the last Arc, which drains the writer
/// thread before the file is replayed.
fn reasons_of(journal: Arc<Journal>, action: &str) -> Vec<ReasonTuple> {
    let path = journal.path().to_path_buf();
    drop(journal);
    hbr_events::JournalReader::read_all(&path)
        .expect("journal readable")
        .into_iter()
        .filter_map(|entry| match entry.event {
            Event::ActionReason {
                action_id,
                reason,
                detail,
                token,
                old_digest,
                new_digest,
                dep_action,
            } if action_id == action => Some((
                reason,
                detail,
                token.unwrap_or_default(),
                old_digest.unwrap_or_default(),
                new_digest.unwrap_or_default(),
                dep_action.unwrap_or_default(),
            )),
            _ => None,
        })
        .collect()
}

// HM-15 A1: "When a producer re-runs and yields a byte-identical output,
// none of its dependents execute."
//
// The dependent's key is built from the producer's output digest, so the
// byte-identical rebuild re-keys to the same concrete key and cuts off;
// when the producer's payload changes, the re-keyed dependent must re-run
// (the constructive half of the same mechanism — the part the HM-13 key
// could not express, because the dependent's key ignored its producer).
#[test]
fn a1_byte_identical_producer_output_cuts_off_its_dependents() {
    let ws = Workspace::new("a1");
    let fx = fixture("a1");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");
    let lib_v2 = Digest::of_bytes(b"lib v2");

    // Build 1: producer and dependent both run.
    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let producer_runs = Arc::clone(&producer.runs);
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let dependent_runs = Arc::clone(&dependent.runs);
    let first = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "a1-first",
    );
    assert_eq!(first.ran, 2, "the first build runs both actions");
    assert_eq!(producer_runs.load(Ordering::SeqCst), 1);
    assert_eq!(dependent_runs.load(Ordering::SeqCst), 1);
    assert!(first.is_success(), "{:?}", first.diagnostics);

    // Build 2: the producer's input changes (it re-runs) but its output is
    // byte-identical. The dependent must not execute: its re-keyed key
    // resolves to the same cached output.
    let producer = Producer::new("lib", lib_v2, "lib object v1");
    let producer_runs2 = Arc::clone(&producer.runs);
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let dependent_runs2 = Arc::clone(&dependent.runs);
    let second = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "a1-second",
    );
    assert_eq!(second.ran, 1, "only the producer re-runs");
    assert_eq!(second.cached, 1, "the dependent is cut off");
    assert_eq!(producer_runs2.load(Ordering::SeqCst), 1, "the producer ran");
    assert_eq!(
        dependent_runs2.load(Ordering::SeqCst),
        0,
        "A1: the dependent never executed (fresh double, served from cache)"
    );
    assert!(second.is_success(), "{:?}", second.diagnostics);

    // Build 3: the producer's input changes again (it re-runs) and its
    // output payload changes with it. The constructive-trace key of
    // the dependent changes with the producer output, so the dependent
    // re-runs and nothing stale is served.
    let lib_v3 = Digest::of_bytes(b"lib v3");
    let producer = Producer::new("lib", lib_v3, "lib object v2");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let dependent_runs3 = Arc::clone(&dependent.runs);
    let third = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "a1-third",
    );
    assert_eq!(
        third.ran, 2,
        "the changed producer output re-keys the dependent"
    );
    assert_eq!(third.cached, 0);
    assert_eq!(
        dependent_runs3.load(Ordering::SeqCst),
        1,
        "A1 mechanism: the dependent re-runs exactly once when the producer output changes"
    );
    assert!(third.is_success(), "{:?}", third.diagnostics);
}

// HM-15 scope (constructive-trace keys): the dependent's concrete key is a
// deterministic function of its declared preimage plus the producer's
// output digest — re-keying must not depend on build order, run order or
// any unkeyed state, and a dependent without an `ActionInput::Output`
// declaration keeps its declared key.
#[test]
fn constructive_trace_keys_derive_from_dependency_output_digests() {
    let ws = Workspace::new("trace");
    let fx = fixture("trace");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");

    // Two identical builds of the same graph must cache-hit the dependent
    // on the same concrete key (determinism of the re-keyed key).
    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let first = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "trace-first",
    );
    assert_eq!(first.ran, 2, "{:?}", first.diagnostics);

    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let second = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "trace-second",
    );
    assert_eq!(second.cached, 2, "both actions are cached on the same keys");
    assert!(second.is_success());
}

// HM-15 scope (seam boundary): a dependent that exposes no preimage keeps
// the HM-13 single-level seam — it resolves and stores under its declared
// key, exactly as before constructive traces existed.
#[test]
fn dependents_without_a_preimage_keep_the_single_level_seam() {
    /// The HM-13 shape: a declared key, no preimage exposure, no re-keying.
    struct PlainDependent {
        id: ActionId,
        declared: ActionKey,
        producer: ActionId,
        runs: Arc<AtomicUsize>,
    }

    impl Action for PlainDependent {
        fn id(&self) -> ActionId {
            self.id.clone()
        }
        fn kind(&self) -> ActionKind {
            ActionKind::Compile
        }
        fn key(&self) -> ActionKey {
            self.declared.clone()
        }
        fn preimage(&self) -> Option<KeyPreimage> {
            None
        }
        fn deps(&self) -> &[ActionId] {
            std::slice::from_ref(&self.producer)
        }
        fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            Ok(ActionOutput {
                payload: b"plain".to_vec(),
            })
        }
    }

    let ws = Workspace::new("single-level");
    let fx = fixture("single-level");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");

    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let declared = KeyBuilder::new(Domain::Clang)
        .arg(ArgToken::lit("plain"))
        .build()
        .key();
    let dependent = PlainDependent {
        id: ActionId::new("main").expect("id"),
        declared: declared.clone(),
        producer: ActionId::new("lib").expect("id"),
        runs: Arc::new(AtomicUsize::new(0)),
    };
    let runs = Arc::clone(&dependent.runs);

    let first = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "sl-first",
    );
    assert_eq!(first.ran, 2, "{:?}", first.diagnostics);
    assert!(first.is_success());

    // The second build resolves the declared key through the single-level
    // fallback: a plain hit, no constructive-trace involvement.
    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = PlainDependent {
        id: ActionId::new("main").expect("id"),
        declared: declared.clone(),
        producer: ActionId::new("lib").expect("id"),
        runs: Arc::new(AtomicUsize::new(0)),
    };
    let second = run(
        &fx,
        vec![Arc::new(producer), Arc::new(dependent)],
        "sl-second",
    );
    assert_eq!(second.cached, 2, "the declared key is stable across builds");
    assert_eq!(runs.load(Ordering::SeqCst), 1, "never re-ran");
}

// HM-15 A2: "A no-change rebuild loads state and performs zero re-hashes
// of unchanged files (stat only)."
//
// The producer's depfile discovers the workspace header, so the manifest
// level re-hashes it through the discovery stat cache on build 1. The
// build persists that stat cache at run end (`CacheProvider::persist`);
// the no-change rebuild loads it (plus the record state) and its
// verification is a stat pass — zero re-hashes.
#[test]
fn a2_no_change_rebuild_is_a_stat_pass_with_state_loaded() {
    let ws = Workspace::new("a2");
    // The stat cache's racy-window rule is settled at record time
    // (recorded_at - mtime), so the first hash must observe the file more
    // than the 1 s window after its last write for the persisted entry to
    // be trustworthy.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let fx = fixture("a2");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");
    let dep = "build/lib.o: %/include/common.h\n";

    let provider = provider_over(&fx, &ws);
    let producer = Producer::new("lib", lib_v1, "lib object v1").with_depfile(dep, &ws);
    let state = StateStore::open(&fx.cache_dir.join("state")).expect("state opens");
    let (first, journal) = run_with(
        &fx,
        Arc::clone(&provider),
        vec![Arc::new(producer)],
        "a2-first",
        Some(state),
        &[],
    );
    drop(journal);
    assert_eq!(first.ran, 1, "{:?}", first.diagnostics);
    assert!(first.is_success());
    assert_eq!(
        provider.stat_rehashes(),
        1,
        "build 1 re-hashed the discovered header once"
    );

    let provider = provider_over(&fx, &ws);
    let producer = Producer::new("lib", lib_v1, "lib object v1").with_depfile(dep, &ws);
    let state = StateStore::open(&fx.cache_dir.join("state")).expect("state opens");
    let (second, journal) = run_with(
        &fx,
        Arc::clone(&provider),
        vec![Arc::new(producer)],
        "a2-second",
        Some(state),
        &[],
    );
    drop(journal);
    assert_eq!(second.ran, 0, "A2: the no-change rebuild executes nothing");
    assert_eq!(second.cached, 1, "the action is served from the cache");
    assert!(
        second.is_success(),
        "A2: no diagnostics on the no-op rebuild: {:?}",
        second.diagnostics
    );
    assert_eq!(
        provider.stat_rehashes(),
        0,
        "A2: zero re-hashes of unchanged files (stat only)"
    );

    // The state loaded: the record the first build persisted is there.
    let state = StateStore::open(&fx.cache_dir.join("state")).expect("state opens");
    let loaded = state.load();
    assert_eq!(loaded.diagnostics.len(), 0);
    assert_eq!(loaded.records.len(), 1, "the action's record is persisted");
    let record = &loaded.records[&ActionId::new("lib").expect("id")];
    assert_eq!(
        record.output_digest,
        Digest::of_bytes(b"lib object v1").to_hex()
    );
    assert!(
        record.inputs.values().any(|hex| *hex
            == Digest::of_file(&ws.root.join("src/lib.c"))
                .expect("readable")
                .to_hex()),
        "the record carries the declared input digest"
    );
}

// HM-15 A3: "Every executed action carries a Reason; InputChanged names
// the token and both digests."
//
// Build 1 executes both actions: both journal `first_build`. Build 2
// edits the dependent's own input: its reason names the token and both
// digests while the producer (cached) carries no reason. Build 3 changes
// the producer's output: the dependent's reason names the producer.
#[test]
fn a3_every_executed_action_carries_a_reason() {
    let ws = Workspace::new("a3");
    let fx = fixture("a3");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");

    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let state = StateStore::open(&fx.cache_dir.join("state")).expect("state opens");
    let (first, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "a3-first",
        Some(state),
        &[],
    );
    assert_eq!(first.ran, 2, "{:?}", first.diagnostics);
    let mut reasons = reasons_of(Arc::clone(&journal), "main");
    assert_eq!(reasons.len(), 1, "the dependent executed once");
    assert_eq!(reasons.remove(0).0, "first_build");
    let mut reasons = reasons_of(journal, "lib");
    assert_eq!(reasons.len(), 1, "the producer executed once");
    assert_eq!(reasons.remove(0).0, "first_build");

    // Build 2: the dependent's own input changed (both digests named).
    std::fs::write(ws.root.join("src/main.c"), b"main v2").expect("edit");
    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let state = StateStore::open(&fx.cache_dir.join("state")).expect("state opens");
    let (second, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "a3-second",
        Some(state),
        &[],
    );
    assert_eq!(second.ran, 1, "only the dependent re-runs");
    assert_eq!(second.cached, 1, "the producer is cached (no reason event)");
    assert_eq!(
        reasons_of(Arc::clone(&journal), "lib").len(),
        0,
        "cached actions carry no reason"
    );
    let mut reasons = reasons_of(journal, "main");
    let (kind, _detail, token, old, new, _dep) = reasons.remove(0);
    assert_eq!(kind, "input_changed", "A3: the input change is named");
    assert_eq!(token, "@repo/src/main.c", "A3: the token is named");
    assert_eq!(
        old,
        Digest::of_bytes(b"main v1").to_hex(),
        "A3: the old digest"
    );
    assert_eq!(
        new,
        Digest::of_bytes(b"main v2").to_hex(),
        "A3: the new digest"
    );

    // Build 3: the producer's output changed (its input digest moves with
    // it); the dependent's own inputs are unchanged, so its reason names
    // the producer.
    let lib_v2 = Digest::of_bytes(b"lib v2");
    let producer = Producer::new("lib", lib_v2, "lib object v2");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let state = StateStore::open(&fx.cache_dir.join("state")).expect("state opens");
    let (third, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "a3-third",
        Some(state),
        &[],
    );
    assert_eq!(
        third.ran, 2,
        "the producer re-keys and the dependent re-runs"
    );
    let mut reasons = reasons_of(journal, "main");
    assert_eq!(reasons.len(), 1, "exactly one reason for the dependent");
    let (kind, _detail, _token, _old, _new, dep_action) = reasons.remove(0);
    assert_eq!(kind, "dep_output_changed");
    assert_eq!(dep_action, "lib", "the reason names the producer");
}

// HM-15 A4: "Corrupt or schema-mismatched state is discarded with a
// diagnostic and rebuilt from CAS, never trusted."
//
// Build 1 persists records; the state file is then overwritten with
// garbage; build 2 succeeds, carries the HBR-0211 diagnostic note, and
// the state is rebuilt from what the cache and actions actually produced.
#[test]
fn a4_corrupt_state_is_discarded_with_a_diagnostic_and_rebuilt() {
    let ws = Workspace::new("a4");
    let fx = fixture("a4");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");
    let state_dir = fx.cache_dir.join("state");

    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let state = StateStore::open(&state_dir).expect("state opens");
    let (first, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "a4-first",
        Some(state),
        &[],
    );
    assert!(first.is_success());
    drop(journal);
    assert!(
        StateStore::open(&state_dir)
            .expect("opens")
            .load()
            .records
            .len()
            == 2,
        "both records persisted"
    );

    // Corrupt the state file wholesale.
    let state_path = state_dir.join("graph.v1");
    std::fs::write(&state_path, b"garbage").expect("corrupts");

    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let state = StateStore::open(&state_dir).expect("state opens");
    let (second, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "a4-second",
        Some(state),
        &[],
    );
    drop(journal);
    assert_eq!(
        second.failed, 0,
        "A4: the build never fails on bad state: {:?}",
        second.diagnostics
    );
    assert_eq!(second.cancelled, 0);
    assert_eq!(
        second.diagnostics.len(),
        1,
        "A4: the discard is the only note: {:?}",
        second.diagnostics
    );
    assert_eq!(
        second.diagnostics[0].code().to_string(),
        "HBR-0211",
        "A4: the discard carries the diagnostic"
    );
    let loaded = StateStore::open(&state_dir).expect("opens").load();
    assert!(
        loaded.diagnostics.is_empty(),
        "the rewritten frame is valid"
    );
    assert_eq!(
        loaded.records.len(),
        2,
        "A4: the state is rebuilt from the run"
    );
}

// HM-15 scope (slice c, GC): the save drops the records of actions the
// graph no longer contains.
#[test]
fn state_gc_drops_records_of_removed_actions() {
    let ws = Workspace::new("gc");
    let fx = fixture("gc");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");
    let state_dir = fx.cache_dir.join("state");

    let lib = Producer::new("lib", lib_v1, "lib object v1");
    let extra = Producer::new("extra", lib_v1, "extra object v1");
    let state = StateStore::open(&state_dir).expect("state opens");
    let (first, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(lib), Arc::new(extra)],
        "gc-first",
        Some(state),
        &[],
    );
    drop(journal);
    assert_eq!(first.ran, 2, "{:?}", first.diagnostics);
    assert_eq!(
        StateStore::open(&state_dir)
            .expect("opens")
            .load()
            .records
            .len(),
        2
    );

    // Build 2 drops the `extra` action from the graph.
    let lib = Producer::new("lib", lib_v1, "lib object v1");
    let state = StateStore::open(&state_dir).expect("state opens");
    let (second, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(lib)],
        "gc-second",
        Some(state),
        &[],
    );
    drop(journal);
    assert!(second.is_success());
    let loaded = StateStore::open(&state_dir).expect("opens").load();
    assert_eq!(
        loaded.records.len(),
        1,
        "the removed action's record is GC'd on save"
    );
    assert!(
        loaded
            .records
            .contains_key(&ActionId::new("lib").expect("id"))
    );
}

// HM-15 scope (Reason::Forced): a forced action bypasses the cache, runs,
// and journals `forced`; its dependents still cut off on a byte-identical
// output.
#[test]
fn forced_actions_bypass_the_cache_and_journal_forced() {
    let ws = Workspace::new("forced");
    let fx = fixture("forced");
    let lib_v1 = Digest::of_file(&ws.root.join("src/lib.c")).expect("lib.c readable");
    let state_dir = fx.cache_dir.join("state");

    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let state = StateStore::open(&state_dir).expect("state opens");
    let (first, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "forced-first",
        Some(state),
        &[],
    );
    drop(journal);
    assert_eq!(first.ran, 2, "{:?}", first.diagnostics);

    // Build 2 forces the producer: it re-runs despite a warm cache; the
    // byte-identical output still cuts the dependent off.
    let producer = Producer::new("lib", lib_v1, "lib object v1");
    let producer_runs = Arc::clone(&producer.runs);
    let dependent = Dependent::new("main", &ws, ActionId::new("lib").expect("id"));
    let dependent_runs = Arc::clone(&dependent.runs);
    let state = StateStore::open(&state_dir).expect("state opens");
    let (second, journal) = run_with(
        &fx,
        provider(&fx),
        vec![Arc::new(producer), Arc::new(dependent)],
        "forced-second",
        Some(state),
        &["lib"],
    );
    assert_eq!(
        producer_runs.load(Ordering::SeqCst),
        1,
        "the forced producer re-ran"
    );
    assert_eq!(
        dependent_runs.load(Ordering::SeqCst),
        0,
        "the dependent stayed cut off"
    );
    assert_eq!(second.ran, 1);
    assert_eq!(second.cached, 1);
    let reasons = reasons_of(journal, "lib");
    assert_eq!(reasons.len(), 1, "exactly one executed action reason");
    assert_eq!(
        reasons.last().map(|reason| reason.0.clone()),
        Some("forced".to_owned()),
        "the forced action journals Forced"
    );
}
