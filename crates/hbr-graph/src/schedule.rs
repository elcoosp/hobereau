//! The DAG scheduler (HM-13, docs/ARCHITECTURE.md A.6): a ready-queue
//! under tokio with bounded `--jobs` concurrency, a [`CacheProvider`]
//! short-circuit before `run()`, a GNU jobserver for child tools,
//! fail-fast / keep-going failure policies, cooperative cancellation that
//! kills process groups, and an `hbr-events` journal of every state
//! change (ADR-0007: the journal is the event model's NDJSON sink).
//! HM-41: actions may expand into new actions after they settle (the
//! batches re-validate the HM-12 invariants over the union graph), a
//! [`ResourcePool`] caps the CPU and memory the concurrent actions may
//! claim, the critical-path priority is built from recorded cost history
//! (the state store's `cost_ms`, falling back to `cost_hint`), and a
//! seeded mode makes equal-priority interleavings deterministic per seed.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use hbr_cas::{ActionKey, DepOutput, KeyPreimage};
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};
use hbr_exec::{RealDriver, ToolDriver};
use hbr_fs::Digest;
use tokio::sync::mpsc;

use crate::action::{Action, ActionId, ActionInput, ActionOutput, ActionWeight, ExecCtx};
use crate::cache::{CacheLookup, CacheProvider, ResolvedKey};
use crate::cancel::CancelToken;
use crate::error::{GraphError, GraphResult};
use crate::graph::ActionGraph;
use crate::jobserver::Jobserver;
use crate::resources::{ResourceAccounting, ResourcePool};
use crate::state::{ActionRecord, Reason, StateStore};

/// What one settled action produced (HM-15): the BLAKE3 digest of its
/// output payload — fed into every dependent's re-keyed key (A.6:
/// constructive traces) — and the record the state store persists (the
/// rebuild reasons of the next build derive from it). `digest` is `None`
/// when the provider could not name a digest (the dependents then keep
/// their declared keys, the HM-13 behavior); `record` is always present
/// for a settled action.
#[derive(Clone, Debug)]
struct Produced {
    digest: Option<Digest>,
    record: Option<ActionRecord>,
}

/// What one scheduled action yielded, plus any observational notes
/// (journal write failures) that do not change the action's own verdict,
/// and — for expansion points (HM-41) — the batch they expanded into.
struct Outcome {
    verdict: Verdict,
    notes: Vec<Diagnostic>,
    /// The digest the action's output carries now (HM-15): set on a
    /// successful run or a verified cache hit, `None` otherwise.
    produced: Option<Produced>,
    /// The actions an expansion point expanded into (HM-41 A1): empty
    /// unless the action declares `may_expand` and settled successfully.
    /// The run loop validates and absorbs (or collects) the batch.
    expansion: Vec<Arc<dyn Action>>,
}

/// The action-level verdict the ready queue works with. Skipped is not a
/// verdict: an action whose dependencies never all succeeded is never
/// started and is accounted in [`RunReport::skipped`] at the end.
enum Verdict {
    Cached,
    Ran,
    Failed(Diagnostic),
    Cancelled,
}

/// The shared, read-mostly environment every scheduled task needs.
struct ExecEnv {
    cache: Arc<dyn CacheProvider>,
    journal: Arc<Journal>,
    driver: Arc<dyn ToolDriver>,
    cancel: CancelToken,
    build_id: String,
    scratch_dir: PathBuf,
}

/// The spawn-time references one admission pass hands to
/// [`Scheduler::spawn`]: the driver every [`ExecCtx`] sees, the per-build
/// scratch directory, the settled productions (HM-15 constructive traces)
/// and the previous records (HM-15 reasons).
struct SpawnEnv<'a> {
    driver: &'a Arc<dyn ToolDriver>,
    scratch_dir: &'a Path,
    settled: &'a BTreeMap<ActionId, Produced>,
    previous_records: &'a BTreeMap<ActionId, ActionRecord>,
}

/// One completion message from a scheduled task back to the run loop.
struct Completion {
    id: ActionId,
    /// The weight the action claimed while running (the run loop releases
    /// it from the resource pool, HM-41).
    weight: ActionWeight,
    outcome: Outcome,
}

/// The result of one scheduler run. Success means `failed == 0`,
/// `cancelled == 0` and no diagnostics; the CLI layer (HM-30) turns the
/// rest into exit code 1.
#[derive(Debug, Clone)]
pub struct RunReport {
    /// The build id the run belongs to.
    pub build_id: String,
    /// Actions executed this build.
    pub ran: usize,
    /// Actions served from the CAS (`run` never called).
    pub cached: usize,
    /// Actions that never started because a dependency failed or the run
    /// aborted before their turn.
    pub skipped: usize,
    /// Actions that failed.
    pub failed: usize,
    /// Actions cancelled mid-run by external cancellation or a fail-fast
    /// abort.
    pub cancelled: usize,
    /// Actions the graph gained through dynamic expansion (HM-41 A1):
    /// every validated batch action admitted into the live graph.
    pub expanded: usize,
    /// Failure diagnostics in completion order (deterministic: the run
    /// loop processes completions in the order they arrive).
    pub diagnostics: Vec<Diagnostic>,
}

impl RunReport {
    /// `true` when every action was cached, ran cleanly, or was properly
    /// skipped.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.failed == 0 && self.cancelled == 0 && self.diagnostics.is_empty()
    }
}

/// The result of a [`Scheduler::resolve_dynamic`] pass (HM-41 scope:
/// "`--resolve-dynamic` runs scan actions only"): exactly the expansion
/// points and their dependency closure ran, the other actions were never
/// considered, and the validated expansions were collected — not run.
#[derive(Debug, Clone)]
pub struct ResolveReport {
    /// The build id the resolve pass belongs to.
    pub build_id: String,
    /// Actions executed in the pass (the scan closure).
    pub ran: usize,
    /// Closure actions served from the CAS.
    pub cached: usize,
    /// Closure actions that failed.
    pub failed: usize,
    /// Closure actions that never started because a dependency failed.
    pub skipped: usize,
    /// Actions outside the scan closure: never considered, never counted
    /// as skipped (they are simply not part of a resolve pass).
    pub ignored: usize,
    /// The sorted ids of the graph's expansion points (the resolve set's
    /// roots, whether or not they ran).
    pub expansion_points: Vec<ActionId>,
    /// The validated expansion batch per settled expansion point, ids
    /// sorted. A point whose batch was rejected reports its diagnostic and
    /// has no entry here.
    pub expansions: BTreeMap<ActionId, Vec<ActionId>>,
    /// Failure diagnostics in completion order.
    pub diagnostics: Vec<Diagnostic>,
}

impl ResolveReport {
    /// `true` when every closure action was cached, ran cleanly, or was
    /// properly skipped, and every expansion batch validated.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.failed == 0 && self.diagnostics.is_empty()
    }
}

/// Which admission policy one engine pass uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunMode {
    /// The whole graph ([`Scheduler::run`]).
    All,
    /// The expansion points' dependency closure only
    /// ([`Scheduler::resolve_dynamic`]).
    ResolveDynamic,
}

/// The mode-neutral accumulator the run loop feeds; finalized into the
/// public report of the pass's mode.
struct MatchReport {
    build_id: String,
    ran: usize,
    cached: usize,
    skipped: usize,
    failed: usize,
    cancelled: usize,
    diagnostics: Vec<Diagnostic>,
    /// The validated expansion batch per settled expansion point (HM-41).
    expansions: BTreeMap<ActionId, Vec<ActionId>>,
}

/// The engine's output before the mode picks the public report shape.
struct FinalReport {
    report: MatchReport,
    mode: RunMode,
    expansion_points: Vec<ActionId>,
    ignored: usize,
}

impl FinalReport {
    /// The [`RunReport`] of an `All` pass (`None` in resolve mode).
    fn into_run(self) -> Option<RunReport> {
        if self.mode != RunMode::All {
            return None;
        }
        let MatchReport {
            build_id,
            ran,
            cached,
            skipped,
            failed,
            cancelled,
            diagnostics,
            ..
        } = self.report;
        Some(RunReport {
            build_id,
            ran,
            cached,
            skipped,
            failed,
            cancelled,
            expanded: self.report.expansions.values().map(Vec::len).sum(),
            diagnostics,
        })
    }

    /// The [`ResolveReport`] of a resolve pass (`None` in `All` mode).
    fn into_resolve(self) -> Option<ResolveReport> {
        if self.mode != RunMode::ResolveDynamic {
            return None;
        }
        let MatchReport {
            build_id,
            ran,
            cached,
            skipped,
            failed,
            cancelled,
            diagnostics,
            expansions,
        } = self.report;
        let _ = cancelled;
        Some(ResolveReport {
            build_id,
            ran,
            cached,
            skipped,
            failed,
            ignored: self.ignored,
            expansion_points: self.expansion_points,
            expansions,
            diagnostics,
        })
    }
}

/// The mutable state the engine loop carries between iterations (HM-41):
/// the planning data, the ready queue, the settled productions (HM-15),
/// the ids that settled successfully, the dynamically expanded actions,
/// the live resource accounting and the loop's progress counters.
struct LoopState {
    plan: Plan,
    ready: BTreeSet<ReadyEntry>,
    settled: BTreeMap<ActionId, Produced>,
    completed: BTreeSet<ActionId>,
    dynamic: BTreeMap<ActionId, Arc<dyn Action>>,
    resources: Option<ResourceAccounting>,
    expanded_total: usize,
    ignored: usize,
    running: usize,
    stopping: bool,
}

/// The admission policy one engine pass runs under: the full graph, or
/// the scan closure only (the resolve pass; the closure set rides along).
struct Admission<'a> {
    mode: RunMode,
    closure: &'a BTreeSet<ActionId>,
}

/// The spawn-time references the admission pass reads every iteration:
/// the driver, the per-build scratch directory, the previous records and
/// the completion channel.
struct EngineRefs<'a> {
    driver: &'a Arc<dyn ToolDriver>,
    scratch_dir: &'a Path,
    previous_records: &'a BTreeMap<ActionId, ActionRecord>,
    completions: &'a mpsc::UnboundedSender<Completion>,
}

/// Everything [`Scheduler::prepare`] derives before the loop starts.
struct RunSetup {
    closure: BTreeSet<ActionId>,
    expansion_points: Vec<ActionId>,
    driver: Arc<dyn ToolDriver>,
    scratch_dir: PathBuf,
    previous_records: BTreeMap<ActionId, ActionRecord>,
    state_notes: Vec<Diagnostic>,
    completions_tx: mpsc::UnboundedSender<Completion>,
    completions_rx: mpsc::UnboundedReceiver<Completion>,
    total: usize,
    loop_state: LoopState,
}

/// The failure policy (HM-13 scope: "Failure policy fail-fast or
/// `--keep-going`").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FailurePolicy {
    /// A failed action cancels its downstream; independent branches still
    /// finish (the A2 semantics, and the default).
    #[default]
    KeepGoing,
    /// The first failure aborts the run: no new action starts, live runs
    /// are cancelled.
    FailFast,
}

/// The tie-break policy of the ready queue (HM-41): without a seed, the
/// HM-13 deterministic order (smallest action id first); with a seed, a
/// seeded pseudo-random key per action — the same seed reproduces the same
/// admission order, different seeds explore different (valid) orders of
/// equal-priority work. Mixed comparisons never occur (one run has one
/// policy); the derived order still totals.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tie {
    /// Unseeded: smallest action id first.
    Id(ActionId),
    /// Seeded: the action's pseudo-random key, ascending.
    Seeded(u64),
}

/// A ready-queue entry: highest critical path first, ties broken by the
/// queue's [`Tie`] policy, so `--jobs 1` and the dry schedule are
/// deterministic (HM-13 scope; HM-41 adds the seeded ties). The id rides
/// along for the run loop; the ordering never consults it (the unseeded
/// tie *is* the id).
#[derive(Debug)]
struct ReadyEntry {
    critical_path: u64,
    id: ActionId,
    tie: Tie,
}

impl ReadyEntry {
    /// Builds an entry under the scheduler's tie policy.
    fn new(critical_path: u64, id: &ActionId, seed: Option<u64>) -> Self {
        ReadyEntry {
            critical_path,
            id: id.clone(),
            tie: tie_for(seed, id),
        }
    }
}

impl PartialEq for ReadyEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for ReadyEntry {}

impl Ord for ReadyEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .critical_path
            .cmp(&self.critical_path)
            .then_with(|| self.tie.cmp(&other.tie))
    }
}

impl PartialOrd for ReadyEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The tie key of `id` under the scheduler's policy: the id itself when
/// unseeded, otherwise `splitmix64(seed ^ fnv1a(id))`.
fn tie_for(seed: Option<u64>, id: &ActionId) -> Tie {
    match seed {
        None => Tie::Id(id.clone()),
        Some(seed) => Tie::Seeded(splitmix64(seed ^ fnv1a(id.as_str()))),
    }
}

/// FNV-1a over the id's bytes.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

/// The splitmix64 finalizer: a bijective mixer, so distinct
/// `seed ^ fnv1a(id)` inputs map to distinct keys with high avalanche.
fn splitmix64(x: u64) -> u64 {
    let z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut mixed = z;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^ (mixed >> 31)
}

/// The planning data the scheduler derives once per run: indegrees,
/// reverse edges and the critical-path priority (A.6: "critical-path
/// priority from recorded costs" — the longest downstream chain of
/// recorded costs through each action, falling back to `cost_hint`).
/// HM-41: the plan is incremental — [`Plan::absorb`] admits an expansion
/// batch into the live planning data.
struct Plan {
    critical_path: BTreeMap<ActionId, u64>,
    dependents: BTreeMap<ActionId, Vec<ActionId>>,
    indegree: BTreeMap<ActionId, usize>,
    seed: Option<u64>,
}

impl Plan {
    /// The initial ready queue: every zero-indegree action, highest
    /// critical path first.
    fn roots(&self) -> BTreeSet<ReadyEntry> {
        self.indegree
            .iter()
            .filter(|(_, degree)| **degree == 0)
            .map(|(id, _)| ReadyEntry::new(self.critical_path[id], id, self.seed))
            .collect()
    }

    /// Absorbs one validated expansion batch into the planning data
    /// (HM-41 A1): every batch action's indegree counts only its
    /// not-yet-settled deps (`completed` holds the ids that settled
    /// successfully), its critical path extends the batch-internal
    /// dependents, and the newcomers (indegree zero) return ready to run.
    fn absorb(
        &mut self,
        batch: &[Arc<dyn Action>],
        completed: &BTreeSet<ActionId>,
    ) -> Vec<ReadyEntry> {
        // Batch-internal edges for the critical-path pass; the union
        // validation already proved the batch acyclic.
        let mut batch_dependents: BTreeMap<ActionId, Vec<ActionId>> = BTreeMap::new();
        for action in batch {
            for dep in action.deps() {
                if batch.iter().any(|other| other.id() == *dep) {
                    batch_dependents
                        .entry(dep.clone())
                        .or_default()
                        .push(action.id());
                }
            }
        }
        // Bottom-up within the batch: process in reverse topological order
        // (dependents before dependencies). The batch is a DAG, so a
        // Kahn pass names the order.
        let mut pending: BTreeMap<ActionId, usize> = batch
            .iter()
            .map(|action| {
                let count = action
                    .deps()
                    .iter()
                    .filter(|dep| batch.iter().any(|other| other.id() == **dep))
                    .count();
                (action.id(), count)
            })
            .collect();
        let mut order: Vec<ActionId> = Vec::with_capacity(batch.len());
        while let Some(id) = pending
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| id.clone())
            .next()
        {
            pending.remove(&id);
            order.push(id.clone());
            for (other, count) in &mut pending {
                if batch
                    .iter()
                    .any(|action| action.id() == *other && action.deps().contains(&id))
                {
                    *count -= 1;
                }
            }
        }

        for action in batch {
            let id = action.id();
            let unsettled = action
                .deps()
                .iter()
                .filter(|dep| !completed.contains(*dep))
                .count();
            self.indegree.insert(id.clone(), unsettled);
            for dep in action.deps() {
                // Only live edges: a dependency that already settled never
                // completes again, so no unlock will ever fire for it —
                // and its indegree contribution was excluded above.
                if !completed.contains(dep) {
                    self.dependents
                        .entry(dep.clone())
                        .or_default()
                        .push(id.clone());
                }
            }
        }
        // Critical path bottom-up in the computed order (dependents seen
        // before their dependencies carry their chains already).
        let mut critical: BTreeMap<ActionId, u64> = BTreeMap::new();
        for id in order.iter().rev() {
            let action = batch
                .iter()
                .find(|action| action.id() == *id)
                .expect("the order only holds batch ids");
            let best_dependent = batch_dependents
                .get(id)
                .into_iter()
                .flatten()
                .map(|dependent| critical.get(dependent).copied().unwrap_or(0))
                .max()
                .unwrap_or(0);
            let cost = action.cost_hint();
            critical.insert(id.clone(), cost.saturating_add(best_dependent));
            self.critical_path.insert(id.clone(), critical[id]);
        }

        batch
            .iter()
            .filter(|action| self.indegree[&action.id()] == 0)
            .map(|action| {
                ReadyEntry::new(self.critical_path[&action.id()], &action.id(), self.seed)
            })
            .collect()
    }
}

/// Executes an [`ActionGraph`] (A.6): cache hits short-circuit before
/// `run()` and materialize the cached outputs, actions run from a
/// ready-queue under bounded concurrency (dependents start the moment
/// their last dependency succeeds), a failed action cancels its
/// downstream while independent branches finish (or aborts the whole run
/// under [`FailurePolicy::FailFast`]), cancellation kills registered
/// child process groups, and every state change lands in the
/// `hbr-events` journal as a typed [`Event`]. HM-15: a [`StateStore`]
/// (`.hobereau/state/graph.v1`, A.11) is loaded before the run and
/// rewritten after it (records of removed actions are GC'd on save), and
/// every executed action journals its rebuild [`Reason`].
pub struct Scheduler {
    graph: Arc<ActionGraph>,
    cache: Arc<dyn CacheProvider>,
    journal: Arc<Journal>,
    jobs: usize,
    build_id: BuildId,
    scratch_root: PathBuf,
    policy: FailurePolicy,
    cancel: CancelToken,
    driver: Option<Arc<dyn ToolDriver>>,
    jobserver: Option<Arc<Jobserver>>,
    state: Option<StateStore>,
    forced: BTreeSet<ActionId>,
    /// The resource pool (HM-41): when set, an action starts only while
    /// its declared weight fits the free CPU and memory budgets.
    pool: Option<ResourcePool>,
    /// The explicit recorded costs (HM-41): id to milliseconds, overlaying
    /// the state store's `cost_ms`; they drive the critical-path priority.
    cost_history: BTreeMap<ActionId, u64>,
    /// The tie-break seed (HM-41): when set, equal-priority ready actions
    /// admit in the seeded pseudo-random order; the same seed reproduces
    /// the same run.
    seed: Option<u64>,
}

impl Scheduler {
    /// Builds a scheduler over a graph. `jobs` bounds the number of
    /// concurrently running actions across the whole run (not per wave);
    /// values below 1 are raised to 1. The journal is the `hbr-events`
    /// NDJSON sink for `build_id`; `scratch_root` must already exist (the
    /// CLI creates `<cache>/tmp`, A.11) and receives the per-build
    /// scratch directory.
    #[must_use]
    pub fn new(
        graph: Arc<ActionGraph>,
        cache: Arc<dyn CacheProvider>,
        journal: Arc<Journal>,
        jobs: usize,
        build_id: BuildId,
        scratch_root: &Path,
    ) -> Self {
        Scheduler {
            graph,
            cache,
            journal,
            jobs: jobs.max(1),
            build_id,
            scratch_root: scratch_root.to_path_buf(),
            policy: FailurePolicy::KeepGoing,
            cancel: CancelToken::new(),
            driver: None,
            jobserver: None,
            state: None,
            forced: BTreeSet::new(),
            pool: None,
            cost_history: BTreeMap::new(),
            seed: None,
        }
    }

    /// Persists per-repo action-record state (HM-15, A.11): the run loads
    /// `.hobereau/state/graph.v1` before scheduling (the rebuild reasons
    /// derive from it), rewrites it after the run — dropping the records
    /// of actions the graph no longer contains — and journals a
    /// [`Reason`] for every executed action. Corrupt state is discarded
    /// with a diagnostic and rebuilt from the cache (A4), never trusted.
    #[must_use]
    pub fn with_state(mut self, state: StateStore) -> Self {
        self.state = Some(state);
        self
    }

    /// Forces the listed actions onto this build: their cache lookups are
    /// skipped entirely, they always run, and they journal
    /// [`Reason::Forced`] (HM-15 scope). Everything else is untouched.
    #[must_use]
    pub fn with_forced(mut self, ids: impl IntoIterator<Item = ActionId>) -> Self {
        self.forced.extend(ids);
        self
    }

    /// Sets the failure policy (default [`FailurePolicy::KeepGoing`]).
    #[must_use]
    pub fn with_policy(mut self, policy: FailurePolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Shares a cancellation token with the caller: cancelling it stops
    /// the ready queue and kills the registered child process groups of
    /// live runs (A4). Without this builder the run owns a private token
    /// that nothing external cancels.
    #[must_use]
    pub fn with_cancel(mut self, cancel: CancelToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// Overrides the driver every action sees in its [`ExecCtx`]. By
    /// default the scheduler constructs a `RealDriver`; when a jobserver
    /// is attached (see [`Scheduler::with_jobserver`]) the default driver
    /// brackets every spawn with a jobslot.
    #[must_use]
    pub fn with_driver(mut self, driver: Arc<dyn ToolDriver>) -> Self {
        self.driver = Some(driver);
        self
    }

    /// Attaches a GNU jobserver (fifo style). The default driver then
    /// brackets every child spawn with a jobslot, so jobserver-aware
    /// children (make, swift-driver) do not oversubscribe the build.
    #[must_use]
    pub fn with_jobserver(mut self, jobserver: Arc<Jobserver>) -> Self {
        self.jobserver = Some(jobserver);
        self
    }

    /// Caps the CPU and memory the concurrently running actions may claim
    /// (HM-41 A4): an action starts only while its declared
    /// [`ActionWeight`] fits the free budgets, on top of the `--jobs`
    /// bound. An action whose weight exceeds the pool's total capacity
    /// refuses the whole run (`HBR-0213`) before anything executes — the
    /// scheduler never starts a build it could not finish.
    #[must_use]
    pub fn with_pool(mut self, pool: ResourcePool) -> Self {
        self.pool = Some(pool);
        self
    }

    /// Supplies recorded costs (HM-41 A3): id to milliseconds, overlaying
    /// the state store's `cost_ms`. The critical-path priority is built
    /// from the recorded costs; actions without history keep their
    /// `cost_hint`.
    #[must_use]
    pub fn with_cost_history(mut self, costs: impl IntoIterator<Item = (ActionId, u64)>) -> Self {
        self.cost_history.extend(costs);
        self
    }

    /// Seeds the tie-break policy (HM-41 scope: "Seeded deterministic
    /// scheduler for tests exploring interleavings"): equal-priority ready
    /// actions admit in the seeded pseudo-random order. The same seed
    /// reproduces the same admission sequence; different seeds explore
    /// different valid interleavings. Without a seed the HM-13
    /// deterministic tie-break (smallest id first) applies.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// The deterministic ready-queue order without executing anything
    /// (HM-13 Performance: the "dry schedule" pass). The order is the
    /// exact order `--jobs 1` executes in: highest critical path first,
    /// ties by smallest action id. HM-41: the critical-path priority is
    /// built from the recorded cost history — the attached
    /// [`StateStore`]'s `cost_ms` records overlayed by
    /// [`Scheduler::with_cost_history`] — falling back to `cost_hint`
    /// where nothing was recorded. State-load diagnostics are
    /// observational and dropped here (the run path reports them).
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError`] (`HBR-0201`/`HBR-0202`/`HBR-0205`)
    /// when the graph is invalid.
    pub fn dry_schedule(&self) -> GraphResult<Vec<ActionId>> {
        self.graph.validate()?;
        let history = self.merged_history();
        let mut plan = self.plan(&history);
        let mut ready: BTreeSet<ReadyEntry> = plan.roots();
        let mut order = Vec::with_capacity(self.graph.len());
        while let Some(entry) = ready.pop_first() {
            unlock_dependents(&mut plan, &entry.id, &mut ready);
            order.push(entry.id);
        }
        Ok(order)
    }

    /// Runs the whole DAG (keep-going by default: failed actions do not
    /// abort the run; their diagnostics surface in the [`RunReport`]).
    /// The per-build scratch directory (`<scratch-root>/<build-id>`, A.11)
    /// is created up front; actions and cache materialization write into
    /// it. Cancellation (through [`Scheduler::with_cancel`]) stops the
    /// ready queue, kills the registered process groups of live runs and
    /// counts the interrupted actions in [`RunReport::cancelled`].
    /// HM-41: expansion points grow the live graph after they settle
    /// (A1), the [`ResourcePool`] caps the concurrent CPU and memory
    /// claims (A4), and the recorded cost history drives the
    /// critical-path priority (A3).
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError`] (`HBR-0201`/`HBR-0202`/`HBR-0205`)
    /// when the graph is invalid — before any action runs; `HBR-0207`
    /// when the scratch directory cannot be created; `HBR-0213` when an
    /// action's declared weight exceeds the resource pool's total
    /// capacity.
    ///
    /// # Panics
    ///
    /// Panics only on planning assertions that a validated graph makes
    /// unreachable (waves referencing unadded actions) or a poisoned
    /// completion channel, neither of which can happen after
    /// [`ActionGraph::validate`].
    pub async fn run(self) -> GraphResult<RunReport> {
        Ok(self
            .run_inner(RunMode::All)
            .await?
            .into_run()
            .expect("the All mode always produces a run report"))
    }

    /// Resolves the dynamic part of the graph (HM-41 scope:
    /// "`--resolve-dynamic` runs scan actions only"): executes exactly the
    /// expansion points and their transitive dependency closure — through
    /// the same cache, journal, resource-pool and cancellation machinery
    /// as [`Scheduler::run`] — validates each settled point's expansion
    /// batch and collects it without running it. Actions outside the
    /// closure are never considered ([`ResolveReport::ignored`]); the
    /// caller renders or persists the resolved graph from the report.
    ///
    /// # Errors
    ///
    /// The same upfront errors as [`Scheduler::run`] (invalid graph,
    /// scratch io, resource overweight).
    ///
    /// # Panics
    ///
    /// Panics only on the mode-report assertion (unreachable — the
    /// resolve mode always produces a resolve report) and a poisoned
    /// completion channel, neither of which can happen after
    /// [`ActionGraph::validate`].
    pub async fn resolve_dynamic(self) -> GraphResult<ResolveReport> {
        Ok(self
            .run_inner(RunMode::ResolveDynamic)
            .await?
            .into_resolve()
            .expect("the resolve mode always produces a resolve report"))
    }

    /// The single run engine behind [`Scheduler::run`] and
    /// [`Scheduler::resolve_dynamic`]: one loop, two admission policies
    /// (the full graph, or the scan closure only) and two report shapes.
    /// The phases live in [`Scheduler::prepare`], [`Scheduler::admit`],
    /// [`Scheduler::process_completion`] and [`Scheduler::finalize`].
    async fn run_inner(self, mode: RunMode) -> GraphResult<FinalReport> {
        let setup = self.prepare(mode)?;
        let RunSetup {
            closure,
            expansion_points,
            driver,
            scratch_dir,
            previous_records,
            state_notes,
            completions_tx,
            mut completions_rx,
            loop_state: mut state,
            total,
        } = setup;
        let mut report = MatchReport {
            build_id: self.build_id.as_str().to_owned(),
            ran: 0,
            cached: 0,
            skipped: 0,
            failed: 0,
            cancelled: 0,
            diagnostics: Vec::new(),
            expansions: BTreeMap::new(),
        };
        let admission = Admission {
            mode,
            closure: &closure,
        };
        let refs = EngineRefs {
            driver: &driver,
            scratch_dir: &scratch_dir,
            previous_records: &previous_records,
            completions: &completions_tx,
        };
        loop {
            if !state.stopping && self.cancel.is_cancelled() {
                state.stopping = true;
                self.release_blocked_clients(&mut report);
            }
            self.admit(&mut state, &refs, &admission);
            if state.running == 0 {
                break;
            }
            let completion = completions_rx
                .recv()
                .await
                .expect("every live task holds its completion sender");
            self.process_completion(completion, &mut state, &mut report, &admission);
        }

        // Never-started actions: their dependencies failed (or were
        // themselves never started), or the run aborted before their
        // turn. In resolve mode the closure's own never-started members
        // are the skipped set; everything outside the closure was ignored.
        let accounted = report.ran + report.cached + report.failed + report.cancelled;
        report.skipped = match mode {
            RunMode::All => (total + state.expanded_total).saturating_sub(accounted),
            RunMode::ResolveDynamic => closure.len().saturating_sub(accounted),
        };
        self.finalize(&state, &previous_records, state_notes, &mut report);
        Ok(FinalReport {
            report,
            mode,
            expansion_points,
            ignored: state.ignored,
        })
    }

    /// Validates the graph, refuses over-capacity pools, creates the
    /// scratch directory, loads the record state, materializes the driver
    /// and derives the planning data — everything before the loop.
    fn prepare(&self, mode: RunMode) -> GraphResult<RunSetup> {
        self.graph.validate()?;
        let history = self.merged_history();
        let plan = self.plan(&history);
        // HM-41 (fail-closed): an action whose declared weight exceeds the
        // pool's total capacity could never start — refuse the build
        // before anything runs instead of deadlocking the pool.
        if let Some(pool) = &self.pool {
            let accounting = ResourceAccounting::new(*pool);
            for action in self.graph.actions() {
                let weight = action.weight();
                if accounting.over_capacity(weight) {
                    return Err(GraphError::ResourceOverweight {
                        detail: format!(
                            "{} declares {} cpu slots and {} MiB against a pool of {} slots and {} MiB",
                            action.id(),
                            weight.cpu,
                            weight.mem_mb,
                            pool.cpu_slots,
                            pool.memory_mb
                        ),
                    });
                }
            }
        }
        let total = self.graph.len();
        let scratch_dir = self.scratch_root.join(self.build_id.as_str());
        std::fs::create_dir_all(&scratch_dir).map_err(|error| {
            crate::error::GraphError::Scratch {
                detail: format!("cannot create {}: {error}", scratch_dir.display()),
            }
        })?;
        // HM-15: load the per-repo records before scheduling. Corrupt or
        // schema-mismatched state is discarded with a diagnostic (A4) and
        // the build proceeds — the records are rebuilt from what the cache
        // and the actions actually produce, never trusted.
        let (previous_records, state_notes) = self.load_state();
        let driver = self.materialize_driver();
        let (completions_tx, completions_rx) = mpsc::unbounded_channel::<Completion>();

        // HM-41 scope (--resolve-dynamic): the resolve set is the
        // expansion points plus their transitive dependencies. Everything
        // else is ignored, never admitted.
        let closure: BTreeSet<ActionId> = match mode {
            RunMode::All => BTreeSet::new(),
            RunMode::ResolveDynamic => self.scan_closure(),
        };
        let ready: BTreeSet<ReadyEntry> = plan
            .roots()
            .into_iter()
            .filter(|entry| match mode {
                RunMode::All => true,
                RunMode::ResolveDynamic => closure.contains(&entry.id),
            })
            .collect();
        Ok(RunSetup {
            closure,
            expansion_points: self.graph.expansion_points(),
            driver,
            scratch_dir,
            previous_records,
            state_notes,
            completions_tx,
            completions_rx,
            total,
            loop_state: LoopState {
                plan,
                ready,
                settled: BTreeMap::new(),
                completed: BTreeSet::new(),
                dynamic: BTreeMap::new(),
                resources: self.pool.map(ResourceAccounting::new),
                expanded_total: 0,
                ignored: 0,
                running: 0,
                stopping: false,
            },
        })
    }

    /// One admission pass: pops ready entries in priority order and
    /// spawns everything that fits both bounds (`--jobs` and, HM-41, the
    /// resource pool); actions that do not fit stay ready for the next
    /// pass (resources free up as completions release theirs), and
    /// resolve-mode actions outside the closure are ignored, never
    /// started.
    fn admit(&self, state: &mut LoopState, refs: &EngineRefs<'_>, admission: &Admission<'_>) {
        let spawn_env = SpawnEnv {
            driver: refs.driver,
            scratch_dir: refs.scratch_dir,
            settled: &state.settled,
            previous_records: refs.previous_records,
        };
        let mut deferred = Vec::new();
        while !state.stopping && state.running < self.jobs {
            let Some(entry) = state.ready.pop_first() else {
                break;
            };
            if let RunMode::ResolveDynamic = admission.mode
                && !admission.closure.contains(&entry.id)
            {
                state.ignored += 1;
                continue;
            }
            let action = action_for(&entry.id, &self.graph, &state.dynamic)
                .expect("the ready queue only references added actions");
            let weight = action.weight();
            if let Some(accounting) = state.resources.as_mut() {
                if !accounting.fits(weight) {
                    deferred.push(entry);
                    continue;
                }
                accounting.acquire(weight);
            }
            state.running += 1;
            self.spawn(action, weight, &spawn_env, refs.completions);
        }
        state.ready.extend(deferred);
    }

    /// One settled action: release its resources, reclassify
    /// cancellation, validate and absorb (or collect) its expansion batch
    /// before the verdict is counted, count the verdict, settle the
    /// production, unlock the dependents and apply the fail-fast policy.
    fn process_completion(
        &self,
        completion: Completion,
        state: &mut LoopState,
        report: &mut MatchReport,
        admission: &Admission<'_>,
    ) {
        state.running -= 1;
        if let Some(accounting) = state.resources.as_mut() {
            accounting.release(completion.weight);
        }

        let mut outcome = completion.outcome;
        // A failure that happened because the tool was killed by a
        // cancellation sweep (or a fail-fast abort already in
        // flight) is a cancellation, not an action bug.
        if matches!(outcome.verdict, Verdict::Failed(_)) && self.cancel.is_cancelled() {
            outcome.verdict = Verdict::Cancelled;
        }
        // HM-41 A1: validate the expansion batch before the verdict is
        // counted — a rejected batch fails the expansion point (its
        // diagnostic names the violated invariant) and its dependents
        // never start, exactly like a failed action.
        let mut validated_batch: Option<Vec<Arc<dyn Action>>> = None;
        if matches!(outcome.verdict, Verdict::Cached | Verdict::Ran)
            && !outcome.expansion.is_empty()
        {
            let batch = std::mem::take(&mut outcome.expansion);
            match validate_expansion(&self.graph, &state.dynamic, &batch)
                .and_then(|()| self.check_batch_capacity(&batch))
            {
                Ok(()) => validated_batch = Some(batch),
                Err(error) => {
                    let diagnostic = error.diagnostic();
                    self.journal.emit(Event::Diagnostic {
                        action_id: completion.id.to_string(),
                        code: diagnostic.code().to_string(),
                        message: diagnostic.message().to_owned(),
                    });
                    outcome.verdict = Verdict::Failed(diagnostic);
                }
            }
        }
        match &outcome.verdict {
            Verdict::Cached => report.cached += 1,
            Verdict::Ran => report.ran += 1,
            Verdict::Cancelled => report.cancelled += 1,
            Verdict::Failed(diagnostic) => {
                report.failed += 1;
                report.diagnostics.push(diagnostic.clone());
            }
        }
        report.diagnostics.extend(outcome.notes);

        // Record the production before unlocking dependents, so a
        // newly ready action re-keys from every settled producer (the
        // constructive-trace invariant).
        if matches!(outcome.verdict, Verdict::Cached | Verdict::Ran) {
            state.completed.insert(completion.id.clone());
            if let Some(produced) = outcome.produced.take() {
                state.settled.insert(completion.id.clone(), produced);
            }
            if let Some(batch) = validated_batch {
                let batch_ids: Vec<ActionId> = batch.iter().map(|action| action.id()).collect();
                match admission.mode {
                    RunMode::All => {
                        let newcomers = state.plan.absorb(&batch, &state.completed);
                        for action in batch {
                            state.dynamic.insert(action.id(), action);
                        }
                        state.expanded_total += batch_ids.len();
                        report.expansions.insert(completion.id.clone(), batch_ids);
                        state.ready.extend(newcomers);
                    }
                    RunMode::ResolveDynamic => {
                        report.expansions.insert(completion.id.clone(), batch_ids);
                    }
                }
                self.journal.emit(Event::ActionExpanded {
                    action_id: completion.id.to_string(),
                    expanded: report
                        .expansions
                        .get(&completion.id)
                        .into_iter()
                        .flatten()
                        .map(ToString::to_string)
                        .collect(),
                });
            }
            unlock_dependents(&mut state.plan, &completion.id, &mut state.ready);
        }
        if !state.stopping
            && matches!(outcome.verdict, Verdict::Failed(_))
            && self.policy == FailurePolicy::FailFast
        {
            state.stopping = true;
            let cancel = self.cancel.cancel();
            report.diagnostics.extend(cancel.errors);
            self.release_blocked_clients(report);
        }
    }

    /// The run-end bookkeeping: the HM-15 record rewrite (GC on save) and
    /// cache persistence, then the observational diagnostics (state
    /// discards, journal write failures).
    fn finalize(
        &self,
        state: &LoopState,
        previous_records: &BTreeMap<ActionId, ActionRecord>,
        state_notes: Vec<Diagnostic>,
        report: &mut MatchReport,
    ) {
        // HM-15: rewrite the record set (GC on save) and persist the
        // provider's observational state (the stat pass of the next
        // no-change rebuild, A2).
        self.persist_state(&state.settled, previous_records, &state.dynamic, report);
        self.cache.persist();

        // State-load diagnostics (A4 discards) are observational notes on
        // the run, then the journal write failures (observational too;
        // drained once at the end — the writer thread may lag behind the
        // emits during the run).
        report.diagnostics.extend(state_notes);
        report.diagnostics.extend(
            self.journal
                .take_write_errors()
                .into_iter()
                .map(|error| error.diagnostic()),
        );
    }

    /// The transitive dependency closure of the graph's expansion points
    /// (the `--resolve-dynamic` run set): the points themselves plus
    /// everything they (transitively) depend on. Call only after
    /// [`ActionGraph::validate`].
    fn scan_closure(&self) -> BTreeSet<ActionId> {
        let mut closure: BTreeSet<ActionId> = self.graph.expansion_points().into_iter().collect();
        let mut queue: Vec<ActionId> = closure.iter().cloned().collect();
        while let Some(id) = queue.pop() {
            let Some(action) = self.graph.get(&id) else {
                continue;
            };
            for dep in action.deps() {
                if closure.insert(dep.clone()) {
                    queue.push(dep.clone());
                }
            }
        }
        closure
    }

    /// The merged recorded cost history (HM-41 A3): the attached state
    /// store's `cost_ms` records first, overlaid by the explicit
    /// [`Scheduler::with_cost_history`] entries. Zero costs are history's
    /// "unknown" and never overlay.
    fn merged_history(&self) -> BTreeMap<ActionId, u64> {
        let mut history: BTreeMap<ActionId, u64> = BTreeMap::new();
        if let Some(state) = &self.state {
            for (id, record) in state.load().records {
                if record.cost_ms > 0 {
                    history.insert(id, record.cost_ms);
                }
            }
        }
        for (id, cost) in &self.cost_history {
            if *cost > 0 {
                history.insert(id.clone(), *cost);
            }
        }
        history
    }

    /// The HM-41 batch capacity gate: every batch action must fit the
    /// pool's total capacity, like the upfront graph check.
    fn check_batch_capacity(&self, batch: &[Arc<dyn Action>]) -> Result<(), GraphError> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let accounting = ResourceAccounting::new(*pool);
        for action in batch {
            let weight = action.weight();
            if accounting.over_capacity(weight) {
                return Err(GraphError::ResourceOverweight {
                    detail: format!(
                        "{} declares {} cpu slots and {} MiB against a pool of {} slots and {} MiB",
                        action.id(),
                        weight.cpu,
                        weight.mem_mb,
                        pool.cpu_slots,
                        pool.memory_mb
                    ),
                });
            }
        }
        Ok(())
    }

    /// The HM-15 state load: the records the previous build persisted plus
    /// the diagnostics of any discard (A4). No store attached: an empty
    /// record set, no notes.
    fn load_state(&self) -> (BTreeMap<ActionId, ActionRecord>, Vec<Diagnostic>) {
        let Some(state) = &self.state else {
            return (BTreeMap::new(), Vec::new());
        };
        let load = state.load();
        (load.records, load.diagnostics)
    }

    /// The HM-15 run-end state rewrite: the settled actions' fresh records
    /// overlay the loaded ones, and the save drops every record the graph
    /// no longer contains (state GC on save). HM-41: the dynamically
    /// expanded actions persist their records too. A failed save is an
    /// observational note: stale state only costs reasons, never
    /// correctness.
    fn persist_state(
        &self,
        settled: &BTreeMap<ActionId, Produced>,
        previous_records: &BTreeMap<ActionId, ActionRecord>,
        dynamic: &BTreeMap<ActionId, Arc<dyn Action>>,
        report: &mut MatchReport,
    ) {
        let Some(state) = &self.state else {
            return;
        };
        let mut final_records: BTreeMap<ActionId, ActionRecord> = BTreeMap::new();
        let all = self
            .graph
            .actions()
            .iter()
            .cloned()
            .chain(dynamic.values().cloned())
            .collect::<Vec<_>>();
        for action in all {
            let id = action.id();
            if let Some(produced) = settled.get(&id) {
                if let Some(record) = &produced.record {
                    final_records.insert(id, record.clone());
                }
            } else if let Some(record) = previous_records.get(&id) {
                final_records.insert(id, record.clone());
            }
        }
        if let Err(error) = state.save(&final_records) {
            report.diagnostics.push(error.diagnostic());
        }
    }

    /// Spawns one scheduled task: the action runs on the blocking pool
    /// with the full [`ExecCtx`] (scratch dir, driver, sink, cancel), and
    /// its completion returns to the run loop over the channel. The
    /// action's declared [`ActionInput::Output`] dependencies are resolved
    /// against `settled` here — the moment the task starts, every producer
    /// it depends on has settled (HM-15 constructive traces) — and the
    /// action's previous record snapshot rides along for the rebuild
    /// reason.
    fn spawn(
        &self,
        action: Arc<dyn Action>,
        weight: ActionWeight,
        env: &SpawnEnv<'_>,
        completions: &mpsc::UnboundedSender<Completion>,
    ) {
        let id = action.id();
        let dep_outputs = dep_outputs_for(&action, env.settled);
        let previous = env.previous_records.get(&id).cloned();
        let forced = self.forced.contains(&id);
        let exec = ExecEnv {
            cache: Arc::clone(&self.cache),
            journal: Arc::clone(&self.journal),
            driver: Arc::clone(env.driver),
            cancel: self.cancel.clone(),
            build_id: self.build_id.as_str().to_owned(),
            scratch_dir: env.scratch_dir.to_path_buf(),
        };
        let completions = completions.clone();
        tokio::task::spawn(async move {
            let outcome = execute(action, exec, dep_outputs, previous, forced).await;
            // The completion carries the action's id: the run loop uses
            // it to unlock dependents — and its weight, to release the
            // resource pool (HM-41).
            let _ = completions.send(Completion {
                id,
                weight,
                outcome,
            });
        });
    }

    /// The default driver: a plain `RealDriver`, or one that brackets
    /// every spawn with a jobserver jobslot. An explicit
    /// [`Scheduler::with_driver`] override wins (the caller then owns
    /// jobserver wiring itself).
    fn materialize_driver(&self) -> Arc<dyn ToolDriver> {
        if let Some(driver) = &self.driver {
            return Arc::clone(driver);
        }
        if let Some(jobserver) = &self.jobserver {
            return Arc::new(RealDriver::with_token_source(Arc::new(jobserver.client())));
        }
        Arc::new(RealDriver::new())
    }

    /// Writes enough tokens into the jobserver FIFO to release clients
    /// blocked in `acquire`, so aborted tasks cannot deadlock the pool.
    /// Budget inflation is harmless after an abort.
    fn release_blocked_clients(&self, report: &mut MatchReport) {
        if let Some(error) = self
            .jobserver
            .as_ref()
            .and_then(|jobserver| jobserver.wake_all(self.jobs).err())
        {
            report.diagnostics.push(error.diagnostic());
        }
    }

    /// Derives the planning data: indegrees, reverse edges and the
    /// critical-path priority — the longest downstream chain of recorded
    /// costs (HM-41 A3: `history` overlays `cost_hint` where a recorded
    /// cost exists). Call only after [`ActionGraph::validate`].
    fn plan(&self, history: &BTreeMap<ActionId, u64>) -> Plan {
        let mut indegree: BTreeMap<ActionId, usize> = BTreeMap::new();
        let mut dependents: BTreeMap<ActionId, Vec<ActionId>> = BTreeMap::new();
        for action in self.graph.actions() {
            indegree.insert(action.id(), action.deps().len());
            for dep in action.deps() {
                dependents.entry(dep.clone()).or_default().push(action.id());
            }
        }
        // Longest downstream chain, computed from the leaves backwards
        // (the waves are topological, so reversed iteration sees every
        // dependent before its dependency). The cost of each action is
        // its recorded duration when history holds one, its `cost_hint`
        // otherwise.
        let mut critical_path: BTreeMap<ActionId, u64> = self
            .graph
            .actions()
            .iter()
            .map(|action| {
                let cost = history
                    .get(&action.id())
                    .copied()
                    .filter(|cost| *cost > 0)
                    .unwrap_or_else(|| action.cost_hint());
                (action.id(), cost)
            })
            .collect();
        let waves = self
            .graph
            .waves()
            .expect("the graph was validated before planning");
        for wave in waves.iter().rev() {
            for id in wave {
                let best_dependent = dependents
                    .get(id)
                    .into_iter()
                    .flatten()
                    .map(|dependent| critical_path[dependent])
                    .max()
                    .unwrap_or(0);
                let hint = self
                    .graph
                    .get(id)
                    .expect("waves only reference added actions")
                    .cost_hint();
                let cost = history
                    .get(id)
                    .copied()
                    .filter(|cost| *cost > 0)
                    .unwrap_or(hint);
                critical_path.insert(id.clone(), cost.saturating_add(best_dependent));
            }
        }
        Plan {
            critical_path,
            dependents,
            indegree,
            seed: self.seed,
        }
    }
}

/// Unlocks the dependents of a successfully settled action: decrements
/// their indegrees and admits the newly ready ones.
fn unlock_dependents(plan: &mut Plan, id: &ActionId, ready: &mut BTreeSet<ReadyEntry>) {
    for dependent in plan.dependents.get(id).into_iter().flatten() {
        let count = plan
            .indegree
            .get_mut(dependent)
            .expect("dependents reference known ids");
        *count -= 1;
        if *count == 0 {
            ready.insert(ReadyEntry::new(
                plan.critical_path[dependent],
                dependent,
                plan.seed,
            ));
        }
    }
}

/// Resolves an id to its action across the base graph and the dynamically
/// expanded set (HM-41): the ready queue references both.
fn action_for(
    id: &ActionId,
    graph: &ActionGraph,
    dynamic: &BTreeMap<ActionId, Arc<dyn Action>>,
) -> Option<Arc<dyn Action>> {
    if let Some(action) = graph.get(id) {
        return Some(Arc::clone(action));
    }
    dynamic.get(id).cloned()
}

/// Validates one expansion batch (HM-41 A1: "expanded actions obey cycle
/// and output-conflict validation") by building the union graph — base
/// actions, the already-absorbed expansions, the batch — and running the
/// HM-12 invariants over it: duplicate ids, unknown dependencies, output
/// conflicts and cycles all reject the whole batch with the registered
/// diagnostic.
fn validate_expansion(
    graph: &ActionGraph,
    dynamic: &BTreeMap<ActionId, Arc<dyn Action>>,
    batch: &[Arc<dyn Action>],
) -> Result<(), GraphError> {
    let mut union = ActionGraph::new();
    for action in graph.actions() {
        union.add(Arc::clone(action))?;
    }
    for action in dynamic.values() {
        union.add(Arc::clone(action))?;
    }
    for action in batch {
        union.add(Arc::clone(action))?;
    }
    union.validate()
}

/// The `ActionInput::Output` dependencies of `action`, resolved against
/// the settled producers' output digests (HM-15). A producer without a
/// known digest (a provider that reports none) is skipped, so its
/// dependent keeps the HM-13 declared-key behavior instead of guessing.
/// Sorted by `(producer, slot)` for a deterministic fold.
fn dep_outputs_for(
    action: &Arc<dyn Action>,
    settled: &BTreeMap<ActionId, Produced>,
) -> Vec<DepOutput> {
    let mut outputs = Vec::new();
    for input in action.inputs() {
        if let ActionInput::Output {
            action: producer,
            slot,
        } = input
            && let Some(produced) = settled.get(&producer)
            && let Some(digest) = produced.digest
        {
            outputs.push(DepOutput::new(producer.as_str(), slot, digest));
        }
    }
    outputs.sort_by(|left, right| {
        left.action
            .cmp(&right.action)
            .then_with(|| left.slot.cmp(&right.slot))
    });
    outputs
}

/// The record a settled action leaves behind (HM-15): the declared
/// identity, the trace preimage's inputs and fingerprints, the dependency
/// output digests, the output digest — and the observed duration (HM-41:
/// the recorded cost history the next build's critical-path priority is
/// built from).
fn build_record(
    action: &Arc<dyn Action>,
    declared_key: &ActionKey,
    trace: Option<&KeyPreimage>,
    dep_outputs: &[DepOutput],
    digest: Option<Digest>,
    cost_ms: u64,
) -> ActionRecord {
    let mut record = match trace {
        Some(trace) => ActionRecord::from_trace(&action.id(), declared_key, trace, dep_outputs),
        None => ActionRecord::from_declared(&action.id(), declared_key),
    };
    record.output_digest = digest.map(|digest| digest.to_hex()).unwrap_or_default();
    record.cost_ms = cost_ms;
    record
}

/// The miss outcome: derive and journal the rebuild reason (HM-15 A3),
/// journal the cache miss (unless forced — no cache was consulted), then
/// run the action.
async fn miss_outcome(
    env: &ExecEnv,
    action: Arc<dyn Action>,
    trace: Option<&KeyPreimage>,
    dep_outputs: &[DepOutput],
    previous: Option<ActionRecord>,
    forced: bool,
) -> Outcome {
    let id = action.id();
    let declared = action.key();
    let key = match trace {
        Some(trace) => trace.key(),
        None => declared.clone(),
    };
    let forced_reason = forced.then_some(Reason::Forced);
    let dep_triples: Vec<(String, u32, String)> = dep_outputs
        .iter()
        .map(|output| (output.action.clone(), output.slot, output.digest.to_hex()))
        .collect();
    let key_text = key.to_string();
    let reason = forced_reason.unwrap_or_else(|| {
        Reason::derive(
            previous.as_ref(),
            declared.to_string().as_str(),
            trace,
            &dep_triples,
        )
        .unwrap_or_else(|| {
            if env.cache.manifest_candidates(&key) > 0 {
                Reason::ManifestMiss
            } else {
                Reason::CacheMiss
            }
        })
    });
    journal_reason(env, &id, &reason);
    if !forced {
        env.journal.emit(Event::CacheMiss {
            action_id: id.to_string(),
            key: key_text.clone(),
            tier: CacheTier::Local,
        });
    }
    env.journal.emit(Event::ActionStart {
        action_id: id.to_string(),
        domain: key.domain().to_string(),
        key: key_text.clone(),
        deps: {
            let mut deps: Vec<String> = action.deps().iter().map(ToString::to_string).collect();
            deps.sort();
            deps
        },
    });
    // HM-109: the typed preimage rides the run path right after its
    // `action_start`, so the cache-miss doctor can name the differing
    // preimage field between consecutive keys of the same action id (A2)
    // and detect absolute-path leakage with the argv index (A4). Only
    // two-level actions carry one: single-level keys have no observable
    // preimage behind the HM-13 seam.
    if let Some(trace) = trace {
        env.journal.emit(Event::KeyPreimage {
            action_id: id.to_string(),
            key: key_text,
            preimage: trace.explain().value().clone(),
        });
    }

    let ctx = ExecCtx {
        build_id: env.build_id.clone(),
        scratch_dir: env.scratch_dir.clone(),
        driver: Arc::clone(&env.driver),
        sink: Arc::clone(&env.journal) as Arc<dyn EventSink>,
        cancel: env.cancel.clone(),
    };
    let blocking_value = Arc::clone(&action);
    let blocking = move || {
        let started = Instant::now();
        let run = blocking_value.run(&ctx);
        let dur_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        (run, dur_ms)
    };
    let result = tokio::task::spawn_blocking(blocking).await;

    match result {
        Ok((Ok(output), dur_ms)) => {
            let mut outcome = ran_or_recorded(env, &action, &id, &key, trace, &output, dur_ms);
            if matches!(outcome.verdict, Verdict::Ran) {
                outcome.produced = Some(Produced {
                    digest: Some(Digest::of_bytes(&output.payload)),
                    record: Some(build_record(
                        &action,
                        &declared,
                        trace,
                        dep_outputs,
                        Some(Digest::of_bytes(&output.payload)),
                        dur_ms,
                    )),
                });
                // HM-41 A1: an expansion point expands after it settles —
                // the batch derives from the settled state, identically
                // on the run and the cache-hit path.
                if action.may_expand() {
                    let ctx = ExecCtx {
                        build_id: env.build_id.clone(),
                        scratch_dir: env.scratch_dir.clone(),
                        driver: Arc::clone(&env.driver),
                        sink: Arc::clone(&env.journal) as Arc<dyn EventSink>,
                        cancel: env.cancel.clone(),
                    };
                    outcome.expansion = action.expand(&ctx);
                }
            }
            outcome
        }
        Ok((Err(diagnostic), _dur_ms)) => failed_outcome(env, &id, diagnostic),
        Err(join_error) => panic_outcome(env, &id, &join_error),
    }
}

fn journal_reason(env: &ExecEnv, id: &ActionId, reason: &Reason) {
    let (token, old_digest, new_digest, dep_action) = match reason {
        Reason::InputChanged { token, old, new } => (
            Some(token.clone()),
            Some(old.clone()),
            Some(new.clone()),
            None,
        ),
        Reason::DepOutputChanged { action } => (None, None, None, Some(action.clone())),
        _ => (None, None, None, None),
    };
    env.journal.emit(Event::ActionReason {
        action_id: id.to_string(),
        reason: reason.kind().to_owned(),
        detail: reason.to_string(),
        token,
        old_digest,
        new_digest,
        dep_action,
    });
}

/// Executes one action: cancel check → forced bypass or constructive-trace
/// re-key (HM-15) → cache resolve (HM-14 two-level when the action exposes
/// its preimage, single-level otherwise) with materialization → run on the
/// blocking pool → depfile record + CAS store — with a typed journal event
/// per state change, including the rebuild reason of every executed action
/// (HM-15 A3).
async fn execute(
    action: Arc<dyn Action>,
    env: ExecEnv,
    dep_outputs: Vec<DepOutput>,
    previous: Option<ActionRecord>,
    forced: bool,
) -> Outcome {
    let id = action.id();
    // HM-15: a dependent's key is built from the output digests of its
    // dependencies (constructive traces). The declared `key()` stays the
    // action's stable identity; the trace key extends its preimage with
    // the settled producers' digests, so early cutoff holds by
    // construction — a byte-identical producer output re-keys the
    // dependent to the same key, a changed one re-keys it away.
    let trace = action
        .preimage()
        .map(|preimage| preimage.with_dep_outputs(dep_outputs.iter().cloned()));
    let declared = action.key();
    let key = match &trace {
        Some(trace) => trace.key(),
        None => declared.clone(),
    };

    if env.cancel.is_cancelled() {
        return Outcome {
            verdict: Verdict::Cancelled,
            notes: Vec::new(),
            produced: None,
            expansion: Vec::new(),
        };
    }

    // HM-14: an action that exposes its preimage resolves through the
    // two-level lookup (pre-key → verified discovered-input manifest →
    // concrete key); every other action keeps the HM-13 single-level seam.
    // The lookup key is the HM-15 trace key: the manifest level and the
    // single-level fallback both key on it, so a dependent's outputs are
    // cached under a key that already accounts for its producers.
    let resolved = if forced {
        ResolvedKey::Miss
    } else {
        match &trace {
            Some(trace) => env.cache.resolve(&key, trace),
            None => match env.cache.lookup(&key) {
                CacheLookup::Hit => ResolvedKey::Hit(key.clone()),
                CacheLookup::Miss => ResolvedKey::Miss,
            },
        }
    };

    // Journal events carry the lookup key: the trace key already folds in
    // the producers' digests, and cache hits additionally name the
    // concrete key their output came from.
    match resolved {
        ResolvedKey::Hit(concrete) => {
            // Materialize before reporting the hit, so the rest of the
            // build observes the cached outputs (HM-13: "materialize
            // outputs"). The tier is local until the remote tiers land
            // (HM-97+).
            match env.cache.materialize(&concrete, &env.scratch_dir) {
                Ok(()) => {
                    // HM-64 A2: the recorded cost of the last real run
                    // rides the hit, so the profile's cache-savings sum
                    // has its data ("the cache hit proves the work is
                    // identical" — the previous cost carries forward).
                    env.journal.emit(Event::CacheHit {
                        action_id: id.to_string(),
                        key: concrete.to_string(),
                        tier: CacheTier::Local,
                        cost_ms: previous
                            .as_ref()
                            .and_then(|record| (record.cost_ms > 0).then_some(record.cost_ms)),
                    });
                    // The cached output is as good as a fresh one: the
                    // record it leaves names the current inputs and the
                    // digest it was served under (HM-15). The recorded
                    // cost of the previous build carries forward — the
                    // cache hit proves the work is identical (HM-41).
                    let digest = env.cache.output_digest(&concrete);
                    let cost_ms = previous.as_ref().map_or(0, |record| record.cost_ms);
                    let record = build_record(
                        &action,
                        &declared,
                        trace.as_ref(),
                        &dep_outputs,
                        digest,
                        cost_ms,
                    );
                    let produced = Produced {
                        digest,
                        record: Some(record),
                    };
                    let expansion = if action.may_expand() {
                        let ctx = ExecCtx {
                            build_id: env.build_id.clone(),
                            scratch_dir: env.scratch_dir.clone(),
                            driver: Arc::clone(&env.driver),
                            sink: Arc::clone(&env.journal) as Arc<dyn EventSink>,
                            cancel: env.cancel.clone(),
                        };
                        action.expand(&ctx)
                    } else {
                        Vec::new()
                    };
                    Outcome {
                        verdict: Verdict::Cached,
                        notes: drain_journal_errors(&env),
                        produced: Some(produced),
                        expansion,
                    }
                }
                Err(diagnostic) => {
                    journal_failure(&env, &id, &diagnostic);
                    Outcome {
                        verdict: Verdict::Failed(diagnostic),
                        notes: drain_journal_errors(&env),
                        produced: None,
                        expansion: Vec::new(),
                    }
                }
            }
        }
        ResolvedKey::Miss => {
            miss_outcome(
                &env,
                Arc::clone(&action),
                trace.as_ref(),
                &dep_outputs,
                previous,
                forced,
            )
            .await
        }
    }
}

/// The successful-run path (HM-14): when the action participates in the
/// two-level lookup (it exposes a preimage and declares a depfile), the
/// depfile it wrote is recorded into the manifest level and the output is
/// stored under the returned concrete key; a record failure is an
/// observational note on the *successful* run and skips storing (a lying
/// tool cannot poison the cache). Every other action stores under its
/// (HM-15 re-keyed) lookup key.
fn ran_or_recorded(
    env: &ExecEnv,
    action: &Arc<dyn Action>,
    id: &ActionId,
    key: &ActionKey,
    trace: Option<&KeyPreimage>,
    output: &ActionOutput,
    dur_ms: u64,
) -> Outcome {
    let Some(trace) = trace else {
        return ran_outcome(env, id, key, output, dur_ms);
    };
    let Some(depfile_token) = action.depfile() else {
        // A preimage without a declared depfile discovers nothing beyond
        // its declared inputs: the lookup key is the concrete key.
        return ran_outcome(env, id, key, output, dur_ms);
    };
    let depfile_text = std::fs::read_to_string(env.scratch_dir.join(depfile_token.as_path())).ok();
    match env.cache.record(key, trace, depfile_text.as_deref()) {
        Ok(concrete) => ran_outcome(env, id, &concrete, output, dur_ms),
        Err(note) => {
            let mut notes = vec![note];
            notes.extend(drain_journal_errors(env));
            // The run itself succeeded; the caller (execute) attaches the
            // Produced digest and record to a Ran verdict.
            Outcome {
                verdict: Verdict::Ran,
                notes,
                produced: None,
                expansion: Vec::new(),
            }
        }
    }
}

/// The successful-run outcome: CAS store, end event, `Ran` verdict. The
/// caller (execute) attaches the Produced digest and record on top.
fn ran_outcome(
    env: &ExecEnv,
    id: &ActionId,
    key: &ActionKey,
    output: &ActionOutput,
    dur_ms: u64,
) -> Outcome {
    if let Err(diagnostic) = env.cache.store(key, output, dur_ms) {
        journal_failure(env, id, &diagnostic);
        return Outcome {
            verdict: Verdict::Failed(diagnostic),
            notes: drain_journal_errors(env),
            produced: None,
            expansion: Vec::new(),
        };
    }
    env.journal.emit(Event::ActionEnd {
        action_id: id.to_string(),
        domain: key.domain().to_string(),
        key: key.to_string(),
        dur_ms,
    });
    Outcome {
        verdict: Verdict::Ran,
        notes: drain_journal_errors(env),
        produced: None,
        expansion: Vec::new(),
    }
}

/// The action-failure outcome: the action's own diagnostic is journalled
/// and its dependents never start.
fn failed_outcome(env: &ExecEnv, id: &ActionId, diagnostic: Diagnostic) -> Outcome {
    journal_failure(env, id, &diagnostic);
    Outcome {
        verdict: Verdict::Failed(diagnostic),
        notes: drain_journal_errors(env),
        produced: None,
        expansion: Vec::new(),
    }
}

/// The panic-in-`run` outcome: reported as HBR-0204, never as a scheduler
/// crash (HM-13 scope: "panic in an action is caught and surfaced as an
/// internal diagnostic").
fn panic_outcome(env: &ExecEnv, id: &ActionId, join_error: &tokio::task::JoinError) -> Outcome {
    let diagnostic = Diagnostic::new(
        Code::new(crate::error::codes::ACTION_PANIC),
        format!("action panicked: {id}"),
        "the action implementation panicked; fix the bug reported in the detail context",
    )
    .with_context("origin", "hbr-graph")
    .with_context("action_id", id.as_str())
    .with_context("detail", join_error.to_string());
    journal_failure(env, id, &diagnostic);
    Outcome {
        verdict: Verdict::Failed(diagnostic),
        notes: drain_journal_errors(env),
        produced: None,
        expansion: Vec::new(),
    }
}

/// Emits the `diagnostic` journal event for an action failure.
fn journal_failure(env: &ExecEnv, id: &ActionId, diagnostic: &Diagnostic) {
    env.journal.emit(Event::Diagnostic {
        action_id: id.to_string(),
        code: diagnostic.code().to_string(),
        message: diagnostic.message().to_owned(),
    });
}

/// Converts journal write failures recorded so far into observational
/// notes (`HBR-1102`), instead of crashing the scheduler.
fn drain_journal_errors(env: &ExecEnv) -> Vec<Diagnostic> {
    env.journal
        .take_write_errors()
        .into_iter()
        .map(|error| error.diagnostic())
        .collect()
}
