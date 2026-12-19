//! HM-104 acceptance pins (milestones/HM-104.md), each quoted verbatim in
//! a comment above the test that encodes it (ARCHITECTURE testing-tiers
//! convention), plus one test per scope bullet that has no pin: the
//! grouped-diagnostic navigation, the retry-failed and quit keybindings,
//! the `--progress json|ninja` modes and the daemon attach refusal.
//!
//! Every render is deterministic: the dashboard folds the event model
//! (hbr-events, the real journal seam) and draws on ratatui's `TestBackend`,
//! so no test needs a TTY.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, Entry, Event, Journal, JournalReader};
use hbr_exec::RealDriver;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CancelToken, CasCache,
    ExecCtx, Scheduler,
};
use hbr_tui::{
    DashboardModel, INTERRUPTED_EXIT_CODE, ProgressMode, Session, SessionHooks, SessionVerdict,
    attach_status, choose_mode, parse_progress_mode, render_json, render_ninja, render_plain,
    replay_delays, replay_entries,
};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn fixture_journal() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hm104_recorded.ndjson")
}

fn recorded_entries() -> Vec<Entry> {
    JournalReader::read_all(&fixture_journal()).expect("the recorded journal reads")
}

fn entry(ts_ms: u64, event: Event) -> Entry {
    Entry::at(
        ts_ms,
        BuildId::parse("hm104-demo").expect("build id"),
        event,
    )
}

fn full_model() -> DashboardModel {
    let mut model = DashboardModel::new(BuildId::parse("hm104-demo").expect("build id"));
    model.apply_all(&recorded_entries());
    model
}

fn key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

/// Renders `model` on a `TestBackend` of the given size through the
/// session's draw path and returns the snapshot text (per-line
/// trailing-space-trimmed).
fn render_snapshot(model: &DashboardModel, width: u16, height: u16) -> String {
    let mut session = Session::new(
        TestBackend::new(width, height),
        BuildId::parse("hm104-demo").expect("id"),
    )
    .expect("session opens");
    session.feed_model(model).expect("draws");
    session.snapshot()
}

fn golden(name: &str, text: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(name);
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("golden dir creatable");
        }
        std::fs::write(&path, text).expect("golden dir writable");
    } else {
        let stored = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("the {name} golden exists; refresh with HBR_UPDATE_GOLDENS=1: {error}")
        });
        assert_eq!(text, stored, "the {name} golden must be stable");
    }
}

// HM-104 A1: "The TUI renders deterministic snapshots from a recorded
// journal (TestBackend goldens at 80x24 and 120x40)."
#[test]
fn a1_testbackend_goldens_at_80x24_and_120x40_from_a_recorded_journal() {
    let model = full_model();

    // The snapshots come from the RECORDED journal: the fixture file is
    // read through the real `JournalReader` seam, folded and rendered.
    let small = render_snapshot(&model, 80, 24);
    let large = render_snapshot(&model, 120, 40);

    // Deterministic: re-rendering the same journal folds to the same bytes.
    assert_eq!(
        small,
        render_snapshot(&model, 80, 24),
        "80x24 render is deterministic"
    );
    assert_eq!(
        large,
        render_snapshot(&model, 120, 40),
        "120x40 render is deterministic"
    );
    assert_ne!(small, large, "the two sizes render distinct snapshots");

    golden("hm104_tui_80x24_v1.txt", &small);
    golden("hm104_tui_120x40_v1.txt", &large);

    // The dashboard carries the recorded build's substance: lanes, cache
    // stats, grouped diagnostics, the fallback note.
    assert!(
        small.contains("hm104-demo"),
        "the build id is on screen: {small}"
    );
    assert!(
        small.contains("lane 2"),
        "the dependent action sits on lane 2: {small}"
    );
    assert!(
        small.contains("HBR-0204"),
        "diagnostics render grouped: {small}"
    );
    assert!(
        large.contains("saved 300ms"),
        "cache savings render: {large}"
    );
}

// HM-104 A2: "Non-TTY output falls back to plain line mode without escape
// sequences."
#[test]
fn a2_non_tty_output_falls_back_to_plain_line_mode_without_escape_sequences() {
    // `auto` resolves by the TTY answer: no TTY -> plain, TTY -> the full
    // ratatui dashboard.
    assert_eq!(
        choose_mode(ProgressMode::Auto, false),
        ProgressMode::Plain,
        "A2: non-TTY falls back to plain"
    );
    assert_eq!(
        choose_mode(ProgressMode::Auto, true),
        ProgressMode::Tui,
        "a TTY keeps the dashboard"
    );
    assert_eq!(
        choose_mode(ProgressMode::Plain, true),
        ProgressMode::Plain,
        "an explicit mode wins"
    );

    let text = render_plain(&full_model());
    assert!(
        !text.bytes().any(|byte| byte == 0x1b),
        "A2: plain mode carries no escape sequences: {text}"
    );
    assert!(
        text.contains("hm104-demo"),
        "the plain lines carry the build identity: {text}"
    );
    assert!(
        text.contains("[cached]"),
        "cache hits are visible in plain mode: {text}"
    );
    golden("hm104_plain_v1.txt", &text);

    // The plain mode is what the argv surface accepts and resolves.
    assert_eq!(parse_progress_mode("plain"), Ok(ProgressMode::Plain));
    assert_eq!(parse_progress_mode("auto"), Ok(ProgressMode::Auto));
    assert!(
        parse_progress_mode("fancy").is_err(),
        "unknown modes are refused, never dropped"
    );
}

// HM-104 A3: "The cancel key cancels the build through the scheduler
// cancellation path and exits with the documented interrupted code."
//
// The test drives the REAL scheduler (hbr-graph's production `Scheduler`
// over a live `ActionGraph` and `CancelToken`) and cancels it from the
// dashboard's cancel key through the session's cancel hook.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a3_cancel_key_cancels_the_build_through_the_scheduler_cancellation_path() {
    struct SlowAction {
        id: ActionId,
        key: ActionKey,
        runs: Arc<AtomicUsize>,
        saw_cancel: Arc<AtomicBool>,
    }

    impl Action for SlowAction {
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
            &[]
        }
        fn cost_hint(&self) -> u64 {
            0
        }
        fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if ctx.cancel.is_cancelled() {
                    self.saw_cancel.store(true, Ordering::SeqCst);
                    return Err(Diagnostic::new(
                        Code::new(4),
                        "cancelled mid-run",
                        "the cancel key stopped the build",
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(ActionOutput {
                payload: Vec::new(),
            })
        }
    }

    let cache_dir = std::env::temp_dir().join(format!("hbr-tui-hm104-a3-{}", std::process::id()));
    std::fs::create_dir_all(&cache_dir).expect("scratch dir is creatable");
    let cas = Arc::new(CasStore::open(&cache_dir).expect("store opens"));
    let cache = Arc::new(CasCache::new(
        cas,
        ActionCache::open(&cache_dir).expect("action cache opens"),
    )) as Arc<dyn CacheProvider>;
    let journal = Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("hm104-cancel").expect("id"))
            .expect("journal opens"),
    );

    let action_key = {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("hm104-test-toolchain")
            .sdk_fingerprint("hm104-test-sdk")
            .arg(ArgToken::lit("fake"))
            .arg(ArgToken::lit("@repo/slow"))
            .build();
        ActionKey::of(&preimage)
    };
    let action = SlowAction {
        id: ActionId::new("slow").expect("valid id"),
        key: action_key,
        runs: Arc::new(AtomicUsize::new(0)),
        saw_cancel: Arc::new(AtomicBool::new(false)),
    };
    let mut graph = ActionGraph::new();
    graph.add(Arc::new(action)).expect("added");

    let cancel = CancelToken::new();
    let sched = Scheduler::new(
        Arc::new(graph),
        cache,
        Arc::clone(&journal),
        2,
        BuildId::parse("hm104-cancel").expect("id"),
        &cache_dir,
    )
    .with_cancel(cancel.clone())
    .with_driver(Arc::new(RealDriver::new()));
    let handle = tokio::spawn(sched.run());

    // The dashboard session: the cancel key hits the session's hook, the
    // hook is wired to the scheduler's real `CancelToken`.
    let mut session = Session::new(
        TestBackend::new(80, 24),
        BuildId::parse("hm104-cancel").expect("id"),
    )
    .expect("session opens");
    let cancelled_flag = Arc::new(AtomicBool::new(false));
    let cancelled_for_hook = Arc::clone(&cancelled_flag);
    let mut hooks = SessionHooks {
        cancel_build: &mut move || {
            cancelled_for_hook.store(true, Ordering::SeqCst);
            // The fake action registers no process group, so the sweep's
            // outcome carries no signals; the token flag is what the
            // scheduler observes.
            let _ = cancel.cancel();
        },
        retry_failed: &mut || {},
    };
    let feed: Vec<Entry> = vec![
        entry(0, Event::BuildStart),
        entry(
            1,
            Event::Phase {
                phase: "compile".to_owned(),
            },
        ),
    ];
    // The keys iterator sleeps before yielding `c`, so the scheduler task
    // is live (its action mid-run) when the cancel key arrives.
    let keys = {
        std::thread::sleep(Duration::from_millis(100));
        vec![key('c')]
    };
    let verdict = session
        .run(&mut feed.into_iter(), &mut keys.into_iter(), &mut hooks)
        .expect("session runs");

    assert_eq!(
        verdict,
        SessionVerdict::Cancelled,
        "A3: the cancel key ends the session"
    );
    let report = handle
        .await
        .expect("scheduler task joins")
        .expect("run completes");
    assert!(
        report.cancelled >= 1,
        "A3: the build was cancelled THROUGH the scheduler path (report: {report:?})"
    );
    assert!(!report.is_success(), "a cancelled build is not a success");
    assert!(
        cancelled_flag.load(Ordering::SeqCst),
        "the session hook fired"
    );

    // The documented interrupted code (A.11: "130 interrupted").
    assert_eq!(
        INTERRUPTED_EXIT_CODE, 130,
        "the documented interrupted exit code"
    );
}

// HM-104 A4: "Replay mode reproduces recorded timing proportionally."
#[test]
fn a4_replay_mode_reproduces_recorded_timing_proportionally() {
    // T1 half: the budgets are the recorded gaps scaled by the speed,
    // exactly.
    let mini = vec![
        entry(0, Event::BuildStart),
        entry(
            100,
            Event::Phase {
                phase: "compile".to_owned(),
            },
        ),
        entry(250, Event::BuildEnd { ok: true }),
    ];
    let delays = replay_delays(&mini, 10.0).expect("speed is valid");
    assert_eq!(
        delays,
        vec![
            Duration::ZERO,
            Duration::from_millis(10),
            Duration::from_millis(15)
        ],
        "A4: each budget is the recorded gap divided by the speed"
    );
    assert!(replay_delays(&mini, 0.0).is_err(), "speed must be positive");
    assert!(
        replay_delays(&mini, -1.0).is_err(),
        "speed must be positive"
    );

    // T2 half: a real replay preserves the ORDER and the PROPORTIONS of
    // the recorded timing: the 1x replay sleeps at least the recorded
    // span, the 100x replay a small fraction of it, and both consume
    // every entry in journal order.
    let entries = recorded_entries();
    let span_ms = entries.last().expect("entries").ts_ms - entries.first().expect("entries").ts_ms;

    let replay_at = |speed: f64| -> (Duration, Vec<String>) {
        let seen: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let start = Instant::now();
        replay_entries(
            &entries,
            speed,
            &mut |delay: Duration| std::thread::sleep(delay),
            &mut |event: &Event| {
                seen.lock()
                    .expect("seen lock")
                    .push(event.kind().to_owned());
            },
        )
        .expect("the replay consumes the journal");
        (start.elapsed(), seen.into_inner().expect("seen lock"))
    };
    let (at_1x, order_1x) = replay_at(1.0);
    let (at_100x, order_100x) = replay_at(100.0);

    let recorded_order: Vec<String> = entries
        .iter()
        .map(|entry| entry.event.kind().to_owned())
        .collect();
    assert_eq!(
        order_1x, recorded_order,
        "A4: the 1x replay preserves the recorded order"
    );
    assert_eq!(
        order_100x, recorded_order,
        "A4: the 100x replay preserves the recorded order"
    );
    assert!(
        at_1x >= Duration::from_millis(span_ms.saturating_sub(20)),
        "A4: the 1x replay spends at least the recorded span (took {at_1x:?} for {span_ms}ms)"
    );
    assert!(
        at_100x <= Duration::from_millis(150),
        "A4: the 100x replay is proportionally fast (took {at_100x:?})"
    );
    assert!(
        at_1x.as_millis() > at_100x.as_millis() * 3,
        "A4: the wall time scales with the speed (1x: {at_1x:?}, 100x: {at_100x:?})"
    );
}

// Scope: the grouped diagnostics are navigable (j/k moves the group
// selection and the render follows it).
#[test]
fn grouped_diagnostics_are_navigable() {
    let mut model = DashboardModel::new(BuildId::parse("hm104-demo").expect("build id"));
    let entries = vec![
        entry(0, Event::BuildStart),
        entry(
            5,
            Event::Diagnostic {
                action_id: "a1".to_owned(),
                code: "HBR-0204".to_owned(),
                message: "first group".to_owned(),
            },
        ),
        entry(
            6,
            Event::Diagnostic {
                action_id: "a2".to_owned(),
                code: "HBR-0213".to_owned(),
                message: "second group".to_owned(),
            },
        ),
    ];
    model.apply_all(&entries);
    let mut session = Session::new(
        TestBackend::new(80, 24),
        BuildId::parse("hm104-demo").expect("id"),
    )
    .expect("session opens");
    session.feed_model(&model).expect("draws");
    let no_hooks = &mut SessionHooks {
        cancel_build: &mut || {},
        retry_failed: &mut || {},
    };

    assert_eq!(session.selection(), 0, "the first group is selected");
    session.on_key(key('j'), no_hooks);
    assert_eq!(session.selection(), 1, "j moves down the groups");
    let after_down = session.snapshot();
    assert!(
        after_down.contains("second group"),
        "the render follows the selection: {after_down}"
    );
    session.on_key(key('j'), no_hooks);
    assert_eq!(
        session.selection(),
        1,
        "the selection clamps at the last group"
    );
    session.on_key(key('k'), no_hooks);
    assert_eq!(session.selection(), 0, "k moves back up");
}

// Scope: keybindings — cancel and retry-failed (plus quit).
#[test]
fn cancel_retry_and_quit_keybindings_fire_their_hooks() {
    let mut session = Session::new(
        TestBackend::new(80, 24),
        BuildId::parse("hm104-demo").expect("id"),
    )
    .expect("session opens");
    session.feed_model(&full_model()).expect("draws");
    let cancelled = Arc::new(AtomicBool::new(false));
    let retried = Arc::new(AtomicBool::new(false));
    {
        let cancelled_for_hook = Arc::clone(&cancelled);
        let retried_for_hook = Arc::clone(&retried);
        let hooks = &mut SessionHooks {
            cancel_build: &mut move || cancelled_for_hook.store(true, Ordering::SeqCst),
            retry_failed: &mut move || retried_for_hook.store(true, Ordering::SeqCst),
        };
        session.on_key(key('r'), hooks);
        session.on_key(key('c'), hooks);
    }
    assert!(
        retried.load(Ordering::SeqCst),
        "retry-failed fires its hook"
    );
    assert!(cancelled.load(Ordering::SeqCst), "cancel fires its hook");
    assert_eq!(
        session.verdict(),
        SessionVerdict::Cancelled,
        "cancel ends the session"
    );

    let mut session = Session::new(
        TestBackend::new(80, 24),
        BuildId::parse("hm104-demo").expect("id"),
    )
    .expect("session opens");
    let hooks = &mut SessionHooks {
        cancel_build: &mut || {},
        retry_failed: &mut || {},
    };
    session.on_key(key('q'), hooks);
    assert_eq!(
        session.verdict(),
        SessionVerdict::Quit,
        "quit ends the session"
    );
}

// Scope: --progress json — one schema-versioned JSON object for the
// dashboard state, parseable and escape-free.
#[test]
fn json_progress_mode_emits_a_schema_versioned_object() {
    let text = render_json(&full_model());
    assert!(
        !text.bytes().any(|byte| byte == 0x1b),
        "json mode carries no escape sequences: {text}"
    );
    let value: serde_json::Value =
        serde_json::from_str(&text).expect("json mode emits one JSON object");
    assert_eq!(
        value.get("schema").and_then(serde_json::Value::as_str),
        Some("hbr-tui-progress-v1"),
        "the progress object is schema-versioned: {value}"
    );
    assert_eq!(
        value.get("build_id").and_then(serde_json::Value::as_str),
        Some("hm104-demo"),
        "the build identity is in the object: {value}"
    );
    let actions = value.get("actions").expect("an actions summary");
    assert_eq!(
        actions.get("cached").and_then(serde_json::Value::as_u64),
        Some(1),
        "the recorded build cached one action: {value}"
    );
}

// Scope: --progress ninja — the [k/n] line format.
#[test]
fn ninja_progress_mode_emits_k_of_n_lines() {
    let text = render_ninja(&full_model());
    assert!(
        !text.bytes().any(|byte| byte == 0x1b),
        "ninja mode carries no escape sequences: {text}"
    );
    let first = text.lines().next().expect("at least one line");
    assert!(
        first.starts_with('[') && first.contains(']'),
        "ninja mode renders [k/n] progress: {first}"
    );
    assert!(
        text.contains("[5/5]"),
        "the recorded build totals five actions: {text}"
    );
}

// Scope: tui --attach daemon — a real connect attempt against the
// daemon's client seam; with no daemon listening the refusal is typed
// (HBR-2303) and names the socket.
#[test]
fn attach_refuses_with_a_typed_diagnostic_when_no_daemon_listens() {
    let socket_dir =
        std::env::temp_dir().join(format!("hbr-tui-hm104-attach-{}", std::process::id()));
    std::fs::create_dir_all(&socket_dir).expect("socket dir creatable");
    let env = hbr_daemon::DaemonEnv::from_map(&std::collections::BTreeMap::new());
    let error = attach_status(&socket_dir, &env).expect_err("no daemon listens there");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-2303",
        "the attach refusal is typed: {diagnostic:?}"
    );
    assert!(
        diagnostic.message().contains("attach"),
        "the message names the attach failure: {diagnostic:?}"
    );
}

// T1: the dashboard model folds the event model deterministically —
// lanes from the dependency edges, cache stats from the tier events.
#[test]
fn model_folds_lanes_cache_and_diagnostics_deterministically() {
    let model = full_model();
    // Lanes: a1/a2/a4/a5 have no deps (lane 1); a3 depends on a1+a2 (lane 2).
    assert_eq!(model.lane_of("a1"), Some(1), "no-dep actions sit on lane 1");
    assert_eq!(
        model.lane_of("a3"),
        Some(2),
        "a dependent action sits one lane below its deps"
    );
    // Cache stats: one local hit (cost 300ms), one remote miss.
    assert_eq!(
        model.cache_summary(),
        "local 1 hit / 0 miss (saved 300ms); remote 0 hit / 1 miss"
    );
    // Totals: five known actions, one cached, zero failed.
    assert_eq!(model.totals(), (5, 1, 0), "(total, cached, failed)");
    // Determinism: a second fold of the same journal yields the same state.
    let again = full_model();
    assert_eq!(
        model.state_key(),
        again.state_key(),
        "the fold is deterministic"
    );
}
