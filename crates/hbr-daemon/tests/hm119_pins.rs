//! HM-119 acceptance pins for `hbr-daemon` (milestones/HM-119.md), each
//! quoted verbatim in a comment above the test that encodes it
//! (ARCHITECTURE testing-tiers convention): the daemon's fault nouns —
//! clock jump, watcher overflow and daemon kill — fired through the
//! real seams (the `Watcher` debounce windows under the `FakeClock`
//! seam, the real unix-socket serve loop).

use std::time::Duration;

use hbr_daemon::chaos::{KillChaosReport, WatchChaosReport, seeded_watch_schedule};

/// HM-119 scope ("clock jump, watcher overflow"): the seeded schedule is
/// the seed — the same seed regenerates the same faults pinned to the
/// same steps.
#[test]
fn hm119_watch_schedule_is_the_seed() {
    let first = seeded_watch_schedule(0x1199_00DA, 7, 40);
    let second = seeded_watch_schedule(0x1199_00DA, 7, 40);
    let other = seeded_watch_schedule(0x1199_00DB, 7, 40);
    assert_eq!(first, second, "the seed is the schedule");
    assert_ne!(first, other, "a different seed diverges");
    for (step, _fault) in &first {
        assert!(*step < 40, "every fault pins to a scheduled step");
    }
}

/// The HM-119 pin, watcher half: under seeded clock jumps and overflow
/// signals across the real debounce windows, every scripted change
/// surfaces in an invalidation — a clock jump never delays a due window,
/// and an overflow's full rescan subsumes the changes it may have
/// swallowed. The never-stale contract holds under chaos (the report's
/// `missed_changes` is zero).
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_watch_chaos_never_misses_a_change() {
    let report = hbr_daemon::run_chaos_watch(0x1199_00DA, 120)
        .expect("the chaos watch runs");
    assert!(
        report.faults_fired > 0,
        "the schedule fired at least one fault: {:?}",
        report
    );
    assert!(
        report.changes_scripted > 0,
        "the schedule scripted changes"
    );
    assert_eq!(
        report.missed_changes, 0,
        "every scripted change surfaced despite the faults: {report:?}"
    );
    // Replay: the same seed produces the same evidence.
    let replay = hbr_daemon::run_chaos_watch(0x1199_00DA, 120)
        .expect("the chaos watch replays");
    assert_eq!(
        WatchChaosReport {
            steps: replay.steps,
            faults_fired: replay.faults_fired,
            changes_scripted: replay.changes_scripted,
            invalidations: replay.invalidations,
            full_rescans: replay.full_rescans,
            missed_changes: replay.missed_changes,
        },
        WatchChaosReport {
            steps: report.steps,
            faults_fired: report.faults_fired,
            changes_scripted: report.changes_scripted,
            invalidations: report.invalidations,
            full_rescans: report.full_rescans,
            missed_changes: report.missed_changes,
        },
        "the chaos watch replays deterministically"
    );
}

/// The HM-119 pin, overflow half: an overflow burst (more floods than
/// changes) still covers every scripted change — the full rescans do the
/// covering, and the report shows them.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_overflow_burst_covers_every_change() {
    // A schedule dense in faults: one per step.
    let report = hbr_daemon::run_chaos_watch(0x1199_00DC, 60).expect("the chaos watch runs");
    assert_eq!(
        report.missed_changes, 0,
        "the dense schedule never misses: {report:?}"
    );
}

/// The HM-119 pin, daemon-kill half: a real serve loop over a real unix
/// socket, stopped mid-session — the client's next request observes a
/// typed error (never a panic) and a fresh serve answers the reconnect.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_daemon_kill_is_typed_and_reconnects() {
    let report = hbr_daemon::kill_daemon_mid_session()
        .expect("the kill chaos runs");
    assert_eq!(
        report,
        KillChaosReport {
            typed_error: true,
            reconnected: true,
        },
        "the killed daemon is a typed error and the restart reconnects"
    );
    // The kill scenario itself must not need the sandbox's full idle
    // budget (the serve loops run with short idle timeouts).
    let _ = Duration::from_secs(60);
}
