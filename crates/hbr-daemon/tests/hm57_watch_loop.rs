//! HM-57 slice b: the A4 acceptance pin and the watch-loop capability.
//! The pin is quoted verbatim in a comment above the test that encodes it
//! (ROADMAP section C.5 / ARCHITECTURE testing tiers).

use std::path::PathBuf;
use std::time::Duration;

use hbr_daemon::watch::{
    BuildOutcome, FakeBuildRunner, FakeBuildStep, FakeEventSource, RawEventKind, WatchLoop,
    Watcher, default_ignore,
};

/// **A4** "--watch cancels an in-flight build when a relevant file changes
/// and restarts."
///
/// The watch loop drives a fake build runner whose first build stays
/// in-flight (cancellable) and whose second completes. A fake event source
/// feeds one relevant change (`src/foo.swift`). The loop must cancel the
/// in-flight build and restart it: the runner records one cancel and two
/// starts, and the final build settles completed.
#[test]
fn a4_watch_cancels_in_flight_build_and_restarts() {
    // The build script: build #1 stays in-flight until cancelled; build #2
    // (the restart) completes immediately.
    let runner = FakeBuildRunner::new(vec![
        FakeBuildStep { completes: false },
        FakeBuildStep { completes: true },
    ]);
    let (starts, cancels) = runner.counters();
    // One relevant change arrives during build #1.
    let mut source = FakeEventSource::new();
    source.push_event("src/foo.swift", RawEventKind::Modify);
    // A short debounce so the test settles in tens of milliseconds.
    let watcher = Watcher::new(Duration::from_millis(10), 64, default_ignore());
    let root = PathBuf::from("/repo");
    let mut watch = WatchLoop::new(Box::new(source), watcher, Box::new(runner), root);
    let outcome = watch.run(2).expect("the watch loop runs");
    assert_eq!(
        starts.get(),
        2,
        "the in-flight build was restarted (2 starts)"
    );
    assert_eq!(cancels.get(), 1, "the in-flight build was cancelled once");
    assert_eq!(outcome.restarts, 1, "one restart is recorded");
    assert_eq!(outcome.cancellations, 1, "one cancellation is recorded");
    assert_eq!(
        outcome.final_outcome,
        BuildOutcome::Completed(0),
        "the restarted build settled completed"
    );
}

/// A watch loop whose build settles with no change ends after the first
/// build (no restart). The negative case: a quiet repo never cancels.
#[test]
fn watch_loop_without_change_settles_without_restart() {
    let runner = FakeBuildRunner::new(vec![FakeBuildStep { completes: true }]);
    let (starts, cancels) = runner.counters();
    let source = FakeEventSource::new();
    let watcher = Watcher::new(Duration::from_millis(10), 64, default_ignore());
    let root = PathBuf::from("/repo");
    let mut watch = WatchLoop::new(Box::new(source), watcher, Box::new(runner), root);
    let outcome = watch.run(2).expect("the watch loop runs");
    assert_eq!(starts.get(), 1, "no restart: one start");
    assert_eq!(cancels.get(), 0, "no change: no cancel");
    assert_eq!(outcome.restarts, 0);
    assert_eq!(outcome.final_outcome, BuildOutcome::Completed(0));
}

/// An overflow during the build cancels and restarts exactly like a
/// per-token change (A1's contract carried into the watch loop: an
/// overflow forces a full-rescan rebuild, never a stale build).
#[test]
fn watch_loop_overflow_cancels_and_restarts() {
    let runner = FakeBuildRunner::new(vec![
        FakeBuildStep { completes: false },
        FakeBuildStep { completes: true },
    ]);
    let (starts, cancels) = runner.counters();
    let mut source = FakeEventSource::new();
    source.push_overflow();
    let watcher = Watcher::new(Duration::from_millis(10), 64, default_ignore());
    let root = PathBuf::from("/repo");
    let mut watch = WatchLoop::new(Box::new(source), watcher, Box::new(runner), root);
    let outcome = watch.run(2).expect("the watch loop runs");
    assert_eq!(starts.get(), 2, "the overflow restarted the build");
    assert_eq!(
        cancels.get(),
        1,
        "the in-flight build was cancelled on overflow"
    );
    assert_eq!(outcome.restarts, 1);
    assert_eq!(outcome.final_outcome, BuildOutcome::Completed(0));
}
