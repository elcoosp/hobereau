//! The DAG scheduler (docs/ARCHITECTURE.md A.6): topological waves under
//! tokio, bounded concurrency, cache short-circuit, cancellation, and an
//! `hbr-events` journal of every state change (ADR-0007: the journal is
//! the event model's NDJSON sink).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hbr_cas::CasStore;
use hbr_diag::{Code, Diagnostic};
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};
use tokio::sync::Semaphore;

use crate::action::{Action, ActionId, ActionOutput, ExecCtx};
use crate::error::{GraphResult, codes};
use crate::graph::ActionGraph;

/// The scheduler-visible execution status of one action. Absent from the
/// map means pending; the map only records terminal states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Output came from the CAS; `run` was never called.
    Cached,
    /// Executed successfully this build.
    Ran,
    /// Failed with a diagnostic.
    Failed,
    /// Skipped because an upstream dependency failed or was skipped.
    Skipped,
}

/// What one scheduled action yielded, plus any observational notes (journal
/// write failures) that do not change the action's own verdict.
struct Outcome {
    verdict: Verdict,
    notes: Vec<Diagnostic>,
}

/// The action-level verdict.
enum Verdict {
    Cached,
    Ran,
    Skipped,
    Failed(Diagnostic),
}

/// The shared, read-mostly environment every scheduled task needs.
struct ExecEnv {
    cas: Arc<CasStore>,
    journal: Arc<Journal>,
    status: Arc<Mutex<BTreeMap<ActionId, Status>>>,
    build_id: BuildId,
    scratch_dir: PathBuf,
}

/// The result of one scheduler run. Success means `failed == 0` and no
/// diagnostics; the CLI layer (HM-30) turns the rest into exit code 1.
#[derive(Debug, Clone)]
pub struct RunReport {
    /// The build id the run belongs to.
    pub build_id: String,
    /// Actions executed this build.
    pub ran: usize,
    /// Actions served from the CAS (`run` never called).
    pub cached: usize,
    /// Actions skipped because their deps failed.
    pub skipped: usize,
    /// Actions that failed.
    pub failed: usize,
    /// Failure diagnostics in wave-then-id order (deterministic).
    pub diagnostics: Vec<Diagnostic>,
}

impl RunReport {
    /// `true` when every action was cached or ran cleanly.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.failed == 0 && self.diagnostics.is_empty()
    }
}

/// Executes an [`ActionGraph`] (A.6): cache hits short-circuit before
/// `run()`, actions run in topological waves under bounded concurrency, a
/// failed action cancels its downstream while independent branches finish,
/// and every state change lands in the `hbr-events` journal as a typed
/// [`Event`].
pub struct Scheduler {
    graph: Arc<ActionGraph>,
    env: Arc<ExecEnv>,
    jobs: usize,
}

impl Scheduler {
    /// Builds a scheduler over a graph. `jobs` bounds the concurrency per
    /// wave; values below 1 are raised to 1. The journal is the
    /// `hbr-events` NDJSON sink for `build_id`.
    #[must_use]
    pub fn new(
        graph: Arc<ActionGraph>,
        cas: Arc<CasStore>,
        journal: Arc<Journal>,
        jobs: usize,
        build_id: BuildId,
        scratch_root: &Path,
    ) -> Self {
        let scratch_dir = scratch_root.join(build_id.as_str());
        Scheduler {
            graph,
            env: Arc::new(ExecEnv {
                cas,
                journal,
                status: Arc::new(Mutex::new(BTreeMap::new())),
                build_id,
                scratch_dir,
            }),
            jobs: jobs.max(1),
        }
    }

    /// Runs the whole DAG to completion (failed actions do not abort the
    /// run; their diagnostics surface in the [`RunReport`]).
    ///
    /// # Errors
    ///
    /// [`crate::error::GraphError`] (`HBR-0201`/`HBR-0202`/`HBR-0205`) when
    /// the graph is invalid — before any action runs.
    ///
    /// # Panics
    ///
    /// Panics only on a poisoned status mutex or a closed wave semaphore,
    /// neither of which can happen: the mutex guards only non-panicking
    /// bookkeeping, and the semaphore is never closed by the scheduler.
    pub async fn run(self) -> GraphResult<RunReport> {
        self.graph.validate()?;
        let waves = self.graph.waves()?;

        let mut report = RunReport {
            build_id: self.env.build_id.as_str().to_owned(),
            ran: 0,
            cached: 0,
            skipped: 0,
            failed: 0,
            diagnostics: Vec::new(),
        };

        for wave in waves {
            let semaphore = Arc::new(Semaphore::new(self.jobs));
            // One task per action, spawned in wave (sorted-id) order so the
            // report aggregation is deterministic.
            let mut handles = Vec::with_capacity(wave.len());
            for id in &wave {
                let action = self
                    .graph
                    .get(id)
                    .expect("waves only reference added actions");
                let env = Arc::clone(&self.env);
                let action = Arc::clone(action);
                let permit = Arc::clone(&semaphore);
                handles.push(tokio::spawn(async move {
                    let _permit = permit
                        .acquire()
                        .await
                        .expect("the wave semaphore is never closed");
                    execute(&action, &env).await
                }));
            }
            for handle in handles {
                let outcome = handle.await.expect("scheduler tasks do not panic");
                match outcome.verdict {
                    Verdict::Cached => report.cached += 1,
                    Verdict::Ran => report.ran += 1,
                    Verdict::Skipped => report.skipped += 1,
                    Verdict::Failed(diagnostic) => {
                        report.failed += 1;
                        report.diagnostics.push(diagnostic);
                    }
                }
                report.diagnostics.extend(outcome.notes);
            }
        }

        // Journal write failures are observational notes, not run
        // failures; they are drained once at the end (the writer thread
        // may lag behind the emits during the run).
        report.diagnostics.extend(
            self.env
                .journal
                .take_write_errors()
                .into_iter()
                .map(|error| error.diagnostic()),
        );

        Ok(report)
    }
}

/// Executes one action: dep check → cache short-circuit → run → CAS put,
/// with a typed journal event per state change.
async fn execute(action: &Arc<dyn Action>, env: &ExecEnv) -> Outcome {
    let id = action.id();
    let key = action.key();

    // A failed or skipped dep cancels this action before anything runs.
    let blocked = {
        let statuses = env.status.lock().expect("status lock is not poisoned");
        action
            .deps()
            .iter()
            .any(|dep| matches!(statuses.get(dep), Some(Status::Failed | Status::Skipped)))
    };
    if blocked {
        mark(env, &id, Status::Skipped);
        return Outcome {
            verdict: Verdict::Skipped,
            notes: Vec::new(),
        };
    }

    let domain = key.domain().to_string();
    let key_text = key.to_string();
    if env.cas.contains(&key) {
        // Cache hits short-circuit BEFORE run() is called (A.6); the tier
        // is local until the remote tiers land (HM-97+).
        env.journal.emit(Event::CacheHit {
            action_id: id.to_string(),
            key: key_text,
            tier: CacheTier::Local,
        });
        mark(env, &id, Status::Cached);
        return Outcome {
            verdict: Verdict::Cached,
            notes: Vec::new(),
        };
    }

    let notes = drain_journal_errors(env);
    env.journal.emit(Event::CacheMiss {
        action_id: id.to_string(),
        key: key_text.clone(),
        tier: CacheTier::Local,
    });
    env.journal.emit(Event::ActionStart {
        action_id: id.to_string(),
        domain: domain.clone(),
        key: key_text.clone(),
        deps: {
            let mut deps: Vec<String> = action.deps().iter().map(ToString::to_string).collect();
            deps.sort();
            deps
        },
    });

    let started = Instant::now();
    let ctx = ExecCtx {
        build_id: env.build_id.as_str().to_owned(),
        scratch_dir: env.scratch_dir.clone(),
    };
    let action_for_run = Arc::clone(action);
    let result = tokio::task::spawn_blocking(move || action_for_run.run(&ctx)).await;
    let dur_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    match result {
        Ok(Ok(output)) => ran_outcome(env, &id, &key, &output, dur_ms, notes),
        Ok(Err(diagnostic)) => failed_outcome(env, &id, diagnostic, notes),
        Err(join_error) => panic_outcome(env, &id, &join_error, notes),
    }
}

/// The successful-run outcome: CAS put, end event, status mark.
fn ran_outcome(
    env: &ExecEnv,
    id: &ActionId,
    key: &hbr_cas::ActionKey,
    output: &ActionOutput,
    dur_ms: u64,
    mut notes: Vec<Diagnostic>,
) -> Outcome {
    if let Err(error) = env.cas.put(key, &output.payload, dur_ms) {
        let diagnostic = error.diagnostic();
        journal_failure(env, id, &diagnostic);
        notes.extend(drain_journal_errors(env));
        mark(env, id, Status::Failed);
        return Outcome {
            verdict: Verdict::Failed(diagnostic),
            notes,
        };
    }
    env.journal.emit(Event::ActionEnd {
        action_id: id.to_string(),
        domain: key.domain().to_string(),
        key: key.to_string(),
        dur_ms,
    });
    notes.extend(drain_journal_errors(env));
    mark(env, id, Status::Ran);
    Outcome {
        verdict: Verdict::Ran,
        notes,
    }
}

/// The action-failure outcome: the action's own diagnostic is journalled
/// and every downstream action is cancelled.
fn failed_outcome(
    env: &ExecEnv,
    id: &ActionId,
    diagnostic: Diagnostic,
    mut notes: Vec<Diagnostic>,
) -> Outcome {
    journal_failure(env, id, &diagnostic);
    notes.extend(drain_journal_errors(env));
    mark(env, id, Status::Failed);
    Outcome {
        verdict: Verdict::Failed(diagnostic),
        notes,
    }
}

/// The panic-in-`run` outcome: reported as HBR-0204, never as a scheduler
/// crash.
fn panic_outcome(
    env: &ExecEnv,
    id: &ActionId,
    join_error: &tokio::task::JoinError,
    mut notes: Vec<Diagnostic>,
) -> Outcome {
    let diagnostic = Diagnostic::new(
        Code::new(codes::ACTION_PANIC),
        format!("action panicked: {id}"),
        "the action implementation panicked; fix the bug reported in the detail context",
    )
    .with_context("origin", "hbr-graph")
    .with_context("action_id", id.as_str())
    .with_context("detail", join_error.to_string());
    journal_failure(env, id, &diagnostic);
    notes.extend(drain_journal_errors(env));
    mark(env, id, Status::Failed);
    Outcome {
        verdict: Verdict::Failed(diagnostic),
        notes,
    }
}

/// Records the action's new status.
fn mark(env: &ExecEnv, id: &ActionId, status: Status) {
    env.status
        .lock()
        .expect("status lock is not poisoned")
        .insert(id.clone(), status);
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
/// notes (`HBR-1102`), instead of crashing the scheduler. Emits never
/// fail, so notes only appear when the journal file itself became
/// unwritable mid-build.
fn drain_journal_errors(env: &ExecEnv) -> Vec<Diagnostic> {
    env.journal
        .take_write_errors()
        .into_iter()
        .map(|error| error.diagnostic())
        .collect()
}
