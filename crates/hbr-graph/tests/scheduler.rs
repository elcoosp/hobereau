//! HM-04 scheduler contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pins:
//! - A1: "A cached action's `run()` is never called (invocation-counter test)."
//! - A2: "A diamond DAG executes each action exactly once, deps before dependents; a failed action cancels downstream and emits an HBR-coded diagnostic."

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, Journal};
use hbr_graph::{Action, ActionGraph, ActionId, ActionOutput, ExecCtx, Scheduler};

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-sched-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A deterministic key for a fake action (no filesystem access: the argv is
/// already token-shaped, so the rewrite root is irrelevant).
fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("scheduler-test-toolchain")
        .sdk_fingerprint("scheduler-test-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// What a fake action does when run.
enum Behavior {
    /// Succeed with these payload bytes.
    Ok(&'static [u8]),
    /// Fail with this diagnostic.
    Fail(Diagnostic),
}

/// A fake [`Action`]: counts invocations and records start/end into a shared
/// log, so tests can prove exactly-once execution and dep ordering.
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    behavior: Behavior,
    runs: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
}

impl FakeAction {
    fn new(
        id: &str,
        deps: &[&str],
        behavior: Behavior,
        runs: Arc<AtomicUsize>,
        log: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        FakeAction {
            id: ActionId::new(id).expect("valid id"),
            key: key_for(id),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
            behavior,
            runs,
            log,
        }
    }
}

impl Action for FakeAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> hbr_graph::ActionKind {
        hbr_graph::ActionKind::compile()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::Relaxed);
        self.log
            .lock()
            .expect("log lock")
            .push(format!("start:{}", self.id));
        let output = match &self.behavior {
            Behavior::Ok(bytes) => ActionOutput {
                payload: bytes.to_vec(),
            },
            Behavior::Fail(diagnostic) => {
                self.log
                    .lock()
                    .expect("log lock")
                    .push(format!("end:{}", self.id));
                return Err(diagnostic.clone());
            }
        };
        self.log
            .lock()
            .expect("log lock")
            .push(format!("end:{}", self.id));
        Ok(output)
    }
}

fn fake_ok(id: &str, deps: &[&str]) -> (FakeAction, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let (action, runs, log) = fake_with(id, deps, Behavior::Ok(b"fake output"));
    (action, runs, log)
}

fn fake_with(
    id: &str,
    deps: &[&str],
    behavior: Behavior,
) -> (FakeAction, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    (
        FakeAction::new(id, deps, behavior, Arc::clone(&runs), Arc::clone(&log)),
        runs,
        log,
    )
}

struct Fixture {
    cas: Arc<CasStore>,
    /// The provider the scheduler consumes (HM-13 `CacheProvider` seam).
    provider: Arc<hbr_graph::CasCache>,
    journal: Arc<Journal>,
    cache: PathBuf,
}

fn fixture(label: &str) -> Fixture {
    let cache = scratch(label);
    let cas = Arc::new(CasStore::open(&cache).expect("store opens"));
    let journal = Arc::new(
        Journal::open(&cache, &BuildId::parse("sched-test").expect("id")).expect("journal opens"),
    );
    Fixture {
        provider: Arc::new(hbr_graph::CasCache::new(
            Arc::clone(&cas),
            hbr_cas::ActionCache::open(&cache).expect("action cache opens"),
        )),
        cas,
        journal,
        cache,
    }
}

/// Closes the fixture's journal: the MPSC drains and the file is complete
/// before the test reads it back.
fn close_journal(journal: Arc<Journal>) {
    Arc::try_unwrap(journal)
        .expect("the scheduler released its journal reference")
        .close()
        .expect("journal drains and closes");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_cached_action_run_is_never_called() {
    let fx = fixture("cached");
    let (action, runs, _log) = fake_ok("cached-action", &[]);
    let key = action.key();

    // Pre-populate the CAS exactly as a previous build would have.
    fx.cas
        .put(&key, b"previous build output", 5)
        .expect("seed CAS");

    let mut graph = ActionGraph::new();
    graph.add(Arc::new(action)).expect("action added");
    let report = Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.provider) as Arc<dyn hbr_graph::CacheProvider>,
        Arc::clone(&fx.journal),
        2,
        BuildId::parse("cached-build").expect("id"),
        &fx.cache,
    )
    .run()
    .await
    .expect("scheduler runs");

    assert_eq!(runs.load(Ordering::Relaxed), 0, "A1: run() is never called");
    assert_eq!(report.cached, 1, "the action counts as a cache hit");
    assert_eq!(report.ran, 0);
    assert!(report.diagnostics.is_empty(), "no failures");
    assert_eq!(report.cached + report.ran + report.skipped, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_cache_hit_short_circuits_before_run_and_journals_the_key() {
    let fx = fixture("journal-hit");
    let (action, runs, _log) = fake_ok("journalled-hit", &[]);
    let key = action.key();
    fx.cas.put(&key, b"journal me", 1).expect("seed CAS");

    let mut graph = ActionGraph::new();
    graph.add(Arc::new(action)).expect("added");
    Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.provider) as Arc<dyn hbr_graph::CacheProvider>,
        Arc::clone(&fx.journal),
        2,
        BuildId::parse("hit-build").expect("id"),
        &fx.cache,
    )
    .run()
    .await
    .expect("runs");

    close_journal(fx.journal);
    let text = std::fs::read_to_string(fx.cache.join("journals").join("sched-test.ndjson"))
        .expect("journal readable");
    assert!(
        text.contains("\"cache_hit\""),
        "a cache_hit event is journalled: {text}"
    );
    assert!(
        text.contains(&key.to_string()),
        "the hit event carries the action key: {text}"
    );
    assert_eq!(runs.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_diamond_executes_each_action_once_deps_before_dependents() {
    let fx = fixture("diamond");
    // Diamond: root → (left, right) → sink.
    let (root, root_runs, root_log) = fake_ok("root", &[]);
    let (left, left_runs, left_log) = fake_ok("left", &["root"]);
    let (right, right_runs, right_log) = fake_ok("right", &["root"]);
    let (sink, sink_runs, sink_log) = fake_ok("sink", &["left", "right"]);

    let mut graph = ActionGraph::new();
    for action in [root, left, right, sink] {
        graph.add(Arc::new(action)).expect("added");
    }
    let report = Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.provider) as Arc<dyn hbr_graph::CacheProvider>,
        Arc::clone(&fx.journal),
        2,
        BuildId::parse("diamond-build").expect("id"),
        &fx.cache,
    )
    .run()
    .await
    .expect("runs");

    assert!(matches!(report.diagnostics.as_slice(), []), "no failures");
    for (label, runs) in [
        ("root", &root_runs),
        ("left", &left_runs),
        ("right", &right_runs),
        ("sink", &sink_runs),
    ] {
        assert_eq!(
            runs.load(Ordering::Relaxed),
            1,
            "A2: {label} ran exactly once"
        );
    }
    assert_eq!(report.ran, 4);

    // Deps before dependents: root ends before both branches start; the sink
    // starts only after both branches end.
    let events = |log: &Arc<Mutex<Vec<String>>>| log.lock().expect("log lock").clone();
    let (root_events, left_events, right_events, sink_events) = (
        events(&root_log),
        events(&left_log),
        events(&right_log),
        events(&sink_log),
    );
    assert_eq!(root_events, vec!["start:root", "end:root"]);
    assert!(
        root_events[1] != sink_events[0],
        "sink never starts before root finishes"
    );
    assert_eq!(left_events.last().map(String::as_str), Some("end:left"));
    assert_eq!(right_events.last().map(String::as_str), Some("end:right"));
    assert_eq!(sink_events[0], "start:sink");
    // The sink cannot have started before either branch ended: the scheduler
    // is wave-based, and its first journal event for the sink is a start.
    close_journal(fx.journal);
    let journal = std::fs::read_to_string(fx.cache.join("journals").join("sched-test.ndjson"))
        .expect("journal");
    let sink_start = journal
        .lines()
        .position(|line| line.contains("\"action_start\"") && line.contains("sink"))
        .expect("sink starts");
    let left_end = journal
        .lines()
        .position(|line| line.contains("\"action_end\"") && line.contains("left"))
        .expect("left ends");
    let right_end = journal
        .lines()
        .position(|line| line.contains("\"action_end\"") && line.contains("right"))
        .expect("right ends");
    assert!(
        sink_start > left_end && sink_start > right_end,
        "deps ran first"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_failed_action_cancels_downstream_and_emits_hbr_coded_diagnostic() {
    let fx = fixture("fail");
    let failing = Diagnostic::new(
        Code::new(4),
        "fake failure: input file vanished",
        "check that the input file exists and is readable",
    );
    let (root, root_runs, _root_log) = fake_ok("root", &[]);
    let (bad, bad_runs, _bad_log) = fake_with("bad", &["root"], Behavior::Fail(failing.clone()));
    let (healthy, healthy_runs, _healthy_log) = fake_ok("healthy", &["root"]);
    let (downstream, downstream_runs, _downstream_log) = fake_ok("downstream", &["bad"]);

    let mut graph = ActionGraph::new();
    for action in [root, bad, healthy, downstream] {
        graph.add(Arc::new(action)).expect("added");
    }
    let report = Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.provider) as Arc<dyn hbr_graph::CacheProvider>,
        Arc::clone(&fx.journal),
        2,
        BuildId::parse("fail-build").expect("id"),
        &fx.cache,
    )
    .run()
    .await
    .expect("the scheduler itself does not fail");

    assert_eq!(
        bad_runs.load(Ordering::Relaxed),
        1,
        "the failing action ran"
    );
    assert_eq!(
        downstream_runs.load(Ordering::Relaxed),
        0,
        "A2: downstream is cancelled"
    );
    assert_eq!(
        healthy_runs.load(Ordering::Relaxed),
        1,
        "independent branches finish"
    );
    assert_eq!(root_runs.load(Ordering::Relaxed), 1);
    assert_eq!(report.failed, 1);
    assert_eq!(report.skipped, 1);
    assert_eq!(report.ran, 2);
    assert_eq!(report.diagnostics.len(), 1);
    assert_eq!(
        report.diagnostics[0].code().to_string(),
        "HBR-0004",
        "the emitted diagnostic carries its HBR code"
    );

    // The journal records the failure diagnostic with its code.
    close_journal(fx.journal);
    let journal = std::fs::read_to_string(fx.cache.join("journals").join("sched-test.ndjson"))
        .expect("journal");
    assert!(
        journal.contains("\"diagnostic\"") && journal.contains("HBR-0004"),
        "the failure is journalled as a diagnostic event: {journal}"
    );
    assert!(
        !journal
            .lines()
            .any(|line| line.contains("downstream") && line.contains("\"action_start\"")),
        "the cancelled action never starts"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduler_rejects_unknown_deps_with_hbr_0201() {
    let fx = fixture("unknown-dep");
    let (orphan, _runs, _log) = fake_ok("orphan", &["ghost"]);
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(orphan)).expect("added");

    let error = Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.provider) as Arc<dyn hbr_graph::CacheProvider>,
        Arc::clone(&fx.journal),
        2,
        BuildId::parse("unknown-dep-build").expect("id"),
        &fx.cache,
    )
    .run()
    .await
    .expect_err("unknown dep fails validation");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0201");
    assert!(error.to_string().contains("ghost"));
}
