//! The DAG scheduler (docs/ARCHITECTURE.md §5.3): topological waves under
//! tokio, bounded concurrency, cache short-circuit, cancellation, and a
//! journal of every state change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hbr_cas::CasStore;
use hbr_diag::{Code, Diagnostic};
use tokio::sync::Semaphore;

use crate::action::{Action, ActionId, ExecCtx};
use crate::error::{GraphResult, codes};
use crate::graph::ActionGraph;
use crate::journal::{Journal, JournalEvent};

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
    build_id: String,
    scratch_dir: PathBuf,
}

/// The result of one scheduler run. Success means `failed == 0` and no
/// diagnostics; the CLI layer (HM-12) turns the rest into exit code 1.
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

/// Executes an [`ActionGraph`] (§5.3): cache hits short-circuit before
/// `run()`, actions run in topological waves under bounded concurrency, a
/// failed action cancels its downstream while independent branches finish,
/// and every state change lands in the NDJSON journal.
pub struct Scheduler {
    graph: Arc<ActionGraph>,
    env: Arc<ExecEnv>,
    jobs: usize,
}

impl Scheduler {
    /// Builds a scheduler over a graph. `jobs` bounds the concurrency per
    /// wave; values below 1 are raised to 1.
    #[must_use]
    pub fn new(
        graph: Arc<ActionGraph>,
        cas: Arc<CasStore>,
        journal: Arc<Journal>,
        jobs: usize,
        build_id: impl Into<String>,
        scratch_root: &Path,
    ) -> Self {
        let build_id = build_id.into();
        let scratch_dir = scratch_root.join(&build_id);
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
    /// [`crate::error::GraphError`] (`HBR-0201`/`HBR-0202`) when the graph is invalid —
    /// before any action runs.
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
            build_id: self.env.build_id.clone(),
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

        Ok(report)
    }
}

/// Executes one action: dep check → cache short-circuit → run → CAS put,
/// with a journal event per state change.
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
        // Cache hits short-circuit BEFORE run() is called (§5.3).
        let event = JournalEvent::new(&env.build_id, "cache_hit", id.as_str(), &domain, &key_text);
        let notes = journal_notes(env, &event);
        mark(env, &id, Status::Cached);
        return Outcome {
            verdict: Verdict::Cached,
            notes,
        };
    }

    let miss = JournalEvent::new(&env.build_id, "cache_miss", id.as_str(), &domain, &key_text);
    let mut notes = journal_notes(env, &miss);
    let start = JournalEvent::new(
        &env.build_id,
        "action_start",
        id.as_str(),
        &domain,
        &key_text,
    );
    notes.extend(journal_notes(env, &start));

    let started = Instant::now();
    let ctx = ExecCtx {
        build_id: env.build_id.clone(),
        scratch_dir: env.scratch_dir.clone(),
    };
    let action_for_run = Arc::clone(action);
    let result = tokio::task::spawn_blocking(move || action_for_run.run(&ctx)).await;
    let dur_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    match result {
        Ok(Ok(output)) => {
            if let Err(error) = env.cas.put(&key, &output.payload, dur_ms) {
                let diagnostic = error.diagnostic();
                notes.extend(journal_failure(env, &id, &domain, &key_text, &diagnostic));
                mark(env, &id, Status::Failed);
                return Outcome {
                    verdict: Verdict::Failed(diagnostic),
                    notes,
                };
            }
            let mut end =
                JournalEvent::new(&env.build_id, "action_end", id.as_str(), &domain, &key_text);
            end.dur_ms = dur_ms;
            notes.extend(journal_notes(env, &end));
            mark(env, &id, Status::Ran);
            Outcome {
                verdict: Verdict::Ran,
                notes,
            }
        }
        Ok(Err(diagnostic)) => {
            notes.extend(journal_failure(env, &id, &domain, &key_text, &diagnostic));
            mark(env, &id, Status::Failed);
            Outcome {
                verdict: Verdict::Failed(diagnostic),
                notes,
            }
        }
        Err(join_error) => {
            // The action's run() panicked inside spawn_blocking: report it as
            // HBR-0204, never as a scheduler crash.
            let diagnostic = Diagnostic::new(
                Code::new(codes::ACTION_PANIC),
                format!("action panicked: {id}"),
                "the action implementation panicked; fix the bug reported in the detail context",
            )
            .with_context("origin", "hbr-graph")
            .with_context("action_id", id.as_str())
            .with_context("detail", join_error.to_string());
            notes.extend(journal_failure(env, &id, &domain, &key_text, &diagnostic));
            mark(env, &id, Status::Failed);
            Outcome {
                verdict: Verdict::Failed(diagnostic),
                notes,
            }
        }
    }
}

/// Records the action's new status.
fn mark(env: &ExecEnv, id: &ActionId, status: Status) {
    env.status
        .lock()
        .expect("status lock is not poisoned")
        .insert(id.clone(), status);
}

/// Writes one journal event, converting a write failure into a note
/// (HBR-0203) instead of crashing the scheduler.
fn journal_notes(env: &ExecEnv, event: &JournalEvent) -> Vec<Diagnostic> {
    let Err(error) = env.journal.write(event) else {
        return Vec::new();
    };
    vec![error.diagnostic()]
}

/// Journals a `diagnostic` event for an action failure and returns it as a
/// note if the journal itself is unwritable.
fn journal_failure(
    env: &ExecEnv,
    id: &ActionId,
    domain: &str,
    key: &str,
    diagnostic: &Diagnostic,
) -> Vec<Diagnostic> {
    let mut event = JournalEvent::new(&env.build_id, "diagnostic", id.as_str(), domain, key);
    event.code = diagnostic.code().to_string();
    diagnostic.message().clone_into(&mut event.reason);
    journal_notes(env, &event)
}
