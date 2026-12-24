//! HM-57 acceptance pins (T2). Each pin is quoted verbatim in a comment
//! above the test that encodes it (ROADMAP section C.5 / ARCHITECTURE
//! testing tiers). The watcher core is driven by the fake event source
//! (A1/A2/A3) and the real `notify` inotify source (the Linux integration
//! test); A4 lives in `hm57_watch_loop.rs` with the fake build runner.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use hbr_daemon::state::StateMap;
#[cfg(target_os = "linux")]
use hbr_daemon::watch::{Clock, NotifySource, RealClock};
use hbr_daemon::watch::{
    EventSource, FakeClock, FakeEventSource, RawEvent, RawEventKind, SourceEvent, Watcher,
    default_ignore,
};
use hbr_fs::Digest;

/// A scratch repo with a tracked `hobereau.toml` whose digest the pins
/// re-stat through the real `hbr_fs::StatCache`.
fn scratch_repo(content: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("hobereau.toml"), content).expect("config");
    dir
}

/// The digest of `hobereau.toml` under `root`, computed directly from the
/// bytes (the oracle the `StatCache` must agree with after a revalidation).
fn config_digest(root: &std::path::Path) -> String {
    let bytes = std::fs::read(root.join("hobereau.toml")).expect("read");
    Digest::of_bytes(&bytes).to_hex()
}

/// A watcher with a short debounce and the default ignore set, paired with
/// a fake clock pinned to `start`.
fn fake_watcher(debounce_ms: u64) -> (Watcher, FakeClock) {
    let clock = FakeClock::pinned(Instant::now());
    let watcher = Watcher::new(Duration::from_millis(debounce_ms), 64, default_ignore());
    (watcher, clock)
}

/// Builds a `SourceEvent::Event` for `relative` and `kind`.
fn ev(relative: &str, kind: RawEventKind) -> SourceEvent {
    SourceEvent::Event(RawEvent {
        relative: relative.to_owned(),
        kind,
    })
}

// === A1 ===

/// **A1** "A watcher overflow or dropped-event signal triggers a full stat
/// revalidation, never a stale build (fake event source)."
///
/// The watcher is fed an overflow from a fake source. The emitted
/// invalidation forces a full rescan; applying it re-runs
/// `RepoState::revalidate` through the real `StatCache`, so a file changed
/// between events (no per-token signal) is caught — the next build could
/// never serve the stale digest.
#[test]
fn a1_overflow_forces_full_revalidation_never_stale() {
    let dir = scratch_repo("build.jobs = 2\n");
    let root = dir.path().to_path_buf();
    let mut map = StateMap::new(1024 * 1024);
    // Warm: the state pins the on-disk digest.
    let before = {
        let state = map.entry(&root).expect("warm");
        state
            .manifests
            .get("hobereau.toml")
            .expect("tracked")
            .clone()
    };
    assert_eq!(before, config_digest(&root), "the warm digest matches disk");
    // A change happens between events with NO per-token signal (dropped).
    std::fs::write(root.join("hobereau.toml"), "build.jobs = 99\n").expect("change");
    assert_ne!(
        config_digest(&root),
        before,
        "the on-disk digest actually changed"
    );
    // The fake source signals overflow (the kernel dropped the event).
    let mut source = FakeEventSource::new();
    source.push_overflow();
    let (mut watcher, clock) = fake_watcher(50);
    let t0 = clock.current();
    let unit = source
        .poll(Duration::ZERO)
        .expect("poll")
        .expect("overflow present");
    let outcome = watcher.ingest(unit, t0);
    assert_eq!(
        outcome,
        hbr_daemon::watch::IngestOutcome::OverflowReady,
        "overflow is marked ready immediately"
    );
    // Overflow emits immediately (never held behind the debounce window).
    let inv = watcher.due(t0).expect("overflow emits immediately");
    assert!(inv.full_rescan, "the overflow forces a full rescan");
    assert!(
        inv.tokens.is_empty(),
        "a full rescan carries no per-token work"
    );
    // Apply: a full rescan re-validates every tracked file through the real
    // StatCache — the changed digest is caught, never the stale one.
    {
        let state = map.entry(&root).expect("entry");
        inv.apply(state).expect("apply revalidates");
    }
    let state = map.entry(&root).expect("entry re-read");
    assert_eq!(
        state.manifests.get("hobereau.toml").expect("tracked"),
        &config_digest(&root),
        "the revalidation caught the change — never a stale build"
    );
    assert_ne!(
        state.manifests.get("hobereau.toml").expect("tracked"),
        &before,
        "the stale digest is gone"
    );
}

// === A2 ===

/// **A2** "Editor atomic-save patterns (write temp, rename over) produce
/// exactly one invalidation for the target token."
///
/// The fake source feeds the atomic-save pair: a modify on the temp file
/// `foo.swift.tmp` (ignored by `default_ignore`) then a rename over the
/// target `foo.swift`. The watcher emits exactly ONE invalidation naming
/// only `foo.swift`.
#[test]
fn a2_atomic_save_produces_one_invalidation_for_target() {
    let (mut watcher, clock) = fake_watcher(50);
    let t0 = clock.current();
    // The write-temp half: ignored (editor temp).
    watcher.ingest(ev("src/foo.swift.tmp", RawEventKind::Modify), t0);
    assert!(
        !watcher.is_pending(),
        "the temp event is ignored, no window opens"
    );
    // The rename-over half: the target token.
    watcher.ingest(ev("src/foo.swift", RawEventKind::Rename), t0);
    // No invalidation is due within the debounce window.
    assert!(watcher.due(t0).is_none(), "the window is still open");
    // Advance past the debounce; exactly one invalidation emerges.
    let mut after = clock;
    after.advance(Duration::from_millis(51));
    let inv = watcher.due(after.current()).expect("the window settled");
    assert!(!inv.full_rescan);
    assert_eq!(
        inv.tokens,
        BTreeSet::from(["src/foo.swift".to_owned()]),
        "exactly one invalidation names the target token"
    );
    // A second due() drains nothing — exactly one, not two.
    assert!(
        watcher.due(after.current()).is_none(),
        "no second invalidation"
    );
}

// === A3 ===

/// **A3** "A burst of events is coalesced into one rebuild trigger within
/// the debounce window."
///
/// The fake source feeds a burst of ten events for ten distinct files
/// within the debounce window. The watcher emits exactly ONE invalidation
/// carrying all ten tokens (one rebuild trigger, not ten).
#[test]
fn a3_burst_coalesces_into_one_rebuild_trigger() {
    let (mut watcher, clock) = fake_watcher(50);
    let t0 = clock.current();
    let mut expected = BTreeSet::new();
    for i in 0..10 {
        let path = format!("src/file{i}.swift");
        expected.insert(path.clone());
        watcher.ingest(ev(&path, RawEventKind::Modify), t0);
    }
    // Within the window: nothing emits (the burst is accumulating).
    assert!(
        watcher.due(t0).is_none(),
        "the burst stays coalesced within the window"
    );
    // Advance past the debounce: ONE invalidation carries every token.
    let mut after = clock;
    after.advance(Duration::from_millis(51));
    let inv = watcher.due(after.current()).expect("the burst settled");
    assert!(!inv.full_rescan, "a normal burst is not a flood rescan");
    assert_eq!(inv.tokens, expected, "one trigger carries the whole burst");
    assert!(
        watcher.due(after.current()).is_none(),
        "exactly one rebuild trigger, not one per event"
    );
}

/// A flood past the threshold collapses into a single full rescan (the
/// branch-switch case named in the milestone scope).
#[test]
fn flood_past_threshold_collapses_to_full_rescan() {
    let clock = FakeClock::pinned(Instant::now());
    let mut watcher = Watcher::new(Duration::from_millis(50), 4, default_ignore());
    let t0 = clock.current();
    for i in 0..8 {
        let path = format!("src/f{i}.swift");
        watcher.ingest(ev(&path, RawEventKind::Modify), t0);
    }
    let inv = watcher
        .due(t0)
        .expect("the flood emits immediately as a rescan");
    assert!(inv.full_rescan, "the flood collapses into a full rescan");
    assert!(inv.tokens.is_empty(), "the rescan subsumes per-token work");
}

// === Real notify (inotify) integration on Linux (T2) ===

/// The production [`NotifySource`] really installs an inotify watch and
/// surfaces a real event when a file changes. This is the real noun the
/// fake stands in for (the milestone's "fake event source" is the test
/// double, not the production path). Linux `inotify` is T2 (macOS `FSEvents`
/// is T3, gated to CI).
#[cfg(target_os = "linux")]
#[test]
fn notify_source_surfaces_real_inotify_event() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("watched.txt"), "v1\n").expect("seed");
    let mut source = NotifySource::new(&root).expect("the watcher starts");
    // A real change: the inotify fd receives a modify event.
    std::fs::write(root.join("watched.txt"), "v2\n").expect("change");
    // Drain up to ~2s for the kernel to deliver (inotify is async).
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut seen: Option<String> = None;
    while Instant::now() < deadline {
        if let Ok(Some(unit)) = source.poll(Duration::from_millis(50)) {
            match unit {
                SourceEvent::Event(ev) => {
                    seen = Some(ev.relative);
                    break;
                }
                SourceEvent::Overflow => {
                    // An overflow on a tiny single-file watch is a kernel
                    // hiccup; retry rather than fail (the unit is real).
                    // The while loop iterates and polls again.
                }
            }
        }
    }
    let seen = seen.expect("the real inotify watch delivered an event");
    assert!(
        seen.contains("watched.txt"),
        "the real event names the changed file: {seen}"
    );
}

/// A watcher built over a `NotifySource` and a real clock coalesces a
/// real burst into one invalidation (the real-source analogue of A3; the
/// Linux inotify backend, like the pin above).
#[cfg(target_os = "linux")]
#[test]
fn notify_source_plus_watcher_coalesces_real_burst() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    for i in 0..3 {
        std::fs::write(root.join(format!("f{i}.txt")), "0\n").expect("seed");
    }
    let mut source = NotifySource::new(&root).expect("watcher starts");
    let mut watcher = Watcher::default();
    let clock = RealClock;
    // A real burst: rewrite three files in quick succession.
    for i in 0..3 {
        std::fs::write(root.join(format!("f{i}.txt")), format!("burst{i}")).expect("burst");
    }
    // Drain events for up to ~1s, ingesting each into the watcher.
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if let Ok(Some(unit)) = source.poll(Duration::from_millis(20)) {
            watcher.ingest(unit, clock.now());
        } else if watcher.is_pending() {
            // Quiet long enough for the debounce window to settle.
            if let Some(inv) = watcher.due(clock.now()) {
                assert!(!inv.full_rescan, "a 3-file burst is not a flood");
                assert!(
                    inv.tokens.iter().any(|t| t.contains("f0.txt")
                        || t.contains("f1.txt")
                        || t.contains("f2.txt")),
                    "the coalesced invalidation names a changed file: {inv:?}"
                );
                return;
            }
        }
    }
    panic!("the real watcher never settled an invalidation");
}
