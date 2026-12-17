//! Runnable demo of the HM-104 capability (uses fakes on Linux): the
//! example records a small synthetic build journal into a temp cache —
//! two parallel lanes, a cache hit with recorded cost, a grouped
//! diagnostic, a linker fallback — then folds and renders it through
//! the same dashboard surfaces the binary uses: the plain line mode
//! (the non-TTY fallback, A2) and an 80x24 `TestBackend` snapshot (the
//! A1 rendering, printed as text so the demo is TTY-free).
//!
//! Run it with: `cargo run -p hbr-tui --example tui_replay`

use std::time::Duration;

use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};
use hbr_tui::{DashboardModel, render_plain};

fn main() {
    let cache_dir = std::env::temp_dir().join("hbr-tui-example");
    let build_id = BuildId::parse("tui-replay-demo").expect("build id");
    {
        // The fake build: the journal writer is the real seam the
        // scheduler feeds; the example plays its producer. The stamps
        // are the writer's own (observational wall clock).
        let journal = Journal::open(&cache_dir, &build_id).expect("journal opens");
        journal.emit(Event::BuildStart);
        journal.emit(Event::Phase {
            phase: "compile".to_owned(),
        });
        journal.emit(Event::ActionStart {
            action_id: "swift/main".to_owned(),
            domain: "swiftc".to_owned(),
            key: "hbr:v1:swiftc:demo-main".to_owned(),
            deps: Vec::new(),
        });
        journal.emit(Event::ActionStart {
            action_id: "clang/util".to_owned(),
            domain: "clang".to_owned(),
            key: "hbr:v1:clang:demo-util".to_owned(),
            deps: Vec::new(),
        });
        journal.emit(Event::CacheHit {
            action_id: "clang/util".to_owned(),
            key: "hbr:v1:clang:demo-util".to_owned(),
            tier: CacheTier::Local,
            cost_ms: Some(300),
        });
        journal.emit(Event::ActionEnd {
            action_id: "swift/main".to_owned(),
            domain: "swiftc".to_owned(),
            key: "hbr:v1:swiftc:demo-main".to_owned(),
            dur_ms: 120,
        });
        journal.emit(Event::ActionStart {
            action_id: "swift/app".to_owned(),
            domain: "swiftc".to_owned(),
            key: "hbr:v1:swiftc:demo-app".to_owned(),
            deps: vec!["swift/main".to_owned(), "clang/util".to_owned()],
        });
        journal.emit(Event::Diagnostic {
            action_id: "swift/app".to_owned(),
            code: "HBR-0204".to_owned(),
            message: "module cache path mismatch between incremental runs".to_owned(),
        });
        journal.emit(Event::ActionEnd {
            action_id: "swift/app".to_owned(),
            domain: "swiftc".to_owned(),
            key: "hbr:v1:swiftc:demo-app".to_owned(),
            dur_ms: 180,
        });
        journal.emit(Event::Fallback {
            action_id: "link/app".to_owned(),
            backend: "ld64".to_owned(),
            reason: "peregrine rejected -interposable".to_owned(),
        });
        journal.emit(Event::ActionStart {
            action_id: "link/app".to_owned(),
            domain: "ld".to_owned(),
            key: "hbr:v1:ld:demo-app".to_owned(),
            deps: vec!["swift/app".to_owned()],
        });
        journal.emit(Event::ActionEnd {
            action_id: "link/app".to_owned(),
            domain: "ld".to_owned(),
            key: "hbr:v1:ld:demo-app".to_owned(),
            dur_ms: 95,
        });
        journal.emit(Event::BuildEnd { ok: true });
        journal.close().expect("journal closes");
    }

    // The dashboard half: fold the recorded journal, render the plain
    // fallback and a TestBackend snapshot, and show the proportional
    // replay budgets (A4) at 10x.
    let entries = hbr_events::JournalReader::read_all(
        &cache_dir.join("journals").join("tui-replay-demo.ndjson"),
    )
    .expect("the recorded journal reads");
    let mut model = DashboardModel::new(build_id.clone());
    model.apply_all(&entries);

    println!("=== --progress plain (the A2 non-TTY fallback) ===");
    print!("{}", render_plain(&model));

    println!();
    println!("=== the A1 dashboard rendering on an 80x24 TestBackend ===");
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut session = hbr_tui::Session::new(backend, build_id.clone()).expect("session opens");
    session.feed_model(&model).expect("draws");
    println!("{}", session.snapshot());

    println!("=== the A4 replay budgets at 10x speed ===");
    let delays = hbr_tui::replay_delays(&entries, 10.0).expect("speed is valid");
    let total: Duration = delays.iter().sum();
    println!(
        "{} entries replay in {total:?} at 10x (the recorded span is {}ms)",
        entries.len(),
        entries.last().map_or(0, |entry| entry.ts_ms),
    );
}
