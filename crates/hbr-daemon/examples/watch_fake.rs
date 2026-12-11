//! The HM-57 runnable demo (`examples/watch_fake.rs`): the watch loop
//! over a fake event source and a fake build runner — the milestone names
//! fakes on Linux. One relevant change arrives during an in-flight build;
//! the loop cancels it and restarts (A4); the restarted build settles
//! clean. The demo prints the restart/cancel counts and the final outcome
//! and exits 0.
//!
//! The production path (`build --watch`) swaps the fakes for the real
//! `NotifySource` (inotify) and the real `SubprocessBuildRunner`; this
//! demo exercises the same `WatchLoop` capability with deterministic
//! scripted inputs so it runs in milliseconds anywhere.
//!
//! Run with `cargo run -p hbr-daemon --example watch_fake`.

use std::path::PathBuf;
use std::time::Duration;

use hbr_daemon::watch::{
    BuildOutcome, FakeBuildRunner, FakeBuildStep, FakeEventSource, RawEventKind, WatchLoop,
    Watcher, default_ignore,
};

fn main() {
    // The build script: build #1 stays in-flight until cancelled; build #2
    // (the restart) completes immediately.
    let runner = FakeBuildRunner::new(vec![
        FakeBuildStep { completes: false },
        FakeBuildStep { completes: true },
    ]);
    let (starts, cancels) = runner.counters();
    // One relevant change arrives during build #1 (a source file edits).
    let mut source = FakeEventSource::new();
    source.push_event("src/App.swift", RawEventKind::Modify);
    // A short debounce so the demo settles in tens of milliseconds.
    let watcher = Watcher::new(Duration::from_millis(10), 64, default_ignore());
    let root = PathBuf::from("/repo");
    let mut watch = WatchLoop::new(Box::new(source), watcher, Box::new(runner), root);
    let outcome = watch.run(2).expect("the watch loop runs");
    println!("watch loop settled");
    println!("  starts:       {}", starts.get());
    println!("  cancels:      {}", cancels.get());
    println!("  restarts:     {}", outcome.restarts);
    println!("  cancellations: {}", outcome.cancellations);
    match outcome.final_outcome {
        BuildOutcome::Completed(exit) => println!("  final:        completed (exit {exit})"),
        BuildOutcome::Cancelled => println!("  final:        cancelled"),
    }
    assert_eq!(starts.get(), 2, "the in-flight build was restarted");
    assert_eq!(cancels.get(), 1, "the in-flight build was cancelled once");
    assert_eq!(
        outcome.final_outcome,
        BuildOutcome::Completed(0),
        "the restarted build settled clean"
    );
    println!("demo ok");
}
