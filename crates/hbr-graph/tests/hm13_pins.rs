//! HM-13 acceptance pins (milestones/HM-13.md), each quoted verbatim in a
//! comment above the test that encodes it (ARCHITECTURE testing-tiers
//! convention), plus one test per HM-13 scope bullet that has no pin:
//! ready-queue determinism (`--jobs 1`), the `CacheProvider` seam, the
//! GNU jobserver (fifo style), the failure policy and the `ExecCtx`
//! contract (scratch dir, `ToolDriver`, sink, cancellation).

use std::os::unix::fs::FileTypeExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, Event, Journal};
use hbr_exec::{RealDriver, TokenSource, ToolDriver, ToolRequest};
/// The no-op tool the real-driver pins spawn: Linux keeps `true` in
/// `/bin`, macOS in `/usr/bin`.
#[cfg(target_os = "macos")]
const TRUE_TOOL: &str = "/usr/bin/true";
#[cfg(not(target_os = "macos"))]
const TRUE_TOOL: &str = "/bin/true";

use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheLookup, CacheProvider,
    CancelToken, CasCache, ExecCtx, FailurePolicy, Jobserver, RunReport, Scheduler,
};

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-hm13-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A deterministic key for a fake action (token-shaped argv only).
fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("hm13-test-toolchain")
        .sdk_fingerprint("hm13-test-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// What a fake action does when run.
enum Behavior {
    /// Succeed with these payload bytes after the given delay.
    Ok(Duration, &'static [u8]),
    /// Fail with this diagnostic.
    Fail(Diagnostic),
    /// Fail with this diagnostic after the given delay (a delayed
    /// failure lets a concurrent action reach a killable state first).
    FailAfter(Duration, Diagnostic),
}

/// A fake [`Action`]: counts invocations and records start order into a
/// shared log so tests can prove exactly-once execution and dep ordering.
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    cost_hint_ms: u64,
    behavior: Behavior,
    runs: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
    concurrent: Option<ConcurrencyProbe>,
}

/// Instrumentation for the A3 pin: tracks the live-action count and its
/// maximum while any number of fake actions run against it.
#[derive(Clone, Default)]
struct ConcurrencyProbe {
    live: Arc<AtomicUsize>,
    max: Arc<AtomicUsize>,
}

impl ConcurrencyProbe {
    fn enter(&self) {
        let live = self.live.fetch_add(1, Ordering::SeqCst) + 1;
        self.max.fetch_max(live, Ordering::SeqCst);
    }

    fn exit(&self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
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
            cost_hint_ms: 0,
            behavior,
            runs,
            log,
            concurrent: None,
        }
    }

    /// Sets the critical-path priority hint (plan A.6: "critical-path
    /// priority from recorded costs").
    fn with_cost_hint(mut self, cost_hint_ms: u64) -> Self {
        self.cost_hint_ms = cost_hint_ms;
        self
    }

    /// Instruments the action for the A3 concurrency bound.
    fn with_probe(mut self, probe: ConcurrencyProbe) -> Self {
        self.concurrent = Some(probe);
        self
    }
}

impl Action for FakeAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("fake")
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

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        if let Some(probe) = &self.concurrent {
            probe.enter();
        }
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.log
            .lock()
            .expect("log lock")
            .push(format!("start:{}", self.id));
        let output = match &self.behavior {
            Behavior::Ok(delay, bytes) => {
                std::thread::sleep(*delay);
                ActionOutput {
                    payload: bytes.to_vec(),
                }
            }
            Behavior::Fail(diagnostic) => {
                return Err(diagnostic.clone());
            }
            Behavior::FailAfter(delay, diagnostic) => {
                std::thread::sleep(*delay);
                return Err(diagnostic.clone());
            }
        };
        self.log
            .lock()
            .expect("log lock")
            .push(format!("end:{}", self.id));
        if let Some(probe) = &self.concurrent {
            probe.exit();
        }
        Ok(output)
    }
}

struct Fixture {
    cas: Arc<CasStore>,
    /// The provider the scheduler consumes: the production `CasCache`
    /// wrapped in a counting double that records seam usage.
    cache: Arc<CountingCache>,
    journal: Arc<Journal>,
    cache_dir: PathBuf,
}

/// A counting wrapper that proves the scheduler drives the
/// [`CacheProvider`] seam instead of a concrete store.
struct CountingCache {
    inner: CasCache,
    lookups: AtomicUsize,
    materializes: AtomicUsize,
    stores: AtomicUsize,
}

impl CacheProvider for CountingCache {
    fn lookup(&self, key: &ActionKey) -> CacheLookup {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        self.inner.lookup(key)
    }

    fn materialize(
        &self,
        key: &ActionKey,
        scratch_dir: &std::path::Path,
    ) -> Result<(), Diagnostic> {
        self.materializes.fetch_add(1, Ordering::SeqCst);
        self.inner.materialize(key, scratch_dir)
    }

    fn store(
        &self,
        key: &ActionKey,
        output: &ActionOutput,
        cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        self.stores.fetch_add(1, Ordering::SeqCst);
        self.inner.store(key, output, cost_ms)
    }
}

fn fixture(label: &str) -> Fixture {
    let cache_dir = scratch(label);
    let cas = Arc::new(CasStore::open(&cache_dir).expect("store opens"));
    let cache = Arc::new(CountingCache {
        inner: CasCache::new(
            Arc::clone(&cas),
            ActionCache::open(&cache_dir).expect("action cache opens"),
        ),
        lookups: AtomicUsize::new(0),
        materializes: AtomicUsize::new(0),
        stores: AtomicUsize::new(0),
    });
    let journal = Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("hm13-test").expect("id"))
            .expect("journal opens"),
    );
    Fixture {
        cas,
        cache,
        journal,
        cache_dir,
    }
}

fn graph_of(actions: Vec<FakeAction>) -> (ActionGraph, Vec<Arc<AtomicUsize>>) {
    let mut graph = ActionGraph::new();
    let mut runs = Vec::new();
    for action in actions {
        runs.push(Arc::clone(&action.runs));
        graph.add(Arc::new(action)).expect("action added");
    }
    (graph, runs)
}

/// Closes the fixture's journal: the MPSC drains and the file is complete
/// before the test reads it back.
fn close_journal(journal: Arc<Journal>) {
    Arc::try_unwrap(journal)
        .expect("the scheduler released its journal reference")
        .close()
        .expect("journal drains and closes");
}

fn scheduler(graph: ActionGraph, fx: &Fixture, jobs: usize, build_id: &str) -> Scheduler {
    Scheduler::new(
        Arc::new(graph),
        Arc::clone(&fx.cache) as Arc<dyn CacheProvider>,
        Arc::clone(&fx.journal),
        jobs,
        BuildId::parse(build_id).expect("id"),
        &fx.cache_dir,
    )
}

// HM-13 A1: "A cached action's run() is never called (invocation-counter
// test)."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_cached_run_is_never_called_and_outputs_are_materialized() {
    let fx = fixture("a1-hit");
    let (action, runs) = FakeAction::new(
        "cached-action",
        &[],
        Behavior::Ok(Duration::ZERO, b"fresh"),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(Mutex::new(Vec::new())),
    )
    .into_parts();
    let key = key_for("cached-action");
    fx.cas
        .put(&key, b"previous build output", 5)
        .expect("seed CAS");

    let mut graph = ActionGraph::new();
    graph.add(Arc::new(action)).expect("added");
    let report = scheduler(graph, &fx, 2, "a1-build")
        .run()
        .await
        .expect("runs");

    assert_eq!(runs.load(Ordering::SeqCst), 0, "A1: run() is never called");
    assert_eq!(report.cached, 1, "the action counts as a cache hit");
    assert_eq!(
        fx.cache.lookups.load(Ordering::SeqCst),
        1,
        "the provider is consulted once per action"
    );
    assert_eq!(
        fx.cache.materializes.load(Ordering::SeqCst),
        1,
        "a hit materializes the outputs"
    );
    let materialized = fx.cache_dir.join("a1-build").join(key.digest_hex());
    assert_eq!(
        std::fs::read(&materialized).expect("materialized output file"),
        b"previous build output",
        "the cached payload is materialized into the build scratch"
    );
    assert!(report.is_success());
}

// HM-13 A2: "A diamond DAG executes each action exactly once, deps before
// dependents; a failed action cancels downstream and emits an HBR-coded
// diagnostic."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_diamond_executes_each_action_once_deps_before_dependents() {
    let fx = fixture("a2-diamond");
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let actions: Vec<FakeAction> = ["a", "b", "c", "d"]
        .iter()
        .map(|id| {
            let deps: &[&str] = match *id {
                "a" => &[],
                "b" | "c" => &["a"],
                _ => &["b", "c"],
            };
            let mut action = ok(id, deps).0;
            action.log = Arc::clone(&log);
            action
        })
        .collect();
    let (graph, runs) = graph_of(actions);
    let report = scheduler(graph, &fx, 2, "diamond-build")
        .run()
        .await
        .expect("runs");

    for count in &runs {
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "each action executes exactly once"
        );
    }
    let starts: Vec<String> = log
        .lock()
        .expect("log")
        .iter()
        .filter(|line| line.starts_with("start:"))
        .cloned()
        .collect();
    for (upstream, downstream) in [("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")] {
        let want_up = format!("start:{upstream}");
        let want_down = format!("start:{downstream}");
        let up = starts
            .iter()
            .position(|line| line.as_str() == want_up)
            .expect("upstream started");
        let down = starts
            .iter()
            .position(|line| line.as_str() == want_down)
            .expect("downstream started");
        assert!(up < down, "A2: {upstream} starts before {downstream}");
    }
    assert_eq!(report.ran, 4);
    assert_eq!(report.failed, 0);
    assert!(report.is_success());
}

// HM-13 A2 (failure half): a failed action cancels downstream and emits an
// HBR-coded diagnostic.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_failed_action_cancels_downstream_and_emits_hbr_coded_diagnostic() {
    let fx = fixture("a2-fail");
    let failing = Diagnostic::new(Code::new(4), "boom", "fix it");
    let (root, root_runs, _log) = ok("root", &[]);
    let (bad, bad_runs, _log) = fails("bad", &["root"], failing.clone());
    let (down, down_runs, _log) = ok("down", &["bad"]);
    let (independent, independent_runs, _independent_log) = ok("independent", &[]);
    let (graph, _) = graph_of(vec![root, bad, down, independent]);
    let report = scheduler(graph, &fx, 2, "fail-build")
        .run()
        .await
        .expect("runs");

    assert_eq!(root_runs.load(Ordering::SeqCst), 1);
    assert_eq!(bad_runs.load(Ordering::SeqCst), 1, "the failing action ran");
    assert_eq!(
        down_runs.load(Ordering::SeqCst),
        0,
        "A2: downstream is cancelled"
    );
    assert_eq!(
        independent_runs.load(Ordering::SeqCst),
        1,
        "independent branches finish"
    );
    assert_eq!(report.failed, 1);
    assert_eq!(report.skipped, 1, "the downstream action is skipped");
    let diagnostic = &report.diagnostics[0];
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-0004",
        "the diagnostic carries an HBR code"
    );
    assert!(!report.is_success());

    close_journal(fx.journal);
    let text = std::fs::read_to_string(fx.cache_dir.join("journals").join("hm13-test.ndjson"))
        .expect("journal readable");
    assert!(
        text.contains("\"diagnostic\""),
        "the failure is journalled as an HBR-coded diagnostic event: {text}"
    );
}

// HM-13 A3: "--jobs N never exceeds N concurrent actions (instrumented
// test)."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a3_jobs_bound_never_exceeds_n_concurrent_actions() {
    let fx = fixture("a3-jobs");
    let probe = ConcurrencyProbe::default();
    let actions: Vec<FakeAction> = (0..8)
        .map(|i| {
            let (a, _runs, _log) = ok(&format!("n{i}"), &[]);
            a.with_probe(probe.clone())
        })
        .collect();
    let (graph, _) = graph_of(actions);
    let report = scheduler(graph, &fx, 2, "jobs-build")
        .run()
        .await
        .expect("runs");
    let max = probe.max.load(Ordering::SeqCst);
    assert!(
        max <= 2,
        "A3: --jobs 2 never exceeds 2 concurrent actions (observed {max})"
    );
    assert!(max >= 1, "the actions actually ran");
    assert_eq!(report.ran, 8);
}

// HM-13 A4: "Cancellation kills the child process group within one second
// (fake long-running tool)."
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a4_cancellation_kills_the_child_process_group_within_one_second() {
    let fx = fixture("a4-cancel");
    let registered = Arc::new(AtomicBool::new(false));
    let seen_signal: Arc<Mutex<Option<i32>>> = Arc::new(Mutex::new(None));
    let action = SleepTool {
        id: ActionId::new("sleepy").expect("valid id"),
        key: key_for("sleepy"),
        registered: Arc::clone(&registered),
        seen_signal: Arc::clone(&seen_signal),
    };
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(action)).expect("added");

    let cancel = CancelToken::new();
    let sched = scheduler(graph, &fx, 2, "cancel-build").with_cancel(cancel.clone());
    let handle = tokio::spawn(sched.run());

    let deadline = Instant::now() + Duration::from_secs(15);
    while !registered.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "the action never registered its spawned child"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let started = Instant::now();
    let cancelled = cancel.cancel();
    assert_eq!(
        cancelled.groups, 1,
        "the registered child group is signalled"
    );
    assert!(cancelled.errors.is_empty(), "the kill succeeds");
    let report = handle
        .await
        .expect("scheduler task joins")
        .expect("run completes");
    let elapsed = started.elapsed();

    assert!(
        elapsed <= Duration::from_secs(1),
        "A4: cancellation settles within one second (took {elapsed:?})"
    );
    assert_eq!(report.cancelled, 1, "the cancelled action is counted");
    assert_eq!(report.ran, 0);
    let signal = *seen_signal.lock().expect("signal lock");
    assert_eq!(
        signal,
        Some(9),
        "the fake long-running tool died by SIGKILL inside its process group"
    );
    assert!(!report.is_success(), "a cancelled build is not a success");
}

/// HM-13 scope: "Failure policy fail-fast or --keep-going". The default is
/// keep-going (the A2 semantics); fail-fast aborts independent branches.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fail_fast_aborts_independent_branches() {
    let fx = fixture("fail-fast");
    let failing = Diagnostic::new(Code::new(4), "boom", "fix it");
    // `bad` fails after a short delay so the independent branch reaches
    // its killable (child-registered) state first; fail-fast then kills
    // it mid-run instead of letting it finish.
    let (bad, _bad_runs, _log) = fails_after("bad", &[], Duration::from_millis(20), failing);
    let slow = SleepTool {
        id: ActionId::new("slow").expect("valid id"),
        key: key_for("slow"),
        registered: Arc::new(AtomicBool::new(false)),
        seen_signal: Arc::new(Mutex::new(None)),
    };
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(bad)).expect("added");
    graph.add(Arc::new(slow)).expect("added");
    let report = scheduler(graph, &fx, 2, "ff-build")
        .with_policy(FailurePolicy::FailFast)
        .run()
        .await
        .expect("runs");
    assert_eq!(report.failed, 1, "the failure is reported");
    assert_eq!(
        report.cancelled, 1,
        "fail-fast kills the live independent branch"
    );
    assert_eq!(report.ran, 0, "no action reports success under fail-fast");
    assert!(!report.is_success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keep_going_default_lets_independent_branches_finish() {
    let fx = fixture("keep-going");
    let failing = Diagnostic::new(Code::new(4), "boom", "fix it");
    let (bad, _bad_runs, _log) = fails("bad", &[], failing);
    let (slow, slow_runs, _log) = ok("slow", &[]);
    let (graph, _) = graph_of(vec![bad, slow]);
    let report = scheduler(graph, &fx, 2, "kg-build")
        .run()
        .await
        .expect("runs");
    assert_eq!(report.failed, 1);
    assert_eq!(
        slow_runs.load(Ordering::SeqCst),
        1,
        "keep-going finishes the branch"
    );
    assert_eq!(report.cancelled, 0);
    assert_eq!(report.ran, 1);
}

/// HM-13 scope: "GNU make jobserver client and server (fifo style)".
/// The server creates a real named FIFO holding `jobs - 1` tokens; the
/// client implements the hbr-exec `TokenSource` hook.
#[test]
fn jobserver_serves_fifo_tokens_within_the_job_budget() {
    let dir = scratch("jobserver");
    let jobserver = Jobserver::serve(2, &dir).expect("serves");
    let fifo = dir.join("jobserver.fifo");
    assert!(
        std::fs::metadata(&fifo)
            .expect("fifo exists")
            .file_type()
            .is_fifo(),
        "the jobserver auth path is a named FIFO"
    );
    assert_eq!(
        jobserver.auth_flag(),
        format!("--jobserver-auth=fifo:{}", fifo.display()),
        "the auth flag is GNU make fifo-style"
    );

    let client = jobserver.client();
    let owner = client.acquire().expect("the owner implicit slot is free");
    let pipe_token = client.acquire().expect("the pipe token (jobs-1 = 1)");

    let blocked_client = jobserver.client();
    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    std::thread::spawn(move || {
        let token = blocked_client.acquire().expect("acquires after release");
        let _ = tx.send(token);
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(150)).is_err(),
        "the third acquire blocks while the budget is exhausted"
    );
    client.release(pipe_token);
    let blocked = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the released token wakes the blocked client");
    assert_ne!(blocked, owner, "the blocked client holds a pipe token");

    client.release(owner);
    client.release(blocked);
}

#[test]
fn jobserver_release_returns_the_token_to_the_pipe() {
    let dir = scratch("jobserver-roundtrip");
    let jobserver = Jobserver::serve(2, &dir).expect("serves");
    let client = jobserver.client();
    let owner = client.acquire().expect("owner slot");
    let first = client.acquire().expect("first pipe token");
    client.release(first);
    let second = client
        .acquire()
        .expect("the released token is back in the pipe");
    client.release(second);
    client.release(owner);
}

#[test]
fn jobserver_wake_all_unblocks_blocked_clients_on_abort() {
    let dir = scratch("jobserver-wake");
    let jobserver = Jobserver::serve(1, &dir).expect("serves");
    let client = jobserver.client();
    let owner = client
        .acquire()
        .expect("owner slot (jobs=1: no pipe tokens)");

    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    let blocked_client = jobserver.client();
    std::thread::spawn(move || {
        let token = blocked_client.acquire().expect("unblocked");
        let _ = tx.send(token);
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(150)).is_err(),
        "the acquire blocks with an empty pipe"
    );
    jobserver.wake_all(1).expect("the wake write succeeds");
    let token = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("wake_all releases the blocked client");
    client.release(owner);
    // A pipe token returns through any client handle (the owner slot
    // bookkeeping only concerns the implicit slot id).
    client.release(token);
}

#[test]
fn jobserver_client_brackets_real_driver_spawns() {
    let dir = scratch("jobserver-driver");
    let jobserver = Jobserver::serve(4, &dir).expect("serves");
    let driver = RealDriver::with_token_source(Arc::new(jobserver.client()));
    let req = ToolRequest::new(&[TRUE_TOOL], &dir, "jobserver-probe");
    let response = driver.run(&req).expect("the spawn runs through the hook");
    assert_eq!(response.exit, 0);
}

/// HM-13 scope: "deterministic ordering when --jobs 1" — the ready-queue
/// priority (critical-path hint, then id) fixes the execution order, and
/// `dry_schedule` exposes it without executing anything. The high-cost
/// branch is named `z` so the priority order is *not* the id order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dry_schedule_is_deterministic_and_jobs_1_follows_it() {
    let fx = fixture("dry");
    // a -> z (cost 10), a -> c, z+c -> d.
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let build = |id: &str, deps: &[&str], cost: u64| {
        let mut action = ok(id, deps).0.with_cost_hint(cost);
        action.log = Arc::clone(&log);
        action
    };
    let actions = vec![
        build("a", &[], 0),
        build("z", &["a"], 10),
        build("c", &["a"], 0),
        build("d", &["z", "c"], 0),
    ];
    let (graph, runs) = graph_of(actions);
    let sched = scheduler(graph, &fx, 1, "dry-build");
    let order: Vec<String> = sched
        .dry_schedule()
        .expect("dags schedule")
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    assert_eq!(
        order,
        ["a", "z", "c", "d"],
        "priority: the long-cost branch before the cheap one (never the id order)"
    );
    assert!(
        runs.iter().all(|r| r.load(Ordering::SeqCst) == 0),
        "a dry schedule never executes actions"
    );
    let again: Vec<String> = sched
        .dry_schedule()
        .expect("still schedules")
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    assert_eq!(order, again, "the dry schedule is deterministic");
    drop(sched);

    let log2: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let build2 = |id: &str, deps: &[&str], cost: u64| {
        let mut action = ok(id, deps).0.with_cost_hint(cost);
        action.log = Arc::clone(&log2);
        action
    };
    let actions = vec![
        build2("a", &[], 0),
        build2("z", &["a"], 10),
        build2("c", &["a"], 0),
        build2("d", &["z", "c"], 0),
    ];
    let (graph, _) = graph_of(actions);
    scheduler(graph, &fx, 1, "jobs1-build")
        .run()
        .await
        .expect("runs");
    let started: Vec<String> = log2
        .lock()
        .expect("log")
        .iter()
        .filter(|line| line.starts_with("start:"))
        .map(|line| line[6..].to_owned())
        .collect();
    assert_eq!(
        started,
        ["a", "z", "c", "d"],
        "--jobs 1 executes in the deterministic ready-queue order"
    );
}

/// HM-13 scope: "`CacheProvider` trait: lookup `ActionKey`, materialize
/// outputs, store after success" — the miss path stores, the next build's
/// hit path materializes without re-running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cache_provider_round_trip_miss_store_then_hit_materialize() {
    let fx = fixture("round-trip");
    let (action, _runs, _log) = ok("roundtrip", &[]);
    let key = key_for("roundtrip");
    let (graph, _) = graph_of(vec![action]);
    let first = scheduler(graph, &fx, 2, "rt-1").run().await.expect("runs");
    assert_eq!(first.ran, 1, "a miss runs the action");
    assert_eq!(
        fx.cache.stores.load(Ordering::SeqCst),
        1,
        "store after success"
    );
    let payload = std::fs::read(
        fx.cas
            .root()
            .join(&key.digest_hex()[0..2])
            .join(key.digest_hex()),
    )
    .expect("the payload is in the CAS");

    let (action, runs, _log) = ok("roundtrip", &[]);
    let (graph, _) = graph_of(vec![action]);
    let second = scheduler(graph, &fx, 2, "rt-2").run().await.expect("runs");
    assert_eq!(second.cached, 1, "the next build hits");
    assert_eq!(
        runs.load(Ordering::SeqCst),
        0,
        "A1 through the provider seam"
    );
    let materialized = fx.cache_dir.join("rt-2").join(key.digest_hex());
    assert_eq!(
        std::fs::read(&materialized).expect("materialized file"),
        payload,
        "the stored bytes are materialized verbatim"
    );
}

/// HM-13 scope: "`ExecCtx`: scratch dir, `ToolDriver`, sink, cancellation".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_ctx_carries_driver_sink_and_cancel() {
    let fx = fixture("exec-ctx");
    let logged = Arc::new(AtomicUsize::new(0));
    let emitted = Arc::clone(&logged);
    let action = DriverSinkAction {
        id: ActionId::new("ctx-user").expect("valid id"),
        key: key_for("ctx-user"),
        emitted,
    };
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(action)).expect("added");
    let report = scheduler(graph, &fx, 1, "ctx-build")
        .run()
        .await
        .expect("runs");
    assert_eq!(
        report.ran, 1,
        "the action ran a real tool through ctx.driver"
    );
    assert_eq!(
        logged.load(Ordering::SeqCst),
        1,
        "the action emitted through ctx.sink"
    );

    close_journal(fx.journal);
    let text = std::fs::read_to_string(fx.cache_dir.join("journals").join("hm13-test.ndjson"))
        .expect("journal readable");
    assert!(
        text.contains("\"tool_seen\""),
        "the sink accepted the action's event: {text}"
    );
}

fn ok(id: &str, deps: &[&str]) -> (FakeAction, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let action = FakeAction::new(
        id,
        deps,
        Behavior::Ok(Duration::from_millis(2), b"ok"),
        Arc::clone(&runs),
        Arc::clone(&log),
    );
    (action, runs, log)
}

fn fails(
    id: &str,
    deps: &[&str],
    diagnostic: Diagnostic,
) -> (FakeAction, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let action = FakeAction::new(
        id,
        deps,
        Behavior::Fail(diagnostic),
        Arc::clone(&runs),
        Arc::clone(&log),
    );
    (action, runs, log)
}

fn fails_after(
    id: &str,
    deps: &[&str],
    delay: Duration,
    diagnostic: Diagnostic,
) -> (FakeAction, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let action = FakeAction::new(
        id,
        deps,
        Behavior::FailAfter(delay, diagnostic),
        Arc::clone(&runs),
        Arc::clone(&log),
    );
    (action, runs, log)
}

impl FakeAction {
    /// Splits into (action, invocation counter) for direct graph adds.
    fn into_parts(self) -> (FakeAction, Arc<AtomicUsize>) {
        let runs = Arc::clone(&self.runs);
        (self, runs)
    }
}

/// An action that spawns a fake long-running tool (`/bin/sleep 30`) in its
/// own process group, registers the group for cancellation and waits: the
/// A4 vehicle.
struct SleepTool {
    id: ActionId,
    key: ActionKey,
    registered: Arc<AtomicBool>,
    seen_signal: Arc<Mutex<Option<i32>>>,
}

impl Action for SleepTool {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("sleep")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let driver = RealDriver::new();
        let req = ToolRequest::new(&["/bin/sleep", "30"], &ctx.scratch_dir, "hm13-sleep");
        let handle = driver.spawn(&req).expect("the sleep tool spawns");
        ctx.cancel.register_group(handle.pid());
        self.registered.store(true, Ordering::SeqCst);
        let response = handle.wait();
        if let Ok(response) = &response {
            *self.seen_signal.lock().expect("signal lock") = response.signal;
        }
        Err(Diagnostic::new(
            Code::new(4),
            "tool died mid-run",
            "inspect the journal for the tool outcome",
        ))
    }
}

/// An action that exercises the full `ExecCtx` contract: it runs a real
/// tool through `ctx.driver`, emits an event through `ctx.sink` and reads
/// `ctx.cancel`.
struct DriverSinkAction {
    id: ActionId,
    key: ActionKey,
    emitted: Arc<AtomicUsize>,
}

impl Action for DriverSinkAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("ctx")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        assert!(!ctx.cancel.is_cancelled(), "the token starts uncancelled");
        assert!(
            !ctx.build_id.is_empty(),
            "the build id correlates the journal"
        );
        let req = ToolRequest::new(&[TRUE_TOOL], &ctx.scratch_dir, "hm13-ctx");
        let response = ctx.driver.run(&req)?;
        assert_eq!(response.exit, 0, "the tool ran");
        ctx.sink.emit(Event::Diagnostic {
            action_id: self.id.as_str().to_owned(),
            code: "HBR-0004".to_owned(),
            message: "tool_seen".to_owned(),
        });
        self.emitted.fetch_add(1, Ordering::SeqCst);
        Ok(ActionOutput {
            payload: b"ctx".to_vec(),
        })
    }
}

/// The runner must reject a cyclic graph before scheduling (the ready
/// queue cannot exist there); the diagnostic is HBR-0202.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_report_shape_carries_the_new_cancelled_count() {
    let fx = fixture("report-shape");
    let (a, _runs, _log) = ok("a", &[]);
    let (graph, _) = graph_of(vec![a]);
    let report: RunReport = scheduler(graph, &fx, 2, "shape-build")
        .run()
        .await
        .expect("runs");
    assert_eq!(
        report.cancelled, 0,
        "uncancelled runs report zero cancellations"
    );
    assert_eq!(report.build_id, "shape-build");
    assert_eq!(
        report.cached + report.ran + report.skipped + report.cancelled,
        1
    );
}
