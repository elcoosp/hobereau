//! The DAG scheduler (HM-13, docs/ARCHITECTURE.md A.6): a ready-queue
//! under tokio with bounded `--jobs` concurrency, a [`CacheProvider`]
//! short-circuit before `run()`, a GNU jobserver for child tools,
//! fail-fast / keep-going failure policies, cooperative cancellation that
//! kills process groups, and an `hbr-events` journal of every state
//! change (ADR-0007: the journal is the event model's NDJSON sink).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use hbr_cas::ActionKey;
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};
use hbr_exec::{RealDriver, ToolDriver};
use tokio::sync::mpsc;

use crate::action::{Action, ActionId, ActionOutput, ExecCtx};
use crate::cache::{CacheLookup, CacheProvider, ResolvedKey};
use crate::cancel::CancelToken;
use crate::error::GraphResult;
use crate::graph::ActionGraph;
use crate::jobserver::Jobserver;

/// What one scheduled action yielded, plus any observational notes
/// (journal write failures) that do not change the action's own verdict.
struct Outcome {
    verdict: Verdict,
    notes: Vec<Diagnostic>,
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

/// One completion message from a scheduled task back to the run loop.
struct Completion {
    id: ActionId,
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

/// A ready-queue entry: highest critical path first, ties broken by the
/// smallest action id, so `--jobs 1` and the dry schedule are
/// deterministic (HM-13 scope).
#[derive(Debug)]
struct ReadyEntry {
    critical_path: u64,
    id: ActionId,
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
            .then_with(|| self.id.cmp(&other.id))
    }
}

impl PartialOrd for ReadyEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The planning data the scheduler derives once per run: indegrees,
/// reverse edges and the critical-path priority (A.6: "critical-path
/// priority from recorded costs" — the longest downstream chain of
/// `cost_hint`s through each action).
struct Plan {
    critical_path: BTreeMap<ActionId, u64>,
    dependents: BTreeMap<ActionId, Vec<ActionId>>,
    indegree: BTreeMap<ActionId, usize>,
}

impl Plan {
    /// The initial ready queue: every zero-indegree action, highest
    /// critical path first.
    fn roots(&self) -> BTreeSet<ReadyEntry> {
        self.indegree
            .iter()
            .filter(|(_, degree)| **degree == 0)
            .map(|(id, _)| ReadyEntry {
                critical_path: self.critical_path[id],
                id: id.clone(),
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
/// `hbr-events` journal as a typed [`Event`].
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
        }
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

    /// The deterministic ready-queue order without executing anything
    /// (HM-13 Performance: the "dry schedule" pass). The order is the
    /// exact order `--jobs 1` executes in: highest critical path first,
    /// ties by smallest action id.
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError`] (`HBR-0201`/`HBR-0202`/`HBR-0205`)
    /// when the graph is invalid.
    pub fn dry_schedule(&self) -> GraphResult<Vec<ActionId>> {
        self.graph.validate()?;
        let mut plan = self.plan();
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
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError`] (`HBR-0201`/`HBR-0202`/`HBR-0205`)
    /// when the graph is invalid — before any action runs;
    /// `HBR-0207` when the scratch directory cannot be created.
    ///
    /// # Panics
    ///
    /// Panics only on planning assertions that a validated graph makes
    /// unreachable (waves referencing unadded actions) or a poisoned
    /// completion channel, neither of which can happen after
    /// [`ActionGraph::validate`].
    pub async fn run(self) -> GraphResult<RunReport> {
        self.graph.validate()?;
        let mut plan = self.plan();
        let total = self.graph.len();
        let scratch_dir = self.scratch_root.join(self.build_id.as_str());
        std::fs::create_dir_all(&scratch_dir).map_err(|error| {
            crate::error::GraphError::Scratch {
                detail: format!("cannot create {}: {error}", scratch_dir.display()),
            }
        })?;
        let driver = self.materialize_driver();
        let (completions_tx, mut completions_rx) = mpsc::unbounded_channel::<Completion>();

        let mut ready: BTreeSet<ReadyEntry> = plan.roots();
        let mut report = RunReport {
            build_id: self.build_id.as_str().to_owned(),
            ran: 0,
            cached: 0,
            skipped: 0,
            failed: 0,
            cancelled: 0,
            diagnostics: Vec::new(),
        };
        let mut running = 0_usize;
        let mut stopping = false;

        loop {
            if !stopping && self.cancel.is_cancelled() {
                stopping = true;
                self.release_blocked_clients(&mut report);
            }
            // The `running < jobs` check is the whole --jobs bound (A3):
            // an action starts only while fewer than `jobs` others are
            // live, so concurrency never exceeds the budget.
            while !stopping && running < self.jobs {
                let Some(entry) = ready.pop_first() else {
                    break;
                };
                running += 1;
                self.spawn(entry.id, &driver, &scratch_dir, &completions_tx);
            }
            if running == 0 {
                break;
            }
            let completion = completions_rx
                .recv()
                .await
                .expect("every live task holds its completion sender");
            running -= 1;

            let mut outcome = completion.outcome;
            // A failure that happened because the tool was killed by a
            // cancellation sweep (or a fail-fast abort already in
            // flight) is a cancellation, not an action bug.
            if matches!(outcome.verdict, Verdict::Failed(_)) && self.cancel.is_cancelled() {
                outcome.verdict = Verdict::Cancelled;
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

            if matches!(outcome.verdict, Verdict::Cached | Verdict::Ran) {
                unlock_dependents(&mut plan, &completion.id, &mut ready);
            }
            if !stopping
                && matches!(outcome.verdict, Verdict::Failed(_))
                && self.policy == FailurePolicy::FailFast
            {
                stopping = true;
                let cancel = self.cancel.cancel();
                report.diagnostics.extend(cancel.errors);
                self.release_blocked_clients(&mut report);
            }
        }

        // Never-started actions: their dependencies failed (or were
        // themselves never started), or the run aborted before their
        // turn.
        let accounted = report.ran + report.cached + report.failed + report.cancelled;
        report.skipped = total.saturating_sub(accounted);

        // Journal write failures are observational notes, not run
        // failures; drained once at the end (the writer thread may lag
        // behind the emits during the run).
        report.diagnostics.extend(
            self.journal
                .take_write_errors()
                .into_iter()
                .map(|error| error.diagnostic()),
        );
        Ok(report)
    }

    /// Spawns one scheduled task: the action runs on the blocking pool
    /// with the full [`ExecCtx`] (scratch dir, driver, sink, cancel), and
    /// its completion returns to the run loop over the channel.
    fn spawn(
        &self,
        id: ActionId,
        driver: &Arc<dyn ToolDriver>,
        scratch_dir: &Path,
        completions: &mpsc::UnboundedSender<Completion>,
    ) {
        let action = Arc::clone(
            self.graph
                .get(&id)
                .expect("the ready queue only references added actions"),
        );
        let env = ExecEnv {
            cache: Arc::clone(&self.cache),
            journal: Arc::clone(&self.journal),
            driver: Arc::clone(driver),
            cancel: self.cancel.clone(),
            build_id: self.build_id.as_str().to_owned(),
            scratch_dir: scratch_dir.to_path_buf(),
        };
        let completions = completions.clone();
        tokio::task::spawn(async move {
            let outcome = execute(action, env).await;
            // The completion carries the action's id: the run loop uses
            // it to unlock dependents.
            let _ = completions.send(Completion { id, outcome });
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
    fn release_blocked_clients(&self, report: &mut RunReport) {
        if let Some(error) = self
            .jobserver
            .as_ref()
            .and_then(|jobserver| jobserver.wake_all(self.jobs).err())
        {
            report.diagnostics.push(error.diagnostic());
        }
    }

    /// Derives the planning data: indegrees, reverse edges and the
    /// critical-path priority (longest downstream chain of cost hints).
    /// Call only after [`ActionGraph::validate`].
    fn plan(&self) -> Plan {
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
        // dependent before its dependency).
        let mut critical_path: BTreeMap<ActionId, u64> = self
            .graph
            .actions()
            .iter()
            .map(|action| (action.id(), action.cost_hint()))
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
                critical_path.insert(id.clone(), hint.saturating_add(best_dependent));
            }
        }
        Plan {
            critical_path,
            dependents,
            indegree,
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
            ready.insert(ReadyEntry {
                critical_path: plan.critical_path[dependent],
                id: dependent.clone(),
            });
        }
    }
}

/// Executes one action: cancel check → cache resolve (HM-14 two-level when
/// the action exposes its preimage, single-level otherwise) with
/// materialization → run on the blocking pool → depfile record + CAS store,
/// with a typed journal event per state change.
async fn execute(action: Arc<dyn Action>, env: ExecEnv) -> Outcome {
    let id = action.id();
    let key = action.key();

    if env.cancel.is_cancelled() {
        return Outcome {
            verdict: Verdict::Cancelled,
            notes: Vec::new(),
        };
    }

    // HM-14: an action that exposes its preimage resolves through the
    // two-level lookup (pre-key → verified discovered-input manifest →
    // concrete key); every other action keeps the HM-13 single-level seam.
    let preimage = action.preimage();
    let resolved = match &preimage {
        Some(preimage) => env.cache.resolve(&key, preimage),
        None => match env.cache.lookup(&key) {
            CacheLookup::Hit => ResolvedKey::Hit(key.clone()),
            CacheLookup::Miss => ResolvedKey::Miss,
        },
    };

    // Journal events carry the pre-key: it is the action's stable identity;
    // cache hits additionally name the concrete key their output came from.
    let key_text = key.to_string();
    match resolved {
        ResolvedKey::Hit(concrete) => {
            // Materialize before reporting the hit, so the rest of the
            // build observes the cached outputs (HM-13: "materialize
            // outputs"). The tier is local until the remote tiers land
            // (HM-97+).
            match env.cache.materialize(&concrete, &env.scratch_dir) {
                Ok(()) => {
                    env.journal.emit(Event::CacheHit {
                        action_id: id.to_string(),
                        key: concrete.to_string(),
                        tier: CacheTier::Local,
                    });
                    Outcome {
                        verdict: Verdict::Cached,
                        notes: drain_journal_errors(&env),
                    }
                }
                Err(diagnostic) => {
                    journal_failure(&env, &id, &diagnostic);
                    Outcome {
                        verdict: Verdict::Failed(diagnostic),
                        notes: drain_journal_errors(&env),
                    }
                }
            }
        }
        ResolvedKey::Miss => {
            env.journal.emit(Event::CacheMiss {
                action_id: id.to_string(),
                key: key_text.clone(),
                tier: CacheTier::Local,
            });
            env.journal.emit(Event::ActionStart {
                action_id: id.to_string(),
                domain: key.domain().to_string(),
                key: key_text,
                deps: {
                    let mut deps: Vec<String> =
                        action.deps().iter().map(ToString::to_string).collect();
                    deps.sort();
                    deps
                },
            });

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
                    ran_or_recorded(&env, &action, &id, &key, preimage.as_ref(), &output, dur_ms)
                }
                Ok((Err(diagnostic), _dur_ms)) => failed_outcome(&env, &id, diagnostic),
                Err(join_error) => panic_outcome(&env, &id, &join_error),
            }
        }
    }
}

/// The successful-run path (HM-14): when the action participates in the
/// two-level lookup (it exposes a preimage and declares a depfile), the
/// depfile it wrote is recorded into the manifest level and the output is
/// stored under the returned concrete key; a record failure is an
/// observational note on the *successful* run and skips storing (a lying
/// tool cannot poison the cache). Every other action stores under its
/// declared key.
fn ran_or_recorded(
    env: &ExecEnv,
    action: &Arc<dyn Action>,
    id: &ActionId,
    key: &ActionKey,
    preimage: Option<&hbr_cas::KeyPreimage>,
    output: &ActionOutput,
    dur_ms: u64,
) -> Outcome {
    let Some(preimage) = preimage else {
        return ran_outcome(env, id, key, output, dur_ms);
    };
    let Some(depfile_token) = action.depfile() else {
        // A preimage without a declared depfile discovers nothing beyond
        // its declared inputs: the declared key is the concrete key.
        return ran_outcome(env, id, key, output, dur_ms);
    };
    let depfile_text = std::fs::read_to_string(env.scratch_dir.join(depfile_token.as_path())).ok();
    match env.cache.record(key, preimage, depfile_text.as_deref()) {
        Ok(concrete) => ran_outcome(env, id, &concrete, output, dur_ms),
        Err(note) => {
            let mut notes = vec![note];
            notes.extend(drain_journal_errors(env));
            Outcome {
                verdict: Verdict::Ran,
                notes,
            }
        }
    }
}

/// The successful-run outcome: CAS store, end event, `Ran` verdict.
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
    }
}

/// The action-failure outcome: the action's own diagnostic is journalled
/// and its dependents never start.
fn failed_outcome(env: &ExecEnv, id: &ActionId, diagnostic: Diagnostic) -> Outcome {
    journal_failure(env, id, &diagnostic);
    Outcome {
        verdict: Verdict::Failed(diagnostic),
        notes: drain_journal_errors(env),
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
