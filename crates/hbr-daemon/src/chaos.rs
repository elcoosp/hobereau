//! The HM-119 fault injection for the daemon nouns (milestones/HM-119.md
//! scope: "clock jump, watcher overflow, daemon kill"): the seeded
//! schedules that fire the faults through the real seams — the
//! [`crate::watch::Watcher`] debounce windows under
//! [`crate::watch::FakeClock`] clock
//! jumps (the Clock seam HM-57 introduced), overflow signals through the
//! watcher's ingest path (the never-stale contract), and a daemon
//! session killed mid-flight through the real unix socket (the client
//! observes a typed error and a fresh serve reconnects).
//!
//! The invariants the schedules prove: a clock jump never delays a
//! relevant invalidation past its debounce window, an overflow always
//! subsumes the changes it may have swallowed (full rescan — never a
//! stale build), and a killed daemon is a typed [`DaemonError`], never a
//! panic, with transparent reconnect.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::error::DaemonError;
use crate::server::{DaemonConfig, serve};
use crate::watch::{FakeClock, RawEvent, RawEventKind, SourceEvent, Watcher, default_ignore};

/// A daemon-side fault (HM-119 scope: the watcher and clock faults; the
/// daemon kill is [`kill_daemon_mid_session`]'s own scenario).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchFault {
    /// The monotonic clock jumps forward mid-debounce: pending windows
    /// whose debounce elapsed must emit, never wait for real time.
    ClockJump {
        /// How far the clock jumps, in milliseconds.
        jump_ms: u64,
    },
    /// The kernel dropped events (`IN_Q_OVERFLOW`): the watcher must
    /// force a full rescan — every change the dropped events may have
    /// carried is covered.
    WatcherOverflow,
}

/// The seeded PRNG (xorshift64\*): the daemon does not depend on
/// `hbr-graph` (its sim module is the graph crate's), so the same
/// deterministic generator lives here — the seed is the schedule on both
/// sides of the row.
fn next_random(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// Derives `count` faults from `seed`, each pinned to a step in
/// `0..steps`.
///
/// # Panics
///
/// Only on the two `try_from` conversions, which cannot fail: the
/// modulus bounds the step value and `usize` holds `u64` on every
/// supported platform.
#[must_use]
pub fn seeded_watch_schedule(seed: u64, count: usize, steps: usize) -> Vec<(usize, WatchFault)> {
    let mut state = seed.max(1);
    let mut schedule = Vec::with_capacity(count);
    for _ in 0..count {
        let step =
            usize::try_from(next_random(&mut state) % u64::try_from(steps.max(1)).expect("small"))
                .expect("usize on any supported platform")
                .min(steps.saturating_sub(1));
        let roll = next_random(&mut state);
        let fault = if roll.is_multiple_of(2) {
            WatchFault::ClockJump {
                jump_ms: next_random(&mut state) % 64 + 16,
            }
        } else {
            WatchFault::WatcherOverflow
        };
        schedule.push((step, fault));
    }
    schedule
}

/// The evidence of one chaos watch run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchChaosReport {
    /// The steps the schedule ran.
    pub steps: usize,
    /// The faults that fired.
    pub faults_fired: usize,
    /// The scripted content changes.
    pub changes_scripted: usize,
    /// The invalidations the watcher emitted (a token invalidation
    /// coalesces every pending change of its file — the trailing
    /// debounce's contract — so this can be smaller than the change
    /// count).
    pub invalidations: usize,
    /// How many of those were full rescans (overflow or flood).
    pub full_rescans: usize,
    /// Files whose changes never surfaced in any invalidation (the
    /// never-stale contract: zero — one token invalidation covers every
    /// pending change of its file).
    pub missed_changes: usize,
}

/// Runs the seeded fault schedule against the real [`Watcher`] and a
/// [`FakeClock`]: every step either scripts a content change (ingested
/// through the real debounce path), fires a scheduled fault (clock jump
/// or overflow), or both. After every step the ready invalidation is
/// drained; at the end a long jump flushes the remaining windows. A
/// change counts as covered when its token invalidates or a full rescan
/// subsumes it.
///
/// # Errors
///
/// Propagates nothing today (the watcher path is total); the signature
/// keeps [`DaemonError`] so callers can treat it like any watch run.
///
/// # Panics
///
/// Only on the harness-setup filesystem operations under the run's
/// temporary directory (the fixture tree must be creatable), which
/// cannot fail on a writable temp dir.
pub fn run_chaos_watch(seed: u64, steps: usize) -> Result<WatchChaosReport, DaemonError> {
    let dir = std::env::temp_dir().join(format!(
        "hbr-daemon-chaos-watch-{}-{}",
        std::process::id(),
        seed
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the chaos watch temp dir is created");
    let files = ["m0.o", "m1.o", "m2.o", "m3.o"];
    for file in files {
        std::fs::write(dir.join(file), format!("seed:{file}")).expect("the file is written");
    }

    // The real watcher under a scripted clock: the debounce is 10 ms, so
    // every scheduled jump (>= 16 ms) forces the window to elapse.
    let debounce = Duration::from_millis(10);
    let mut watcher = Watcher::new(debounce, 64, default_ignore());
    let mut clock = FakeClock::pinned(Instant::now());

    let schedule = seeded_watch_schedule(seed, steps.max(1) / 3 + 1, steps);
    let fault_steps: BTreeMap<usize, WatchFault> = schedule.iter().copied().collect();

    let mut state = seed.max(1);
    // The coverage bookkeeping is per FILE: one token invalidation
    // covers every pending change of its file (the trailing debounce
    // coalesces), and a full rescan covers every file.
    let mut awaiting: BTreeSet<String> = BTreeSet::new();
    let mut faults_fired = 0usize;
    let mut changes_scripted = 0usize;
    let mut invalidations = 0usize;
    let mut full_rescans = 0usize;

    let drain_due = |watcher: &mut Watcher,
                     clock: &FakeClock,
                     invalidations: &mut usize,
                     full_rescans: &mut usize,
                     awaiting: &mut BTreeSet<String>| {
        while let Some(invalidation) = watcher.due(clock.current()) {
            *invalidations += 1;
            if invalidation.full_rescan {
                *full_rescans += 1;
                awaiting.clear();
            } else {
                for token in &invalidation.tokens {
                    awaiting.remove(token);
                }
            }
        }
    };

    for step in 0..steps {
        // The scheduled fault fires first (the change may follow within
        // the same step — the fault's effect must not swallow it).
        if let Some(fault) = fault_steps.get(&step) {
            faults_fired += 1;
            match fault {
                WatchFault::ClockJump { jump_ms } => {
                    clock.advance(Duration::from_millis(*jump_ms));
                }
                WatchFault::WatcherOverflow => {
                    watcher.ingest(SourceEvent::Overflow, clock.current());
                }
            }
        }
        // A scripted change (two of three steps): the content actually
        // changes on disk and the event rides the real ingest path.
        let roll = next_random(&mut state) % 3;
        if roll != 0 {
            let index = usize::try_from(next_random(&mut state) % 4).expect("bounded");
            let file = files[index];
            let bytes = format!("{file}:v{step}");
            std::fs::write(dir.join(file), &bytes).expect("the change lands");
            watcher.ingest(
                SourceEvent::Event(RawEvent {
                    relative: file.to_owned(),
                    kind: RawEventKind::Modify,
                }),
                clock.current(),
            );
            awaiting.insert(file.to_owned());
            changes_scripted += 1;
        }
        drain_due(
            &mut watcher,
            &clock,
            &mut invalidations,
            &mut full_rescans,
            &mut awaiting,
        );
    }
    // The flush: a long jump elapses every open debounce window.
    clock.advance(Duration::from_secs(1));
    drain_due(
        &mut watcher,
        &clock,
        &mut invalidations,
        &mut full_rescans,
        &mut awaiting,
    );

    let missed_changes = awaiting.len();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(WatchChaosReport {
        steps,
        faults_fired,
        changes_scripted,
        invalidations,
        full_rescans,
        missed_changes,
    })
}

/// The evidence of one daemon-kill chaos run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillChaosReport {
    /// The client observed a typed error (never a panic) after the kill.
    pub typed_error: bool,
    /// A fresh serve answered the reconnect.
    pub reconnected: bool,
}

/// The daemon-kill fault: a real serve loop over a real unix socket is
/// stopped mid-session (the `stop` frame the operator sends; the socket
/// goes away with it), the client's next request observes the typed
/// [`DaemonError`], and a fresh serve answers the reconnect — the
/// transparent-restart contract the auto-spawn path implements.
///
/// # Errors
///
/// [`DaemonError`] when the setup itself fails (the serve loop never
/// came up, the healthy round trip failed); the kill's *expected* error
/// is captured as evidence, not propagated.
///
/// # Panics
///
/// Only on the harness-setup filesystem operations under the kill run's
/// temporary directory (the fixture tree must be creatable), which
/// cannot fail on a writable temp dir.
pub fn kill_daemon_mid_session() -> Result<KillChaosReport, DaemonError> {
    let dir = std::env::temp_dir().join(format!("hbr-daemon-chaos-kill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the kill chaos temp dir is created");
    let env = crate::DaemonEnv::default();

    // The healthy session: a real serve loop over a real socket.
    let socket_dir = dir.join("daemon-1");
    let config = DaemonConfig {
        socket_dir: socket_dir.clone(),
        idle: Duration::from_secs(60),
        protocol_version: crate::PROTO_VERSION,
        memory_cap_bytes: 64 * 1024 * 1024,
    };
    let server = std::thread::spawn({
        let env = env.clone();
        let config = config.clone();
        move || serve(env, &config)
    });
    let socket_path = socket_dir.join("daemon.sock");
    if !wait_until_accepting(&socket_path, Duration::from_secs(10)) {
        return Err(DaemonError::Unavailable {
            detail: String::from("the chaos daemon never started"),
        });
    }
    crate::client::status(&socket_path, &socket_dir, &env).map_err(|error| {
        DaemonError::Unavailable {
            detail: format!("the healthy round trip failed: {error}"),
        }
    })?;

    // The kill: the operator's stop frame ends the serve loop; the
    // socket goes away with the daemon.
    crate::client::stop(&socket_path, &socket_dir, &env).map_err(|error| {
        DaemonError::Unavailable {
            detail: format!("the stop frame failed: {error}"),
        }
    })?;
    let _ = server.join();

    // The next request observes the typed error — never a panic.
    let typed_error = crate::client::status(&socket_path, &socket_dir, &env).is_err();

    // The transparent restart: a fresh serve answers the reconnect.
    let socket_dir = dir.join("daemon-2");
    let config = DaemonConfig {
        socket_dir: socket_dir.clone(),
        idle: Duration::from_secs(60),
        protocol_version: crate::PROTO_VERSION,
        memory_cap_bytes: 64 * 1024 * 1024,
    };
    let server = std::thread::spawn({
        let env = env.clone();
        let config = config.clone();
        move || serve(env, &config)
    });
    let socket_path = socket_dir.join("daemon.sock");
    if !wait_until_accepting(&socket_path, Duration::from_secs(10)) {
        return Err(DaemonError::Unavailable {
            detail: String::from("the restarted daemon never started"),
        });
    }
    let reconnected = crate::client::status(&socket_path, &socket_dir, &env).is_ok();
    let _ = crate::client::stop(&socket_path, &socket_dir, &env);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(KillChaosReport {
        typed_error,
        reconnected,
    })
}

/// Waits until a unix socket accepts a connection (bind can land before
/// listen, so the socket file existing is not enough), or `timeout` passes.
fn wait_until_accepting(socket: &std::path::Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if std::os::unix::net::UnixStream::connect(socket).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}
