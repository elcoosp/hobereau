//! The HM-119 deterministic simulation executor (milestones/HM-119.md
//! scope: "Clock, Fs and Spawner seams; seeded executor with fault
//! injection"): a seeded fault schedule over the *real* seams —
//! [`ToolDriver`] (process crash), [`CacheProvider`] (remote partition)
//! and the [`hbr_cas`] store write path (partial write, disk full) —
//! driven through the real [`Scheduler`], with the invariants checked
//! after every run: the faulted build's settled outputs equal a serial
//! reference (`--jobs 1`, no faults), and the cache is never left
//! serving corrupt bytes (every entry the faulted build stored must
//! still verify against its recorded digest).
//!
//! Everything runs on Linux with fakes: the actions are harness actions,
//! but the scheduler, the CAS store, the journal and the state store are
//! the production types. Faults are deterministic by construction: the
//! driver and cache wrappers count *per action* (the harness names every
//! tool invocation after its action id; the cache keys every counter by
//! the stored key), and the store hook counts global blob-write
//! ordinals — the same seed and the same graph regenerate the same
//! schedule, and the same schedule hits the same invocations on every
//! replay. Every fault that fires is recorded in the run's evidence
//! ([`ChaosRun`]), so a run is fully explainable after the fact.
//!
//! Seed replay ([`ChaosSchedule::seeded`]) and schedule minimization
//! ([`minimize`]) close the loop: a failing seed regenerates the same
//! schedule, and a failing schedule shrinks to a smaller failing one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hbr_cas::sim::{CasFault, ChaosFaultHook};
use hbr_cas::{ActionKey, CasStore};
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, Journal};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

use crate::action::{ActionId, ActionOutput};
use crate::cache::{CacheLookup, CacheProvider, ResolvedKey};
use crate::schedule::{FailurePolicy, RunReport, Scheduler};
use crate::state::{ActionRecord, StateStore};
use hbr_cas::KeyPreimage;

use crate::{ActionGraph, GraphError, GraphResult};

/// The remediation hints for the sim codes, in registry order.
mod sim_remediations {
    /// `HBR-0214`
    pub const FAULT_INJECTED: &str = "this fault is the chaos executor's injected fault, not a \
                                      real build failure; re-run without --chaos to build \
                                      normally";
    /// `HBR-0215`
    pub const INVARIANT_VIOLATED: &str = "a faulted build diverged from the serial reference; \
                                          replay the logged seed with the minimizer to shrink \
                                          the failing schedule, then fix the bug it isolates";
    /// `HBR-0216`
    pub const REPLAY_MISMATCH: &str = "the minimized schedule must reproduce the same violations \
                                       deterministically; re-run the minimizer and check the \
                                       harness for real nondeterminism";
    /// `HBR-0217`
    pub const SCHEDULE_INVALID: &str = "fault targets must name actions of the graph the session \
                                        runs; derive schedules with ChaosSchedule::seeded \
                                        instead of hand-writing targets";
}

/// The typed sim error, mapped to the registry block this crate owns
/// (`HBR-0214`…`HBR-0217`).
#[derive(Debug, Clone, thiserror::Error)]
pub enum SimError {
    /// An injected fault fired (the caller treats it as an expected
    /// build failure under chaos).
    #[error("chaos fault injected: {detail}")]
    FaultInjected {
        /// Which fault fired and against which seam.
        detail: String,
    },
    /// A faulted build diverged from its serial reference — the bug the
    /// simulation exists to find.
    #[error("chaos invariant violated: {detail}")]
    InvariantViolated {
        /// The violated invariant and the diverging evidence.
        detail: String,
    },
    /// A minimized schedule does not reproduce its violations.
    #[error("chaos seed does not replay: {detail}")]
    ReplayMismatch {
        /// The replay divergence.
        detail: String,
    },
    /// The schedule names an action the graph does not contain.
    #[error("chaos schedule is invalid: {detail}")]
    ScheduleInvalid {
        /// The unknown target.
        detail: String,
    },
}

impl SimError {
    /// The registry diagnostic this error maps to.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, remediation, detail): (u16, &str, String) = match self {
            SimError::FaultInjected { detail } => (
                crate::error::codes::SIM_FAULT,
                sim_remediations::FAULT_INJECTED,
                detail.clone(),
            ),
            SimError::InvariantViolated { detail } => (
                crate::error::codes::SIM_INVARIANT,
                sim_remediations::INVARIANT_VIOLATED,
                detail.clone(),
            ),
            SimError::ReplayMismatch { detail } => (
                crate::error::codes::SIM_REPLAY,
                sim_remediations::REPLAY_MISMATCH,
                detail.clone(),
            ),
            SimError::ScheduleInvalid { detail } => (
                crate::error::codes::SIM_SCHEDULE,
                sim_remediations::SCHEDULE_INVALID,
                detail.clone(),
            ),
        };
        Diagnostic::new(Code::new(code), format!("{self}"), remediation)
            .with_context("detail", detail)
            .with_context("origin", "hbr-graph")
    }
}

/// One scheduled fault. Targets are action ids (the deterministic
/// per-action seams); the store-path faults arm the write ordinal the
/// hook counts globally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The action's `at_invocation`-th tool invocation fails with the
    /// injected-fault diagnostic: the process crash fault at the
    /// [`ToolDriver`] seam.
    ProcessCrash {
        /// The action whose invocation crashes.
        target: ActionId,
        /// The 1-based invocation ordinal for that action.
        at_invocation: usize,
    },
    /// The action's `at_store`-th cache store fails with the
    /// injected-fault diagnostic: the remote partition fault at the
    /// [`CacheProvider`] seam (a partitioned remote accepts reads and
    /// drops writes).
    RemotePartition {
        /// The action whose store fails.
        target: ActionId,
        /// The 1-based store ordinal for that action.
        at_store: usize,
    },
    /// The `at_write`-th store blob write lands truncated to `keep`
    /// bytes: the partial write fault at the real write path.
    PartialWrite {
        /// The 1-based blob write ordinal (global across the build).
        at_write: usize,
        /// How many bytes survive.
        keep: usize,
    },
    /// The `at_write`-th store blob write fails outright: the disk-full
    /// fault at the real write path.
    DiskFull {
        /// The 1-based blob write ordinal (global across the build).
        at_write: usize,
    },
}

impl Fault {
    /// The action this fault targets, when the seam is action-addressed.
    #[must_use]
    pub fn target(&self) -> Option<&ActionId> {
        match self {
            Fault::ProcessCrash { target, .. } | Fault::RemotePartition { target, .. } => {
                Some(target)
            }
            Fault::PartialWrite { .. } | Fault::DiskFull { .. } => None,
        }
    }
}

/// The seeded PRNG (xorshift64\*): no external dependency,
/// bit-reproducible across platforms — the seed is the schedule.
fn next_random(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// The seeded schedule generator (HM-119 scope: "seeded executor"; A4:
/// "Nightly runs execute at least ten thousand schedules and log their
/// seeds"). Same seed and same targets, same schedule — replay is bit
/// deterministic.
pub struct ChaosSchedule;

impl ChaosSchedule {
    /// Derives `count` faults from `seed` over `targets`: the kind,
    /// target and ordinal all come from the PRNG, so a logged seed plus
    /// the graph's action ids regenerate the exact schedule. Fault
    /// ordinals land in `1..=3` (fresh-cache builds invoke and store at
    /// most once per action; the wider band leaves room for multi-build
    /// harnesses).
    ///
    /// # Panics
    ///
    /// When `targets` is empty (a schedule must have someone to fault)
    /// and on the two `usize::try_from` conversions, which cannot fail
    /// (the moduli bound the values).
    #[must_use]
    pub fn seeded(seed: u64, count: usize, targets: &[ActionId]) -> Vec<Fault> {
        let mut state = seed.max(1);
        let mut schedule = Vec::with_capacity(count);
        for _ in 0..count {
            let roll = next_random(&mut state);
            let ordinal = usize::try_from(next_random(&mut state) % 3 + 1)
                .expect("the modulus bounds the ordinal");
            let fault = match roll % 4 {
                0 => {
                    let target = Self::pick(&mut state, targets);
                    Fault::ProcessCrash {
                        target,
                        at_invocation: ordinal,
                    }
                }
                1 => {
                    let target = Self::pick(&mut state, targets);
                    Fault::RemotePartition {
                        target,
                        at_store: ordinal,
                    }
                }
                2 => Fault::PartialWrite {
                    at_write: ordinal,
                    keep: usize::try_from(next_random(&mut state) % 24 + 1)
                        .expect("the modulus bounds the keep"),
                },
                _ => Fault::DiskFull { at_write: ordinal },
            };
            schedule.push(fault);
        }
        schedule
    }

    /// One deterministic target pick.
    fn pick(state: &mut u64, targets: &[ActionId]) -> ActionId {
        let index = usize::try_from(next_random(state) % u64::try_from(targets.len()).unwrap_or(1))
            .unwrap_or(0)
            .min(targets.len().saturating_sub(1));
        targets[index].clone()
    }
}

/// The driver seam wrapper: crashes the scheduled action invocations,
/// passes everything else through to the inner driver untouched. The
/// harness contract: every tool invocation's `argv[0]` names the action
/// id, so the per-action counter makes the crash deterministic across
/// replays.
pub struct ChaoticDriver {
    inner: Arc<dyn ToolDriver>,
    crashes: BTreeSet<(String, usize)>,
    counters: Mutex<BTreeMap<String, usize>>,
    fired: Mutex<Vec<String>>,
}

impl ChaoticDriver {
    /// Builds the driver over `inner` and the crash faults of `schedule`.
    #[must_use]
    pub fn new(inner: Arc<dyn ToolDriver>, schedule: &[Fault]) -> Self {
        let mut crashes = BTreeSet::new();
        for fault in schedule {
            if let Fault::ProcessCrash {
                target,
                at_invocation,
            } = fault
            {
                crashes.insert((target.as_str().to_owned(), *at_invocation));
            }
        }
        ChaoticDriver {
            inner,
            crashes,
            counters: Mutex::new(BTreeMap::new()),
            fired: Mutex::new(Vec::new()),
        }
    }

    /// The crashes that fired, in invocation order (the run evidence).
    ///
    /// # Panics
    ///
    /// Only when the fired-log mutex is poisoned, which cannot happen in
    /// practice: no fault path panics while the lock is held.
    #[must_use]
    pub fn fired(&self) -> Vec<String> {
        self.fired
            .lock()
            .expect("the fired log never poisons (no fault panics while held)")
            .clone()
    }
}

impl ToolDriver for ChaoticDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let tool = req.argv.first().cloned().unwrap_or_default();
        let ordinal = {
            let mut counters = self
                .counters
                .lock()
                .expect("the invocation counters never poison (no fault panics while held)");
            let entry = counters.entry(tool.clone()).or_default();
            *entry += 1;
            *entry
        };
        if self.crashes.contains(&(tool.clone(), ordinal)) {
            let detail = format!("process crash at invocation {ordinal} of {tool}");
            self.fired
                .lock()
                .expect("the fired log never poisons (no fault panics while held)")
                .push(detail.clone());
            return Err(SimError::FaultInjected { detail }.diagnostic());
        }
        self.inner.run(req)
    }
}

/// The cache seam wrapper: partitions the scheduled action's stores (the
/// remote accepts reads, drops writes), records every key the faulted
/// build stored (the integrity-check set) and forwards everything else —
/// including the manifest level — to the inner provider.
pub struct FaultyCache {
    inner: Arc<dyn CacheProvider>,
    /// The partitions, keyed `(stored key digest, store ordinal)`: the
    /// schedule's action targets are translated into their declared keys
    /// when the session builds the wrapper, because the store seam is
    /// key-addressed.
    partitions: BTreeSet<(String, usize)>,
    counters: Mutex<BTreeMap<String, usize>>,
    stored: Mutex<BTreeSet<ActionKey>>,
    fired: Mutex<Vec<String>>,
}

impl FaultyCache {
    /// Builds the wrapper over `inner`; the schedule's
    /// [`Fault::RemotePartition`] targets are translated through
    /// `keys` (action id to declared key) into key-addressed partitions.
    #[must_use]
    pub fn new(
        inner: Arc<dyn CacheProvider>,
        schedule: &[Fault],
        keys: &BTreeMap<String, ActionKey>,
    ) -> Self {
        let mut partitions = BTreeSet::new();
        for fault in schedule {
            if let Fault::RemotePartition { target, at_store } = fault
                && let Some(key) = keys.get(target.as_str())
            {
                partitions.insert((key.digest_hex().to_owned(), *at_store));
            }
        }
        FaultyCache {
            inner,
            partitions,
            counters: Mutex::new(BTreeMap::new()),
            stored: Mutex::new(BTreeSet::new()),
            fired: Mutex::new(Vec::new()),
        }
    }

    /// The partitions that fired, in store order (the run evidence).
    ///
    /// # Panics
    ///
    /// Only when the fired-log mutex is poisoned, which cannot happen in
    /// practice: no fault path panics while the lock is held.
    #[must_use]
    pub fn fired(&self) -> Vec<String> {
        self.fired
            .lock()
            .expect("the fired log never poisons (no fault panics while held)")
            .clone()
    }

    /// Every key the faulted build stored (the integrity-check set).
    ///
    /// # Panics
    ///
    /// Only when the stored-set mutex is poisoned, which cannot happen in
    /// practice: no fault path panics while the lock is held.
    #[must_use]
    pub fn stored_keys(&self) -> BTreeSet<ActionKey> {
        self.stored
            .lock()
            .expect("the stored set never poisons (no fault panics while held)")
            .clone()
    }
}

impl CacheProvider for FaultyCache {
    fn lookup(&self, key: &ActionKey) -> CacheLookup {
        self.inner.lookup(key)
    }

    fn materialize(&self, key: &ActionKey, scratch_dir: &Path) -> Result<(), Diagnostic> {
        self.inner.materialize(key, scratch_dir)
    }

    fn store(
        &self,
        key: &ActionKey,
        output: &ActionOutput,
        cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        self.stored
            .lock()
            .expect("the stored set never poisons (no fault panics while held)")
            .insert(key.clone());
        let ordinal = {
            let mut counters = self
                .counters
                .lock()
                .expect("the store counters never poison (no fault panics while held)");
            let entry = counters.entry(key.digest_hex().to_owned()).or_default();
            *entry += 1;
            *entry
        };
        if self
            .partitions
            .contains(&(key.digest_hex().to_owned(), ordinal))
        {
            let detail = format!("remote partition dropped the store of {key} (ordinal {ordinal})");
            self.fired
                .lock()
                .expect("the fired log never poisons (no fault panics while held)")
                .push(detail);
            return Err(SimError::FaultInjected {
                detail: format!("remote partition at store {ordinal}"),
            }
            .diagnostic());
        }
        self.inner.store(key, output, cost_ms)
    }

    fn resolve(&self, prekey: &ActionKey, preimage: &KeyPreimage) -> ResolvedKey {
        self.inner.resolve(prekey, preimage)
    }

    fn record(
        &self,
        prekey: &ActionKey,
        preimage: &KeyPreimage,
        depfile: Option<&str>,
    ) -> Result<ActionKey, Diagnostic> {
        self.inner.record(prekey, preimage, depfile)
    }

    fn output_digest(&self, key: &ActionKey) -> Option<hbr_fs::Digest> {
        self.inner.output_digest(key)
    }

    fn manifest_candidates(&self, key: &ActionKey) -> usize {
        self.inner.manifest_candidates(key)
    }

    fn persist(&self) {
        self.inner.persist();
    }
}

/// The cache-provider factory the session opens fresh stores with: a
/// fresh CAS per run rooted at `dir`, optionally armed with the chaos
/// fault hook (`Some` on the chaotic run, `None` on the serial
/// reference).
pub type CacheFactory =
    Arc<dyn Fn(&Path, Option<Arc<ChaosFaultHook>>) -> Arc<dyn CacheProvider> + Send + Sync>;

/// The work the session runs: fresh graph, cache and driver per
/// invocation, so a chaotic build and its serial reference start from
/// the same state.
pub struct ChaosWork {
    /// Builds a fresh action graph (fresh action instances) per run.
    pub graph: Arc<dyn Fn() -> GraphResult<ActionGraph> + Send + Sync>,
    /// Builds the inner tool driver per run (the harness's scripted
    /// T2 fake); the session wraps it in the chaotic driver on the
    /// faulted build and uses it bare on the recovery and serial builds.
    pub driver: Arc<dyn Fn() -> Arc<dyn ToolDriver> + Send + Sync>,
    /// Opens a fresh cache provider rooted at `dir` (a fresh CAS per
    /// run, the same `<dir>/cas-root` layout the session reopens for
    /// the integrity sweep). `hook` is `Some` on the chaotic run (the
    /// store faults arm it) and `None` on the serial reference.
    pub cache: CacheFactory,
}

/// One invariant the post-run checker enforces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    /// A settled action's output digest differs from the serial
    /// reference: a partial or corrupt output became visible.
    DigestMismatch {
        /// The action whose digest diverged.
        action: String,
        /// The digest the faulted build settled with.
        chaotic: String,
        /// The digest the serial reference settled with.
        serial: String,
    },
    /// The faulted build's cache holds an entry whose stored bytes do
    /// not match its recorded digest: a corrupt entry stayed addressable.
    CorruptCacheEntry {
        /// The key of the quarantined entry.
        key: String,
    },
}

/// The evidence of one chaos run: the report, the faults that fired and
/// the invariant verdicts.
#[derive(Debug)]
pub struct ChaosRun {
    /// The schedule that was injected.
    pub schedule: Vec<Fault>,
    /// The faulted (population) build's scheduler report.
    pub report: RunReport,
    /// The recovery build's report (the clean rebuild over whatever the
    /// population build left behind).
    pub recovery_report: RunReport,
    /// The crashes the driver injected, in invocation order.
    pub crashes: Vec<String>,
    /// The partitions the cache injected, in store order.
    pub partitions: Vec<String>,
    /// The store faults the hook fired, as `(ordinal, fault)` pairs.
    pub store_faults: Vec<(usize, CasFault)>,
    /// The settled output digests of the faulted build, action id to hex.
    pub chaotic_digests: BTreeMap<String, String>,
    /// The settled output digests of the serial reference.
    pub serial_digests: BTreeMap<String, String>,
    /// The invariant verdicts (empty: the run is clean).
    pub violations: Vec<Violation>,
}

impl ChaosRun {
    /// `true` when every invariant held.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }
}

/// The deterministic simulation executor: runs a faulted build and its
/// serial reference over the real scheduler and checks the invariants.
pub struct ChaosSession {
    /// The concurrency the chaotic build runs with (the serial reference
    /// always runs `--jobs 1`).
    pub jobs: usize,
}

/// What one scheduler build left behind (the evidence the session
/// compares and sweeps).
struct RunEvidence {
    report: RunReport,
    records: BTreeMap<ActionId, ActionRecord>,
    store: Arc<CasStore>,
}

impl ChaosSession {
    /// A session whose chaotic builds run with `jobs` concurrent actions.
    #[must_use]
    pub fn new(jobs: usize) -> Self {
        ChaosSession { jobs: jobs.max(1) }
    }

    /// Runs `schedule` against `work` and checks the invariants. Each
    /// phase runs the faulted population build over one cache, then
    /// clean recovery builds until the report settles (the cascade
    /// consumes one level per build; bounded at five). The serial
    /// reference runs the same sequence fault-free at `--jobs 1`. The
    /// compared state is each phase's final record set: an entry whose
    /// stored bytes disagree with its recorded reference is quarantined
    /// and re-run, so only bytes that *look* consistent to the store can
    /// reach a settled digest — exactly the corruption the invariant
    /// must catch. Every scheduled target must exist in the graph, or
    /// the session refuses the schedule outright.
    ///
    /// # Panics
    ///
    /// Only on harness-setup failures under the run's temporary
    /// directory — the journal cannot open or the scratch root cannot be
    /// created — which cannot happen on a writable directory; the
    /// session's own integrity sweep uses `expect` only after the phase
    /// wrote the keys (an infallible read of its own writes).
    ///
    /// # Errors
    ///
    /// [`SimError::ScheduleInvalid`] (as [`GraphError::Sim`]) when a
    /// fault targets an unknown action; [`GraphError`] when the harness
    /// graph or a run itself fails to produce a report.
    pub fn run(&self, work: &ChaosWork, schedule: &[Fault]) -> GraphResult<ChaosRun> {
        let graph = (work.graph)()?;
        let keys: BTreeMap<String, ActionKey> = graph
            .actions()
            .iter()
            .map(|action| (action.id().as_str().to_owned(), action.key()))
            .collect();
        for fault in schedule {
            if let Some(target) = fault.target()
                && !keys.contains_key(target.as_str())
            {
                return Err(GraphError::Sim(SimError::ScheduleInvalid {
                    detail: format!("target {target} is not in the graph"),
                }));
            }
        }

        // The chaotic phase: fresh dir, fresh CAS. Build 1 injects the
        // schedule (store faults armed on the hook, crashes on the
        // driver, partitions on the cache); build 2 rebuilds clean over
        // the same cache — the recovery build that must never serve a
        // partial or corrupt output.
        let chaotic_dir = sim_temp_dir("chaotic");
        std::fs::create_dir_all(&chaotic_dir).expect("the chaotic temp dir is created");
        let hook = Arc::new(ChaosFaultHook::new());
        for fault in schedule {
            match fault {
                Fault::PartialWrite { at_write, keep } => {
                    hook.arm(*at_write, CasFault::PartialWrite { keep: *keep });
                }
                Fault::DiskFull { at_write } => {
                    hook.arm(*at_write, CasFault::DiskFull);
                }
                Fault::ProcessCrash { .. } | Fault::RemotePartition { .. } => {}
            }
        }
        let provider = (work.cache)(&chaotic_dir, Some(Arc::clone(&hook)));
        let faulty = Arc::new(FaultyCache::new(provider, schedule, &keys));
        let chaotic_driver = Arc::new(ChaoticDriver::new((work.driver)(), schedule));
        let faulted = Self::run_build(
            work,
            &chaotic_dir,
            Arc::clone(&faulty) as Arc<dyn CacheProvider>,
            chaotic_driver.clone(),
            self.jobs,
        )?;
        let store_faults = hook.fired();
        let fired_crashes = chaotic_driver.fired();
        let fired_partitions = faulty.fired();
        let mut stored_keys = faulty.stored_keys();

        // The recovery builds: no faults, no hook, same cache and state.
        // Each build consumes one level of the fault cascade — a torn
        // entry consults, quarantines and fails its action, whose
        // dependents skip until the next build re-runs the producer — so
        // the loop runs until the report is clean (bounded at five: the
        // harness graphs are shallower than that). The stable state that
        // serves whatever survived is the last build — the one that
        // would betray a poisoned entry.
        let mut recovery_report = None;
        for _ in 0..5 {
            let recovery_provider = (work.cache)(&chaotic_dir, None);
            let recovery_cache = Arc::new(FaultyCache::new(recovery_provider, &[], &keys));
            let recovery = Self::run_build(
                work,
                &chaotic_dir,
                Arc::clone(&recovery_cache) as Arc<dyn CacheProvider>,
                (work.driver)(),
                self.jobs,
            )?;
            stored_keys.extend(recovery_cache.stored_keys());
            let settled = recovery.report.is_success();
            recovery_report = Some(recovery);
            if settled {
                break;
            }
        }
        let recovery = recovery_report.expect("the recovery loop runs at least once");

        // The serial reference: the same two-build sequence, no faults,
        // `--jobs 1`, fresh cache — the ground truth.
        let serial_dir = sim_temp_dir("serial");
        std::fs::create_dir_all(&serial_dir).expect("the serial temp dir is created");
        let mut serial = None;
        for _ in 0..3 {
            let serial_provider = (work.cache)(&serial_dir, None);
            serial = Some(Self::run_build(
                work,
                &serial_dir,
                serial_provider,
                (work.driver)(),
                1,
            )?);
        }
        let serial = serial.expect("the serial loop runs thrice");

        let chaotic_digests = settled_digests(&recovery.records);
        let serial_digests = settled_digests(&serial.records);
        let mut violations = Vec::new();
        for (action, digest) in &chaotic_digests {
            match serial_digests.get(action) {
                Some(serial_digest) if serial_digest != digest => {
                    violations.push(Violation::DigestMismatch {
                        action: action.clone(),
                        chaotic: digest.clone(),
                        serial: serial_digest.clone(),
                    });
                }
                // The serial reference settles everything the faulted
                // phase settles (same graph, no faults); a missing serial
                // digest means the faulted phase served an output the
                // clean run could not produce.
                None => {
                    violations.push(Violation::DigestMismatch {
                        action: action.clone(),
                        chaotic: digest.clone(),
                        serial: String::from("<no serial digest>"),
                    });
                }
                Some(_) => {}
            }
        }
        // The cache integrity invariant: every key the faulted phase
        // stored must still verify against its recorded digest — the
        // verify-on-read sweep quarantines and names any corrupt entry.
        if !stored_keys.is_empty() {
            let verify = faulted
                .store
                .verify_keys(stored_keys.iter().collect::<Vec<_>>())
                .expect("the integrity sweep reads the store it just wrote");
            for key in verify.quarantined {
                violations.push(Violation::CorruptCacheEntry { key });
            }
        }

        Ok(ChaosRun {
            schedule: schedule.to_vec(),
            report: faulted.report,
            recovery_report: recovery.report,
            crashes: fired_crashes,
            partitions: fired_partitions,
            store_faults,
            chaotic_digests,
            serial_digests,
            violations,
        })
    }

    /// The A4 nightly mode ("Nightly runs execute at least ten thousand
    /// schedules and log their seeds"): the population build under the
    /// schedule plus the recovery builds (see `run`), then the
    /// integrity sweep — without the serial reference. The sweep runs
    /// after the recovery loop settles because a torn entry that has
    /// not been consulted yet is the fault's *expected residue* (the
    /// next consult quarantines it); a corrupt entry left addressable
    /// once the cascade has settled is a bug. The returned run's
    /// `violations` carry the integrity verdicts; its `serial_digests`
    /// are empty (no reference was run). The full [`ChaosSession::run`]
    /// remains the equivalence check.
    ///
    /// # Panics
    ///
    /// Only on harness-setup failures under the run's temporary
    /// directory — the journal cannot open or the scratch root cannot be
    /// created — which cannot happen on a writable directory; the
    /// integrity sweep uses `expect` only after the phase wrote the keys
    /// (an infallible read of its own writes).
    ///
    /// # Errors
    ///
    /// [`SimError::ScheduleInvalid`] (as [`GraphError::Sim`]) when a
    /// fault targets an unknown action; [`GraphError`] when the harness
    /// graph or the build itself fails to produce a report.
    pub fn run_population(&self, work: &ChaosWork, schedule: &[Fault]) -> GraphResult<ChaosRun> {
        let graph = (work.graph)()?;
        let keys: BTreeMap<String, ActionKey> = graph
            .actions()
            .iter()
            .map(|action| (action.id().as_str().to_owned(), action.key()))
            .collect();
        for fault in schedule {
            if let Some(target) = fault.target()
                && !keys.contains_key(target.as_str())
            {
                return Err(GraphError::Sim(SimError::ScheduleInvalid {
                    detail: format!("target {target} is not in the graph"),
                }));
            }
        }
        let dir = sim_temp_dir("population");
        std::fs::create_dir_all(&dir).expect("the population temp dir is created");
        let hook = Arc::new(ChaosFaultHook::new());
        for fault in schedule {
            match fault {
                Fault::PartialWrite { at_write, keep } => {
                    hook.arm(*at_write, CasFault::PartialWrite { keep: *keep });
                }
                Fault::DiskFull { at_write } => {
                    hook.arm(*at_write, CasFault::DiskFull);
                }
                Fault::ProcessCrash { .. } | Fault::RemotePartition { .. } => {}
            }
        }
        let provider = (work.cache)(&dir, Some(Arc::clone(&hook)));
        let faulty = Arc::new(FaultyCache::new(provider, schedule, &keys));
        let chaotic_driver = Arc::new(ChaoticDriver::new((work.driver)(), schedule));
        let faulted = Self::run_build(
            work,
            &dir,
            Arc::clone(&faulty) as Arc<dyn CacheProvider>,
            chaotic_driver.clone(),
            self.jobs,
        )?;
        let mut stored_keys = faulty.stored_keys();
        // The recovery loop consumes the fault cascade (see `run`): each
        // consult quarantines one level of torn entries, the producers
        // re-run, until the build is clean (bounded at five).
        let mut recovery = None;
        for _ in 0..5 {
            let recovery_provider = (work.cache)(&dir, None);
            let recovery_cache = Arc::new(FaultyCache::new(recovery_provider, &[], &keys));
            let report = Self::run_build(
                work,
                &dir,
                Arc::clone(&recovery_cache) as Arc<dyn CacheProvider>,
                (work.driver)(),
                self.jobs,
            )?;
            stored_keys.extend(recovery_cache.stored_keys());
            let settled = report.report.is_success();
            recovery = Some(report);
            if settled {
                break;
            }
        }
        let recovery = recovery.expect("the recovery loop runs at least once");
        let mut violations = Vec::new();
        if !stored_keys.is_empty() {
            let verify = recovery
                .store
                .verify_keys(stored_keys.iter().collect::<Vec<_>>())
                .expect("the integrity sweep reads the store the phase wrote");
            for key in verify.quarantined {
                violations.push(Violation::CorruptCacheEntry { key });
            }
        }
        Ok(ChaosRun {
            schedule: schedule.to_vec(),
            recovery_report: recovery.report,
            report: faulted.report,
            crashes: chaotic_driver.fired(),
            partitions: faulty.fired(),
            store_faults: hook.fired(),
            chaotic_digests: settled_digests(&faulted.records),
            serial_digests: BTreeMap::new(),
            violations,
        })
    }

    /// One scheduler build over a fresh journal and state store: the
    /// real [`Scheduler`] runs the graph built by `work` with `cache`
    /// and `driver`, and the evidence (report, settled records, store
    /// handle) comes back for the invariant checks.
    fn run_build(
        work: &ChaosWork,
        dir: &Path,
        cache: Arc<dyn CacheProvider>,
        driver: Arc<dyn ToolDriver>,
        jobs: usize,
    ) -> GraphResult<RunEvidence> {
        let graph = (work.graph)()?;
        let build_id = BuildId::now();
        let journal =
            Arc::new(Journal::open(dir, &build_id).expect("the journal opens under the temp dir"));
        let scratch_root = dir.join("tmp");
        std::fs::create_dir_all(&scratch_root).expect("the scratch root is created");
        let state = StateStore::open(&dir.join("state"))?;
        let scheduler = Scheduler::new(
            Arc::new(graph),
            cache,
            journal,
            jobs,
            build_id,
            &scratch_root,
        )
        .with_state(state)
        .with_policy(FailurePolicy::KeepGoing)
        .with_driver(driver);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(jobs.min(4))
            .enable_all()
            .build()
            .expect("the sim runtime builds");
        let report = runtime.block_on(scheduler.run())?;
        let records = StateStore::open(&dir.join("state"))?.load().records;
        let store = CasStore::open(&dir.join("cas-root")).expect("the sim store reopens");
        Ok(RunEvidence {
            report,
            records,
            store: Arc::new(store),
        })
    }
}

/// A fresh, collision-free temp dir for one sim run (short-lived; the
/// test harness removes the tree it created).
fn sim_temp_dir(label: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("hbr-graph-sim-{label}-{}-{id}", std::process::id()))
}

/// The settled (non-empty) output digests of one run's state records.
fn settled_digests(records: &BTreeMap<ActionId, ActionRecord>) -> BTreeMap<String, String> {
    records
        .iter()
        .filter(|(_, record)| !record.output_digest.is_empty())
        .map(|(id, record)| (id.as_str().to_owned(), record.output_digest.clone()))
        .collect()
}

/// The minimizer (A1: "minimized to a smaller failing schedule"):
/// subset-only delta debugging over the fault list — try removing ever
/// finer chunks until no single removal keeps the failure. Deterministic
/// and monotone: the result is a subset of the input that still fails,
/// and no single fault can be removed from it without the failure
/// disappearing (the predicate is the caller's; the minimizer only
/// guarantees the subset relation and the fixed-point).
pub fn minimize(schedule: &[Fault], mut is_failing: impl FnMut(&[Fault]) -> bool) -> Vec<Fault> {
    let mut current: Vec<Fault> = schedule.to_vec();
    if !is_failing(&current) {
        return current;
    }
    let mut chunk = (current.len() / 2).max(1);
    loop {
        let mut removed_any = false;
        let mut index = 0;
        while index < current.len() {
            let end = (index + chunk).min(current.len());
            let mut candidate = Vec::with_capacity(current.len());
            candidate.extend_from_slice(&current[..index]);
            candidate.extend_from_slice(&current[end..]);
            if is_failing(&candidate) {
                current = candidate;
                removed_any = true;
                chunk = (current.len() / 2).max(1);
                index = 0;
            } else {
                index += chunk;
            }
        }
        if removed_any {
            continue;
        }
        if chunk <= 1 || current.len() <= 1 {
            break;
        }
        chunk = (chunk / 2).max(1);
    }
    current
}
