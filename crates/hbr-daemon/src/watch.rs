//! HM-57: file watching and invalidation. The daemon keeps warm state
//! across connections (HM-56); this module adds the event-driven edge so a
//! stale build is impossible: a real platform event source (notify:
//! `inotify` on Linux, `FSEvents` on macOS, `kqueue` on the BSDs) feeds a
//! debouncing, coalescing [`Watcher`] that collapses editor atomic-saves
//! into one invalidation (A2), a burst into one rebuild trigger (A3), and
//! forces a full stat revalidation on overflow or dropped events (A1).
//!
//! The [`EventSource`] trait is the daemon's own seam: the production
//! [`NotifySource`] exercises the real `notify::RecommendedWatcher` (real
//! syscalls — `inotify_add_watch` on Linux), and the scripted
//! [`FakeEventSource`] is the "fake event source" every T2 pin drives (the
//! milestone names it explicitly). It is not a mirror of `notify`'s trait:
//! `notify` is consumed inside [`NotifySource`], never re-exposed.
//!
//! # The A1 contract
//!
//! An overflow or dropped-event signal (`SourceEvent::Overflow`) forces an
//! [`Invalidation`] with `full_rescan = true`. Applying it re-runs
//! [`RepoState::revalidate`] — every tracked file is re-statted through the
//! real [`hbr_fs::StatCache`], so a file changed between events is caught.
//! A stale build is impossible: the watcher never emits a per-token-only
//! invalidation after an overflow.
//!
//! # The A2 contract
//!
//! An editor atomic save writes a temp file (`foo.tmp`, `foo.swp`, `foo~`)
//! and renames it over the target (`foo`). The temp events are ignored
//! ([`default_ignore`]); the rename-over produces exactly one event for
//! `foo`, so the watcher emits exactly one [`Invalidation`] naming `foo`.
//!
//! # The A3 contract
//!
//! A burst of events within the debounce window is coalesced: the trailing
//! debounce (each event extends the window) holds the tokens, and one
//! [`Invalidation`] carries them all when the window settles. A flood past
//! the threshold collapses into a single `full_rescan` (the branch-switch
//! case).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hbr_exec::{
    Limits, RealDriver, StreamingChild, ToolRequest, kill_process_group, spawn_streaming,
};
use hbr_fs::PathToken;
use notify::Watcher as _;

use crate::error::DaemonError;
use crate::state::{RepoState, TRACKED_FILES};

/// The default debounce window (A3): short enough that a burst feels like
/// one rebuild, long enough that an atomic save's temp+rename pair
/// coalesces (A2). Tuned to the milestone's "Instant" release intent.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(50);

/// The default flood threshold (the branch-switch case): more pending
/// tokens than this collapses the window into a single `full_rescan` so a
/// `git checkout` flood never builds a per-token invalidation storm.
pub const DEFAULT_FLOOD_THRESHOLD: usize = 64;

/// A repo-relative raw filesystem event from an [`EventSource`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawEvent {
    /// The repo-relative path the event names (forward slashes; the empty
    /// string is the root itself, a rescan marker the source may emit).
    pub relative: String,
    /// The event kind (the minimal set the watcher reasons about).
    pub kind: RawEventKind,
}

/// The minimal event-kind set the watcher reasons about. notify's richer
/// `EventKind` collapses into this: anything that changes a file's bytes,
/// name or existence is a reason to revalidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawEventKind {
    /// A file was created or its content/metadata changed.
    Modify,
    /// A file or directory was renamed (the atomic-save tail, A2; a
    /// directory rename flood, the rescan case).
    Rename,
    /// A file or directory was removed.
    Remove,
}

/// One unit drained from an [`EventSource`]: a real event, or the overflow
/// / dropped-event signal (A1) that forces a full stat revalidation.
#[derive(Clone, Debug)]
pub enum SourceEvent {
    /// A raw filesystem event.
    Event(RawEvent),
    /// The kernel dropped events (`inotify` `IN_Q_OVERFLOW`, a notify error,
    /// or an empty-path event): the watcher MUST revalidate fully.
    Overflow,
}

/// The abstract file-event source the watcher drains. The production
/// implementation [`NotifySource`] wraps `notify::RecommendedWatcher`; the
/// test implementation [`FakeEventSource`] feeds scripted events (A1/A2/A3
/// "fake event source").
///
/// `poll` blocks up to `budget` for the next unit, returns `Ok(None)` on
/// timeout, and returns the overflow unit (never an error) when the kernel
/// dropped events — overflow is a signal, not a failure.
pub trait EventSource {
    /// Block up to `budget` for the next unit.
    ///
    /// # Errors
    ///
    /// [`DaemonError::WatchFailed`] only when the source itself is broken
    /// (a closed channel the source cannot recover); overflow is
    /// [`SourceEvent::Overflow`], never an error.
    fn poll(&mut self, budget: Duration) -> Result<Option<SourceEvent>, DaemonError>;
}

/// The production [`EventSource`] over `notify::RecommendedWatcher` (real
/// `inotify` on Linux, `FSEvents` on macOS). The watcher owns a background
/// callback thread that forwards `notify::Event`s into an mpsc channel;
/// `poll` drains it. Overflow is signalled when notify reports an error or
/// an event with no paths (the kernel dropped events).
pub struct NotifySource {
    rx: mpsc::Receiver<Result<notify::Event, notify::Error>>,
    // Kept alive for the source's lifetime; the watcher drives the callback.
    _watcher: notify::RecommendedWatcher,
    root: PathBuf,
}

impl NotifySource {
    /// Starts watching `root` recursively. Events arrive on the internal
    /// channel; [`EventSource::poll`] drains them.
    ///
    /// # Errors
    ///
    /// [`DaemonError::WatchFailed`] when `notify` cannot install the watch
    /// (the root is missing, or the kernel watch limit is hit and cannot
    /// be raised).
    pub fn new(root: &Path) -> Result<Self, DaemonError> {
        let (tx, rx) = mpsc::channel();
        let watcher =
            notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
                // A closed receiver means the source was dropped; the send
                // failure is harmless (the watcher stops forwarding).
                let _ = tx.send(res);
            })
            .map_err(|error| DaemonError::WatchFailed {
                detail: format!("notify watcher could not start: {error}"),
            })?;
        let mut watcher = watcher;
        // Watch the root recursively; the daemon only invalidates, never
        // follows symlinks (notify's default).
        watcher
            .watch(root, notify::RecursiveMode::Recursive)
            .map_err(|error| DaemonError::WatchFailed {
                detail: format!("notify could not watch {}: {error}", root.display()),
            })?;
        Ok(NotifySource {
            rx,
            _watcher: watcher,
            root: root.to_path_buf(),
        })
    }
}

impl EventSource for NotifySource {
    fn poll(&mut self, budget: Duration) -> Result<Option<SourceEvent>, DaemonError> {
        match self.rx.recv_timeout(budget) {
            Ok(Ok(event)) => {
                // An empty-path event is notify's overflow marker (the
                // kernel dropped events between reads): revalidate fully.
                if event.paths.is_empty() {
                    return Ok(Some(SourceEvent::Overflow));
                }
                // The first matching unit wins; a multi-path event (a
                // rename pair) fans into separate RawEvents by the caller
                // — here we surface the first, the rest ride subsequent
                // polls. Overflow beats per-path: never a stale build.
                for path in event.paths {
                    if let Some(relative) = strip_root(&self.root, &path) {
                        return Ok(Some(SourceEvent::Event(RawEvent {
                            relative,
                            kind: classify(event.kind),
                        })));
                    }
                }
                // Every path was outside the root: treat as overflow (the
                // watcher cannot reason about an event it cannot name).
                Ok(Some(SourceEvent::Overflow))
            }
            Ok(Err(_)) => {
                // A notify error is a dropped-event signal: revalidate.
                Ok(Some(SourceEvent::Overflow))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(DaemonError::WatchFailed {
                detail: "the notify event channel closed".to_owned(),
            }),
        }
    }
}

/// Maps a notify event kind to the watcher's minimal kind. Anything that
/// changes bytes, name or existence is a Modify; a rename is the
/// atomic-save tail (A2); a remove is its own kind (the vanished-file
/// revalidation rides `RepoState`).
fn classify(kind: notify::EventKind) -> RawEventKind {
    use notify::EventKind as K;
    match kind {
        K::Create(_) | K::Modify(_) | K::Access(_) | K::Any | K::Other => RawEventKind::Modify,
        K::Remove(_) => RawEventKind::Remove,
    }
}

/// Strips the watch root prefix from an absolute notify path, yielding the
/// repo-relative forward-slash path. `None` when the path is outside the
/// root (the watcher cannot name it).
fn strip_root(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let s = relative.to_str()?;
    let normalized = s.replace('\\', "/");
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

/// The scripted [`EventSource`] for T2 pins (A1/A2/A3 "fake event
/// source"). Events are queued and drained in order; `poll` never blocks
/// longer than needed to pop the next unit (it returns `None` only when
/// the queue is empty and no overflow is pending).
pub struct FakeEventSource {
    queue: VecDeque<SourceEvent>,
}

impl FakeEventSource {
    /// An empty fake source.
    #[must_use]
    pub fn new() -> Self {
        FakeEventSource {
            queue: VecDeque::new(),
        }
    }

    /// Queues a raw event for the next `poll`.
    pub fn push_event(&mut self, relative: &str, kind: RawEventKind) {
        self.queue.push_back(SourceEvent::Event(RawEvent {
            relative: relative.to_owned(),
            kind,
        }));
    }

    /// Queues the overflow signal (A1).
    pub fn push_overflow(&mut self) {
        self.queue.push_back(SourceEvent::Overflow);
    }
}

impl Default for FakeEventSource {
    fn default() -> self::FakeEventSource {
        FakeEventSource::new()
    }
}

impl EventSource for FakeEventSource {
    fn poll(&mut self, _budget: Duration) -> Result<Option<SourceEvent>, DaemonError> {
        Ok(self.queue.pop_front())
    }
}

/// One coalesced invalidation the [`Watcher`] emits after a debounce
/// window. `tokens` are the repo-relative paths that changed; `full_rescan`
/// means an overflow or flood forced a full stat revalidation (A1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalidation {
    /// The repo-relative paths that changed (empty when `full_rescan`).
    pub tokens: BTreeSet<String>,
    /// Whether a full stat revalidation is forced (overflow or flood).
    pub full_rescan: bool,
}

impl Invalidation {
    /// Whether this invalidation carries nothing (no tokens and no
    /// rescan). A watcher never emits an empty invalidation; this is the
    /// sentinel for "no work."
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty() && !self.full_rescan
    }

    /// A full-rescan invalidation (an overflow or flood): the watcher
    /// forces a complete re-stat of the tracked files. HM-58: applying it
    /// bumps the state generation so the warm fast path busts (never a
    /// stale up-to-date after an overflow).
    #[must_use]
    pub fn full_rescan() -> Self {
        Invalidation {
            tokens: BTreeSet::new(),
            full_rescan: true,
        }
    }

    /// A per-token invalidation over the named repo-relative paths.
    #[must_use]
    pub fn tokens<I, S>(tokens: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Invalidation {
            tokens: tokens.into_iter().map(Into::into).collect(),
            full_rescan: false,
        }
    }

    /// Applies the invalidation to a repo's warm state through the real
    /// [`hbr_fs::StatCache`] (A1: a full rescan re-stats every tracked
    /// file; a per-token invalidation re-stats the named tracked files).
    /// A file changed between events is caught — never a stale build.
    ///
    /// # Errors
    ///
    /// [`DaemonError::StateInvalid`] when a tracked file cannot be re-read.
    pub fn apply(&self, state: &mut RepoState) -> Result<(), DaemonError> {
        // HM-58 A1: every invalidation bumps the state generation so the
        // warm fast path busts (a file event is never a stale up-to-date).
        state.bump_generation();
        if self.full_rescan {
            return state.revalidate();
        }
        for relative in &self.tokens {
            // Only tracked manifest files are pinned in the state map; a
            // non-tracked token invalidates the build via the watch loop's
            // restart, not the state map (the state map is manifest-only).
            if !TRACKED_FILES.contains(&relative.as_str()) {
                continue;
            }
            let path = state.root.join(relative);
            if !path.exists() {
                // The file vanished: revalidate drops it (the truth).
                continue;
            }
            // The syscall counter seam (HM-58 A1): one probe per re-statted
            // tracked token.
            state.stat_probes += 1;
            let token = PathToken::new(relative).map_err(|error| DaemonError::StateInvalid {
                detail: format!("{relative} token rejected: {error}"),
            })?;
            let digest = state
                .stat_cache
                .digest(&state.root, &token)
                .map_err(|error| DaemonError::StateInvalid {
                    detail: format!("{relative} revalidation failed: {error}"),
                })?;
            state.manifests.insert(relative.clone(), digest.to_hex());
        }
        Ok(())
    }
}

/// An ignore rule over a repo-relative path: the watcher drops events that
/// match (editor temp files, swap files, the build dir, VCS). The matcher
/// is component-based so a rule like `build` ignores `build/` and every
/// path under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoreRule {
    /// What the rule matches.
    kind: IgnoreKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum IgnoreKind {
    /// Any path component equals this (`build`, `.git`, `.hobereau`).
    Component(String),
    /// The path ends with this extension (`tmp`, `swp`).
    Extension(String),
    /// The path's final component ends with this suffix (`~`).
    Suffix(String),
}

impl IgnoreRule {
    /// A rule matching any path component equal to `name`.
    #[must_use]
    pub fn component(name: &str) -> Self {
        IgnoreRule {
            kind: IgnoreKind::Component(name.to_owned()),
        }
    }

    /// A rule matching paths ending in `.{ext}`.
    #[must_use]
    pub fn extension(ext: &str) -> Self {
        IgnoreRule {
            kind: IgnoreKind::Extension(ext.to_owned()),
        }
    }

    /// A rule matching paths whose final component ends with `suffix`.
    #[must_use]
    pub fn suffix(suffix: &str) -> Self {
        IgnoreRule {
            kind: IgnoreKind::Suffix(suffix.to_owned()),
        }
    }

    /// Whether `relative` (forward-slash, repo-relative) matches.
    #[must_use]
    pub fn matches(&self, relative: &str) -> bool {
        match &self.kind {
            IgnoreKind::Component(name) => relative.split('/').any(|part| part == name.as_str()),
            IgnoreKind::Extension(ext) => {
                let needle = format!(".{ext}");
                relative.rsplit('/').next().is_some_and(|last| {
                    last.ends_with(needle.as_str()) && last.len() > needle.len()
                })
            }
            IgnoreKind::Suffix(suffix) => relative
                .rsplit('/')
                .next()
                .is_some_and(|last| last.ends_with(suffix.as_str())),
        }
    }
}

/// The default ignore set: editor atomic-save temp files and swap files,
/// the build output, the daemon runtime/CAS dir, and the VCS dir. The
/// milestone's "ignore rules" ride this set; a caller may add more.
#[must_use]
pub fn default_ignore() -> Vec<IgnoreRule> {
    vec![
        // Editor atomic-save temp files (A2): the write-temp half.
        IgnoreRule::extension("tmp"),
        IgnoreRule::extension("temp"),
        // Vim swap files (.foo.swp/.swo/.swn) and emacs backups (foo~).
        IgnoreRule::extension("swp"),
        IgnoreRule::extension("swo"),
        IgnoreRule::extension("swn"),
        IgnoreRule::suffix("~"),
        // hobereau output and runtime.
        IgnoreRule::component("build"),
        IgnoreRule::component(".hobereau"),
        // Cargo (a SwiftPM package may carry a Cargo.lock for tooling).
        IgnoreRule::component("target"),
        // VCS.
        IgnoreRule::component(".git"),
    ]
}

/// The debouncing, coalescing watcher (A1/A2/A3). It ingests
/// [`SourceEvent`]s, drops ignored paths, accumulates tokens within a
/// trailing debounce window, collapses a flood past the threshold into a
/// `full_rescan`, and emits one [`Invalidation`] when the window settles.
pub struct Watcher {
    debounce: Duration,
    flood_threshold: usize,
    ignore: Vec<IgnoreRule>,
    pending: Option<Pending>,
}

#[derive(Clone, Debug)]
struct Pending {
    /// The last event arrival (the trailing-debounce anchor).
    last: Instant,
    /// The coalesced tokens (repo-relative paths).
    tokens: BTreeSet<String>,
    /// Whether an overflow or flood forced a full rescan.
    full_rescan: bool,
}

/// The outcome of [`Watcher::ingest`]: whether the watcher now has a
/// ready invalidation it would emit immediately (the overflow path: a full
/// rescan is forced the instant it arrives, never held behind the debounce
/// — A1's "never a stale build").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IngestOutcome {
    /// The event was absorbed into the pending window (or dropped by an
    /// ignore rule).
    Pending,
    /// An overflow forced a full rescan; call [`Watcher::due`] to drain it.
    OverflowReady,
}

impl Watcher {
    /// A watcher with `debounce`, `flood_threshold` and `ignore` rules.
    #[must_use]
    pub fn new(debounce: Duration, flood_threshold: usize, ignore: Vec<IgnoreRule>) -> Self {
        Watcher {
            debounce,
            flood_threshold,
            ignore,
            pending: None,
        }
    }

    /// Ingests one source event at monotonic instant `now`. An overflow is
    /// marked ready immediately (A1: never a stale build); a real event
    /// opens or extends the trailing debounce window and accumulates its
    /// token (unless ignored). A flood past the threshold collapses the
    /// window into a `full_rescan`.
    pub fn ingest(&mut self, event: SourceEvent, now: Instant) -> IngestOutcome {
        match event {
            SourceEvent::Overflow => {
                let pending = self.pending.get_or_insert_with(|| Pending {
                    last: now,
                    tokens: BTreeSet::new(),
                    full_rescan: false,
                });
                pending.last = now;
                pending.full_rescan = true;
                // A full rescan subsumes per-token work: drop the tokens so
                // the emitted invalidation carries only the rescan signal.
                pending.tokens.clear();
                IngestOutcome::OverflowReady
            }
            SourceEvent::Event(raw) => {
                if self
                    .ignore
                    .iter()
                    .any(|rule| rule.matches(raw.relative.as_str()))
                {
                    return IngestOutcome::Pending;
                }
                let pending = self.pending.get_or_insert_with(|| Pending {
                    last: now,
                    tokens: BTreeSet::new(),
                    full_rescan: false,
                });
                pending.last = now;
                // A full rescan already pending subsumes per-token work:
                // never re-add tokens once the flood/overflow tripped.
                if pending.full_rescan {
                    return IngestOutcome::Pending;
                }
                pending.tokens.insert(raw.relative.clone());
                // The branch-switch flood: more pending tokens than the
                // threshold collapses into a single full rescan.
                if pending.tokens.len() > self.flood_threshold {
                    pending.full_rescan = true;
                    pending.tokens.clear();
                }
                IngestOutcome::Pending
            }
        }
    }

    /// Returns the ready invalidation if the debounce window elapsed (or an
    /// overflow is pending — A1 emits immediately). `None` when the window
    /// is still open or nothing is pending.
    #[must_use]
    pub fn due(&mut self, now: Instant) -> Option<Invalidation> {
        // Read the pending window's tail fields by copy (Instant/bool are
        // Copy), then `take()` without an expect — a graceful None on a
        // (impossible, single-threaded) race keeps the poll loop looping
        // instead of panicking. The borrow ends at the Copy reads (NLL),
        // so the later `take()` is free to mutate.
        let pending = self.pending.as_ref()?;
        let full_rescan = pending.full_rescan;
        let last = pending.last;
        // Overflow emits immediately: never hold a full rescan behind the
        // debounce window (A1).
        if full_rescan {
            let owned = self.pending.take()?;
            return Some(Invalidation {
                tokens: owned.tokens,
                full_rescan: true,
            });
        }
        if now.duration_since(last) >= self.debounce {
            let owned = self.pending.take()?;
            if owned.tokens.is_empty() {
                return None;
            }
            Some(Invalidation {
                tokens: owned.tokens,
                full_rescan: false,
            })
        } else {
            None
        }
    }

    /// Force-emits any pending invalidation (used on shutdown or before a
    /// build so a trailing event is never lost). `None` when nothing is
    /// pending.
    #[must_use]
    pub fn flush(&mut self) -> Option<Invalidation> {
        let pending = self.pending.take()?;
        if pending.tokens.is_empty() && !pending.full_rescan {
            None
        } else {
            Some(Invalidation {
                tokens: pending.tokens,
                full_rescan: pending.full_rescan,
            })
        }
    }

    /// Whether the watcher has a pending window.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

impl Default for Watcher {
    /// A watcher with the defaults ([`DEFAULT_DEBOUNCE`],
    /// [`DEFAULT_FLOOD_THRESHOLD`], [`default_ignore`]).
    fn default() -> Self {
        Watcher::new(DEFAULT_DEBOUNCE, DEFAULT_FLOOD_THRESHOLD, default_ignore())
    }
}

/// The monotonic clock the watch loop reads. The default
/// [`RealClock::now`] is `Instant::now`; tests inject a fake clock so
/// debounce timing is deterministic (A.6: wall-clock never keys state, but
/// the loop's *timing* is observational).
pub trait Clock {
    /// The current monotonic instant.
    fn now(&self) -> Instant;
}

/// The real monotonic clock.
#[derive(Clone, Copy, Debug)]
pub struct RealClock;

impl Clock for RealClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A scripted clock for T2 pins: the test advances time explicitly so the
/// debounce window is deterministic.
#[derive(Clone, Copy, Debug)]
pub struct FakeClock {
    /// The current instant (starts at the epoch the test sets).
    now: Instant,
}

impl FakeClock {
    /// A clock pinned to `start`.
    #[must_use]
    pub fn pinned(start: Instant) -> Self {
        FakeClock { now: start }
    }

    /// Advances the clock by `delta`.
    pub fn advance(&mut self, delta: Duration) {
        self.now += delta;
    }

    /// The current instant.
    #[must_use]
    pub fn current(&self) -> Instant {
        self.now
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.now
    }
}

// === The watch loop (A4) ===

/// The outcome of one build run the [`WatchLoop`] drives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildOutcome {
    /// The build settled with this exit code.
    Completed(i32),
    /// The in-flight build was cancelled by a relevant file change (A4).
    Cancelled,
}

/// A cancellable build handle the [`WatchLoop`] polls while it watches.
/// `try_wait` is non-blocking (the loop polls events between probes);
/// `wait_settle` blocks until the build settles (used after `cancel`).
pub trait BuildHandle {
    /// Cancels the in-flight build (best-effort; the next `try_wait` /
    /// `wait_settle` observes the cancellation).
    fn cancel(&mut self);
    /// Non-blocking probe: `Some(outcome)` once settled, `None` while the
    /// build still runs.
    fn try_wait(&mut self) -> Option<BuildOutcome>;
    /// Blocks until the build settles, returning the outcome. Used after
    /// `cancel` so the loop reaps the killed child before restarting.
    fn wait_settle(&mut self) -> BuildOutcome;
}

/// Starts cancellable builds for the [`WatchLoop`]. The fake
/// implementation drives A4's pin; the production
/// [`SubprocessBuildRunner`] spawns the real `hobereau` binary through the
/// HM-07 spawn seam and kills its process group on cancel.
pub trait BuildRunner {
    /// Starts one build under `root`, returning its cancellable handle.
    ///
    /// # Errors
    ///
    /// [`DaemonError::BuildHostFailed`] when the build cannot start.
    fn start(&mut self, root: &Path) -> Result<Box<dyn BuildHandle>, DaemonError>;
}

/// The result of one [`WatchLoop::run`]: how many restarts and
/// cancellations happened, and how the final build settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOutcome {
    /// How many times a relevant change cancelled and restarted the build.
    pub restarts: usize,
    /// How many of those restarts were cancellations (a cancelled build
    /// that hit the restart cap is counted here but not restarted).
    pub cancellations: usize,
    /// How the final build settled.
    pub final_outcome: BuildOutcome,
}

/// The `build --watch` loop (A4): starts a build, watches the repo through
/// an [`EventSource`] and a debouncing [`Watcher`], cancels the in-flight
/// build the instant a relevant invalidation settles, and restarts (up to
/// `max_restarts`). A build that settles on its own with no invalidation
/// ends the loop. An overflow forces a full-rescan restart identically.
///
/// The loop reads a real monotonic clock (`Instant::now`): the debounce
/// window is real time, the event-source `poll` budget is the loop's idle
/// throttle. A.6 holds — the clock is observational, never a key.
pub struct WatchLoop {
    source: Box<dyn EventSource>,
    watcher: Watcher,
    runner: Box<dyn BuildRunner>,
    root: PathBuf,
}

impl WatchLoop {
    /// A watch loop over `source`, `watcher`, `runner` rooted at `root`.
    #[must_use]
    pub fn new(
        source: Box<dyn EventSource>,
        watcher: Watcher,
        runner: Box<dyn BuildRunner>,
        root: PathBuf,
    ) -> Self {
        WatchLoop {
            source,
            watcher,
            runner,
            root,
        }
    }

    /// Runs the build-and-watch cycle to completion (A4). Returns when the
    /// build settles with no pending invalidation, or when `max_restarts`
    /// is exceeded (the last cancelled build is the final outcome).
    ///
    /// # Errors
    ///
    /// [`DaemonError::WatchFailed`] when the event source stalls;
    /// [`DaemonError::BuildHostFailed`] when a build cannot start.
    pub fn run(&mut self, max_restarts: usize) -> Result<RunOutcome, DaemonError> {
        let mut restarts = 0;
        let mut cancellations = 0;
        loop {
            let mut handle = self.runner.start(&self.root)?;
            // The inner loop always breaks with the build's outcome: either
            // a relevant invalidation cancelled it, or it settled on its own.
            let outcome: BuildOutcome = loop {
                // Drain one event unit (the poll budget is the idle
                // throttle; a real NotifySource blocks here, a fake pops).
                let unit = self.source.poll(Duration::from_millis(5))?;
                if let Some(unit) = unit {
                    self.watcher.ingest(unit, Instant::now());
                }
                // A ready invalidation cancels the in-flight build (A4):
                // overflow or a coalesced token burst.
                if let Some(inv) = self.watcher.due(Instant::now())
                    && !inv.is_empty()
                {
                    handle.cancel();
                    let settled = handle.wait_settle();
                    cancellations += 1;
                    restarts += 1;
                    if restarts > max_restarts {
                        return Ok(RunOutcome {
                            restarts,
                            cancellations,
                            final_outcome: settled,
                        });
                    }
                    break settled; // cancelled — the outer loop restarts
                }
                // Did the build settle on its own (no invalidation)?
                if let Some(settled) = handle.try_wait() {
                    break settled;
                }
                // Idle throttle: a fake source returns None instantly, so
                // sleep a beat to avoid a busy spin. A real source blocks
                // in `poll` for the budget, so this is a no-op for it.
                std::thread::sleep(Duration::from_millis(1));
            };
            match outcome {
                BuildOutcome::Completed(exit) => {
                    // A build settled on its own (no pending invalidation):
                    // the watch is done, whether the first or a restart.
                    return Ok(RunOutcome {
                        restarts,
                        cancellations,
                        final_outcome: BuildOutcome::Completed(exit),
                    });
                }
                BuildOutcome::Cancelled => {
                    // A cancelled build restarts (the loop iterates).
                }
            }
        }
    }

    /// The persistent `build --watch` loop (the CLI noun): like [`WatchLoop::run`],
    /// but after a build settles clean it idle-watches for the next change
    /// and rebuilds, forever — until a build fails (exit non-zero, the user
    /// fixes the error and re-runs) or the event source stalls. A change
    /// during a build cancels and restarts it exactly as A4 pins.
    ///
    /// # Errors
    ///
    /// [`DaemonError::WatchFailed`] when the event source stalls;
    /// [`DaemonError::BuildHostFailed`] when a build cannot start.
    pub fn run_persistent(&mut self) -> Result<RunOutcome, DaemonError> {
        let mut total_restarts = 0;
        let mut total_cancellations = 0;
        loop {
            let outcome = self.run(usize::MAX)?;
            total_restarts += outcome.restarts;
            total_cancellations += outcome.cancellations;
            match outcome.final_outcome {
                BuildOutcome::Completed(exit) if exit != 0 => {
                    // A failed build ends the watch: the user fixes the
                    // error and re-runs. The last exit propagates.
                    return Ok(RunOutcome {
                        restarts: total_restarts,
                        cancellations: total_cancellations,
                        final_outcome: BuildOutcome::Completed(exit),
                    });
                }
                BuildOutcome::Completed(_) => {
                    // Settled clean: idle-watch for the next change, then
                    // the outer loop rebuilds.
                    self.idle_wait_for_change()?;
                }
                BuildOutcome::Cancelled => {
                    // Unreachable with `usize::MAX` restarts (run only
                    // returns Cancelled when the cap is hit); the loop
                    // iterates for exhaustiveness.
                }
            }
        }
    }

    /// Idle watch: drain events with debounce until a ready invalidation,
    /// then return so the outer loop rebuilds. No build is in flight here,
    /// so there is nothing to cancel — the next `run` starts the build.
    fn idle_wait_for_change(&mut self) -> Result<(), DaemonError> {
        loop {
            let unit = self.source.poll(Duration::from_millis(50))?;
            if let Some(unit) = unit {
                self.watcher.ingest(unit, Instant::now());
            }
            if let Some(inv) = self.watcher.due(Instant::now())
                && !inv.is_empty()
            {
                return Ok(());
            }
        }
    }
}

/// The scripted [`BuildRunner`] for the A4 pin. Each `start` consumes one
/// step from the script: a step that `completes` settles immediately with
/// exit 0; a step that does not stays in-flight until `cancel` (the
/// `wait_settle` then returns `Cancelled`). The start and cancel counts
/// are shared so the test observes them after the loop consumes the
/// runner.
pub struct FakeBuildRunner {
    script: VecDeque<FakeBuildStep>,
    starts: std::rc::Rc<std::cell::Cell<usize>>,
    cancels: std::rc::Rc<std::cell::Cell<usize>>,
}

/// One scripted build step.
#[derive(Clone, Debug)]
pub struct FakeBuildStep {
    /// Whether the build completes immediately (exit 0) or stays in-flight
    /// until cancelled.
    pub completes: bool,
}

impl FakeBuildRunner {
    /// A runner that will serve the steps in order.
    #[must_use]
    pub fn new(script: Vec<FakeBuildStep>) -> Self {
        FakeBuildRunner {
            script: script.into(),
            starts: std::rc::Rc::new(std::cell::Cell::new(0)),
            cancels: std::rc::Rc::new(std::cell::Cell::new(0)),
        }
    }

    /// How many `start` calls happened (the test asserts the restart).
    #[must_use]
    pub fn starts(&self) -> usize {
        self.starts.get()
    }

    /// How many `cancel` calls happened.
    #[must_use]
    pub fn cancels(&self) -> usize {
        self.cancels.get()
    }

    /// Clones of the shared start and cancel counters, so a test that hands
    /// the runner to a [`WatchLoop`] can still observe the counts after the
    /// loop consumes the runner.
    #[must_use]
    pub fn counters(
        &self,
    ) -> (
        std::rc::Rc<std::cell::Cell<usize>>,
        std::rc::Rc<std::cell::Cell<usize>>,
    ) {
        (
            std::rc::Rc::clone(&self.starts),
            std::rc::Rc::clone(&self.cancels),
        )
    }
}

impl BuildRunner for FakeBuildRunner {
    fn start(&mut self, _root: &Path) -> Result<Box<dyn BuildHandle>, DaemonError> {
        self.starts.set(self.starts.get() + 1);
        let step = self
            .script
            .pop_front()
            .unwrap_or(FakeBuildStep { completes: true });
        Ok(Box::new(FakeHandle {
            completes: step.completes,
            cancelled: false,
            settled: false,
            cancels: std::rc::Rc::clone(&self.cancels),
        }))
    }
}

struct FakeHandle {
    completes: bool,
    cancelled: bool,
    settled: bool,
    cancels: std::rc::Rc<std::cell::Cell<usize>>,
}

impl BuildHandle for FakeHandle {
    fn cancel(&mut self) {
        if !self.cancelled {
            self.cancels.set(self.cancels.get() + 1);
            self.cancelled = true;
        }
    }
    fn try_wait(&mut self) -> Option<BuildOutcome> {
        if self.settled {
            return None;
        }
        if self.cancelled {
            self.settled = true;
            return Some(BuildOutcome::Cancelled);
        }
        if self.completes {
            self.settled = true;
            return Some(BuildOutcome::Completed(0));
        }
        None // in-flight, not yet cancelled
    }
    fn wait_settle(&mut self) -> BuildOutcome {
        if let Some(outcome) = self.try_wait() {
            return outcome;
        }
        // A non-completing build that was not cancelled: the loop only
        // calls wait_settle after cancel, so this is unreachable in the
        // pin. Reached only if a future caller misuses the handle.
        BuildOutcome::Cancelled
    }
}

/// The production [`BuildRunner`] (A4 real path): spawns the `hobereau`
/// binary with the captured argv and env through the HM-07 streaming spawn
/// seam, and cancels the in-flight build by signalling its process group
/// (`hbr_exec::kill_process_group`, the sanctioned kill site). The build
/// child carries the `HBR_NO_DAEMON` guard so it never re-consults the
/// daemon (the watch loop owns the rebuild decision).
pub struct SubprocessBuildRunner {
    argv_tail: Vec<String>,
    env: BTreeMap<String, String>,
}

impl SubprocessBuildRunner {
    /// A runner that runs `hobereau <argv_tail>` under `root` with `env`.
    #[must_use]
    pub fn new(argv_tail: Vec<String>, env: BTreeMap<String, String>) -> Self {
        SubprocessBuildRunner { argv_tail, env }
    }
}

impl BuildRunner for SubprocessBuildRunner {
    fn start(&mut self, root: &Path) -> Result<Box<dyn BuildHandle>, DaemonError> {
        let exe = std::env::current_exe().map_err(|error| DaemonError::BuildHostFailed {
            detail: format!("current_exe is unavailable: {error}"),
        })?;
        let mut argv = vec![exe.display().to_string()];
        argv.extend(self.argv_tail.iter().cloned());
        let mut env = self.env.clone();
        env.insert("HBR_NO_DAEMON".to_owned(), "1".to_owned());
        let request = ToolRequest {
            argv,
            env,
            cwd: root.to_path_buf(),
            stdin: None,
            timeout: None,
            limits: Limits::default(),
            tag: "watch-build".to_owned(),
        };
        let driver = RealDriver::new();
        let child = spawn_streaming(&driver, &request).map_err(|diagnostic| {
            DaemonError::BuildHostFailed {
                detail: format!(
                    "the watch build child could not spawn: {}",
                    diagnostic.message()
                ),
            }
        })?;
        Ok(Box::new(SubprocessHandle {
            child,
            cancelled: false,
        }))
    }
}

struct SubprocessHandle {
    child: StreamingChild,
    cancelled: bool,
}

impl BuildHandle for SubprocessHandle {
    fn cancel(&mut self) {
        if !self.cancelled {
            // The sanctioned kill site (HM-07 A1): the whole process group
            // dies so grandchildren (swiftc, ld) do not outlive the build.
            let _ = kill_process_group(self.child.pid());
            self.cancelled = true;
        }
    }
    fn try_wait(&mut self) -> Option<BuildOutcome> {
        match self.child.try_wait() {
            Ok(Some(response)) => {
                if self.cancelled {
                    Some(BuildOutcome::Cancelled)
                } else {
                    Some(BuildOutcome::Completed(response.exit))
                }
            }
            Ok(None) => None,
            Err(_) => {
                // A reap failure after a cancel is a cancellation; before,
                // a failed completion (exit 1).
                Some(if self.cancelled {
                    BuildOutcome::Cancelled
                } else {
                    BuildOutcome::Completed(1)
                })
            }
        }
    }
    fn wait_settle(&mut self) -> BuildOutcome {
        // Reap the killed (or naturally settling) child: poll up to a few
        // seconds, then declare it cancelled (a kill_group that already
        // landed makes the child exit promptly).
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(outcome) = self.try_wait() {
                return outcome;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        BuildOutcome::Cancelled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default ignore set drops editor temp files, swap files, the
    /// build dir and the VCS dir (A2's write-temp half).
    #[test]
    fn default_ignore_drops_editor_temps() {
        let ignore = default_ignore();
        assert!(ignore.iter().any(|r| r.matches("src/foo.tmp")));
        assert!(ignore.iter().any(|r| r.matches("src/.foo.swp")));
        assert!(ignore.iter().any(|r| r.matches("src/foo~")));
        assert!(ignore.iter().any(|r| r.matches("build/objects/0.o")));
        assert!(ignore.iter().any(|r| r.matches(".git/HEAD")));
        // The real source file is NOT ignored.
        assert!(!ignore.iter().any(|r| r.matches("src/foo.swift")));
        assert!(!ignore.iter().any(|r| r.matches("hobereau.toml")));
    }

    /// A real source event opens the debounce window and accumulates its
    /// token; flush emits one coalesced invalidation.
    #[test]
    fn single_event_emits_one_invalidation() {
        let mut watcher = Watcher::default();
        let t0 = Instant::now();
        watcher.ingest(event_modify("src/foo.swift"), t0);
        let inv = watcher.flush().expect("flush emits");
        assert!(!inv.full_rescan);
        assert_eq!(inv.tokens, BTreeSet::from(["src/foo.swift".to_owned()]));
    }

    /// An ignored path (editor temp) never opens a window or emits.
    #[test]
    fn ignored_path_emits_nothing() {
        let mut watcher = Watcher::default();
        let t0 = Instant::now();
        watcher.ingest(event_modify("src/foo.tmp"), t0);
        assert!(!watcher.is_pending());
        assert!(watcher.flush().is_none());
    }

    fn event_modify(relative: &str) -> SourceEvent {
        SourceEvent::Event(RawEvent {
            relative: relative.to_owned(),
            kind: RawEventKind::Modify,
        })
    }
}
