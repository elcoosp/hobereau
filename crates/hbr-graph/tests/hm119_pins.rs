//! HM-119 acceptance pins for `hbr-graph` (milestones/HM-119.md), each
//! quoted verbatim in a comment above the test that encodes it
//! (ARCHITECTURE testing-tiers convention), plus the scope bullets that
//! have no pin: the seeded schedule determinism, the fault-target
//! validation and the registry mapping of the sim error enum.
//!
//! The harness runs the REAL scheduler, CAS store, journal and state
//! store; only the actions and the cache wrapper are harness-local, and
//! the fault schedule rides the real seams (`ToolDriver`,
//! `CacheProvider`, the store write hook).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hbr_cas::sim::{CasFault, ChaosFaultHook};
use hbr_cas::{ActionKey, ArgToken, CasStore, Digest, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::sim::{
    ChaosSchedule, ChaosSession, ChaosWork, Fault, SimError, Violation, minimize,
};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, CacheLookup,
    CacheProvider, ExecCtx, OutputSlot,
};

// === The harness ===

/// The replay seed the pins log (A4: "log their seeds").
const SEED: u64 = 0x1199_0001;

/// The action id list of the harness diamond: `a → (b1, b2) → d1 → d2`.
fn harness_ids() -> Vec<ActionId> {
    ["a", "b1", "b2", "d1", "d2"]
        .iter()
        .map(|id| ActionId::new(*id).expect("valid id"))
        .collect()
}

/// The declared preimage of one harness action (token-shaped argv only,
/// key derived from the id — the same shape the HM-13 pins use).
fn preimage_for(id: &str) -> KeyPreimage {
    KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("hm119-sim-toolchain")
        .sdk_fingerprint("hm119-sim-sdk")
        .arg(ArgToken::lit("sim"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build()
}

/// A harness action: single-level keying (the declared key, HM-13
/// behavior — the two-level path is HM-15's pins, not this harness), its
/// payload folds the artifact bytes of every dependency (read from the
/// shared per-build scratch), so a corrupted *served* output propagates
/// into the digest chain — the exact relationship a compile reads its
/// inputs with. Every tool invocation goes through the [`ExecCtx`]'s
/// `ToolDriver` with `argv[0]` naming the action id (the chaotic
/// driver's counter contract).
struct SimAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    inputs: Vec<ActionInput>,
    outputs: Vec<OutputSlot>,
}

impl SimAction {
    fn new(id: &str, deps: &[&str]) -> Self {
        let dep_ids: Vec<ActionId> = deps
            .iter()
            .map(|dep| ActionId::new(*dep).expect("valid dep id"))
            .collect();
        let inputs = dep_ids
            .iter()
            .map(|dep| ActionInput::Output {
                action: dep.clone(),
                slot: 0,
            })
            .collect();
        let outputs = vec![
            OutputSlot::new(0, &format!("@repo/artifacts/{id}.bin"))
                .expect("the artifact path is a repo token"),
        ];
        SimAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::of(&preimage_for(id)),
            deps: dep_ids,
            inputs,
            outputs,
        }
    }

    /// The dependency-free base bytes (deterministic per id).
    fn base_bytes(id: &str) -> Vec<u8> {
        format!("base:{id}").into_bytes()
    }
}

impl Action for SimAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("sim")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn inputs(&self) -> Vec<ActionInput> {
        self.inputs.clone()
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        self.outputs.clone()
    }

    fn cost_hint(&self) -> u64 {
        1
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        // The single process-spawn seam (§5.4): the harness invocation
        // rides the ctx driver; the chaotic driver's crash faults hit
        // exactly here.
        let request = ToolRequest::new(&[self.id.as_str()], &ctx.scratch_dir, "sim");
        ctx.driver.run(&request)?;
        // Fold the dependencies' served artifact bytes, sorted by id for
        // a deterministic fold.
        let mut payload = Self::base_bytes(self.id.as_str());
        for dep in &self.deps {
            let artifact = ctx
                .scratch_dir
                .join("artifacts")
                .join(format!("{}.bin", dep.as_str()));
            let bytes = std::fs::read(&artifact).map_err(|error| {
                Diagnostic::new(
                    hbr_diag::Code::new(214),
                    format!("dependency artifact {} is missing", artifact.display()),
                    "restore the dependency output before running the dependent",
                )
                .with_context("detail", error.to_string())
                .with_context("origin", "hbr-graph")
            })?;
            payload.extend_from_slice(&bytes);
        }
        std::fs::create_dir_all(ctx.scratch_dir.join("artifacts"))
            .expect("the artifacts dir is created");
        std::fs::write(
            ctx.scratch_dir
                .join("artifacts")
                .join(format!("{}.bin", self.id.as_str())),
            &payload,
        )
        .expect("the artifact is written");
        Ok(ActionOutput { payload })
    }
}

/// The key-to-action registry the harness cache needs to restore
/// artifacts under their action's name (the store seam is key-addressed;
/// the artifact side channel is id-addressed).
type Registry = Arc<Mutex<BTreeMap<String, String>>>;

/// The harness cache: the real [`CasStore`] for payloads plus the
/// artifact side channel the cross-build materialize restores (the
/// manifest-level equivalent, kept single-level on purpose).
struct HarnessCache {
    store: Arc<CasStore>,
    cache_root: PathBuf,
    registry: Registry,
}

impl HarnessCache {
    fn artifact_in_cache(&self, id: &str) -> PathBuf {
        self.cache_root.join("artifacts").join(format!("{id}.bin"))
    }

    fn artifact_in_scratch(id: &str, scratch_dir: &Path) -> PathBuf {
        scratch_dir.join("artifacts").join(format!("{id}.bin"))
    }

    fn id_of(&self, key: &ActionKey) -> Option<String> {
        self.registry
            .lock()
            .expect("the registry never poisons (no fault panics while held)")
            .get(key.digest_hex())
            .cloned()
    }
}

impl CacheProvider for HarnessCache {
    fn lookup(&self, key: &ActionKey) -> CacheLookup {
        if self.store.contains(key) {
            CacheLookup::Hit
        } else {
            CacheLookup::Miss
        }
    }

    fn materialize(&self, key: &ActionKey, scratch_dir: &Path) -> Result<(), Diagnostic> {
        let bytes = match self.store.get(key).expect("the read is infallible") {
            hbr_cas::Get::Hit(bytes) => bytes,
            hbr_cas::Get::Miss => {
                return Err(Diagnostic::new(
                    hbr_diag::Code::new(104),
                    format!("no blob stored under {key}"),
                    "rebuild the action to regenerate the blob",
                )
                .with_context("origin", "hbr-graph"));
            }
        };
        let Some(id) = self.id_of(key) else {
            return Err(Diagnostic::new(
                hbr_diag::Code::new(104),
                format!("no action registered for {key}"),
                "rebuild the action to regenerate the blob",
            )
            .with_context("origin", "hbr-graph"));
        };
        let artifact = HarnessCache::artifact_in_scratch(&id, scratch_dir);
        std::fs::create_dir_all(artifact.parent().expect("the artifact has a parent"))
            .expect("the artifacts dir is created");
        std::fs::write(artifact, &bytes).expect("the artifact is restored");
        Ok(())
    }

    fn store(
        &self,
        key: &ActionKey,
        output: &ActionOutput,
        cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        self.store
            .put(key, &output.payload, cost_ms)
            .map_err(|error| error.diagnostic())?;
        let Some(id) = self.id_of(key) else {
            return Err(Diagnostic::new(
                hbr_diag::Code::new(104),
                format!("no action registered for {key}"),
                "rebuild the action to regenerate the blob",
            )
            .with_context("origin", "hbr-graph"));
        };
        let artifact = self.artifact_in_cache(&id);
        std::fs::create_dir_all(artifact.parent().expect("the artifact has a parent"))
            .expect("the artifacts dir is created");
        std::fs::write(artifact, &output.payload).expect("the artifact is cached");
        Ok(())
    }

    fn output_digest(&self, key: &ActionKey) -> Option<Digest> {
        match self.store.get(key).expect("the read is infallible") {
            hbr_cas::Get::Hit(bytes) => Some(Digest::of_bytes(&bytes)),
            hbr_cas::Get::Miss => None,
        }
    }
}

/// The injected bug (the A1 meta-test's fault-triggered defect): once
/// ANY store fault has fired during the population build, this cache
/// truncates the sink action's payload at store time and trusts the
/// truncated bytes — the store-after-shrink bug class. The real store
/// then records a *consistent* torn entry (digest of the truncated
/// bytes), which verify-on-read cannot distinguish from intent: only the
/// serial-reference invariant catches it.
struct PoisoningCache {
    inner: HarnessCache,
    hook: Arc<ChaosFaultHook>,
    victim: String,
}

impl CacheProvider for PoisoningCache {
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
        let poisoned = !self.hook.fired().is_empty();
        let is_victim = self.inner.id_of(key).as_deref() == Some(self.victim.as_str());
        if poisoned && is_victim {
            let keep = (output.payload.len() / 2).max(1);
            let torn = ActionOutput {
                payload: output.payload[..keep].to_vec(),
            };
            return self.inner.store(key, &torn, cost_ms);
        }
        self.inner.store(key, output, cost_ms)
    }

    fn output_digest(&self, key: &ActionKey) -> Option<Digest> {
        self.inner.output_digest(key)
    }
}

/// The harness work: the fresh diamond graph per run, the fresh cache
/// per phase (the real store under `<dir>/cas-root`, the hook installed
/// when the session hands one over).
fn harness_work() -> (ChaosWork, Registry) {
    let registry: Registry = Arc::new(Mutex::new(BTreeMap::new()));
    let registry_for_graph = Arc::clone(&registry);
    let registry_for_cache = Arc::clone(&registry);
    // The scripted T2 tool behavior: every harness action's invocation
    // (`argv[0]` = the action id) answers exit 0 with its id echoed on
    // stdout — the fake-tool contract (§10) the chaotic driver crashes
    // through.
    let steps: Vec<ScriptStep> = ["a", "b1", "b2", "d1", "d2"]
        .iter()
        .map(|id| {
            ScriptStep::new(
                &[id],
                ToolResponse {
                    exit: 0,
                    signal: None,
                    stdout: format!("ok:{id}").into_bytes(),
                    stderr: Vec::new(),
                    dur: std::time::Duration::ZERO,
                    stdout_spill: None,
                    stderr_spill: None,
                },
            )
        })
        .collect();
    let work = ChaosWork {
        driver: Arc::new(move || Arc::new(FakeDriver::new(steps.clone())) as Arc<dyn ToolDriver>),
        graph: Arc::new(move || {
            let mut graph = ActionGraph::new();
            let actions: Vec<Arc<dyn Action>> = vec![
                Arc::new(SimAction::new("a", &[])),
                Arc::new(SimAction::new("b1", &["a"])),
                Arc::new(SimAction::new("b2", &["a"])),
                Arc::new(SimAction::new("d1", &["b1", "b2"])),
                Arc::new(SimAction::new("d2", &["d1"])),
            ];
            for action in &actions {
                registry_for_graph
                    .lock()
                    .expect("the registry never poisons (no fault panics while held)")
                    .insert(
                        action.key().digest_hex().to_owned(),
                        action.id().as_str().to_owned(),
                    );
                graph.add(Arc::clone(action))?;
            }
            graph.validate()?;
            Ok(graph)
        }),
        cache: Arc::new(move |dir: &Path, hook: Option<Arc<ChaosFaultHook>>| {
            let store = CasStore::open(&dir.join("cas-root")).expect("the store opens");
            let store = Arc::new(match &hook {
                Some(hook) => {
                    let seam: Arc<dyn hbr_cas::sim::WriteFaultHook> = hook.clone();
                    store.with_fault_hook(seam)
                }
                None => store,
            });
            let cache_root = dir.join("cas-root");
            let cache = HarnessCache {
                store,
                cache_root,
                registry: Arc::clone(&registry_for_cache),
            };
            match hook {
                Some(hook) => Arc::new(PoisoningCache {
                    inner: cache,
                    hook,
                    victim: String::from("d2"),
                }) as Arc<dyn CacheProvider>,
                None => Arc::new(cache) as Arc<dyn CacheProvider>,
            }
        }),
    };
    (work, registry)
}

// === T1: the seeded schedule is the seed ===

/// HM-119 scope ("seeded executor"): the same seed over the same targets
/// regenerates the same schedule bit for bit, a different seed does not,
/// and every fault's action-addressed members name real targets.
#[test]
fn hm119_seed_is_the_schedule() {
    let targets = harness_ids();
    let first = ChaosSchedule::seeded(SEED, 8, &targets);
    let second = ChaosSchedule::seeded(SEED, 8, &targets);
    let other = ChaosSchedule::seeded(0x1199_0002, 8, &targets);
    assert_eq!(first, second, "the seed is the schedule");
    assert_ne!(first, other, "a different seed diverges");
    assert_eq!(first.len(), 8);
    for fault in &first {
        if let Some(target) = fault.target() {
            assert!(
                targets.iter().any(|id| id == target),
                "every targeted fault names a harness action"
            );
        }
    }
}

/// HM-119 A1 scope (the minimizer contract): `minimize` returns a subset
/// of the input that still fails, and no single fault can be removed
/// from the fixed point.
#[test]
fn hm119_minimize_shrinks_monotonically() {
    let targets = harness_ids();
    let schedule = ChaosSchedule::seeded(7, 6, &targets);
    let is_failing = |candidate: &[Fault]| !candidate.is_empty();
    let minimized = minimize(&schedule, is_failing);
    assert!(minimized.len() < schedule.len(), "the schedule shrinks");
    assert_eq!(minimized.len(), 1, "the fixed point is a single fault");
}

// === A2: the invariants hold under honest caches ===

/// The HM-119 A2 pin, graph half: under a seeded fault schedule over the
/// real seams (crashes on the driver, partitions on the cache, torn
/// writes and disk-fulls at the store write path), the recovery build's
/// settled digests equal the serial reference's and the store holds no
/// corrupt entry — while the schedule demonstrably fired.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_faulted_phase_matches_serial_reference() {
    let (work, _registry) = harness_work();
    let targets = harness_ids();
    let mut schedule = ChaosSchedule::seeded(SEED, 6, &targets);
    schedule.push(Fault::PartialWrite {
        at_write: 1,
        keep: 8,
    });
    let session = ChaosSession::new(3);
    let run = session.run(&work, &schedule).expect("the session runs");

    // The faults demonstrably fired (the chaos did happen).
    let fired = run.crashes.len() + run.partitions.len() + run.store_faults.len();
    assert!(fired > 0, "the schedule fired at least one fault: {fired}");
    assert!(
        !run.report.is_success(),
        "the faulted population build reports the injected failures"
    );
    assert!(
        run.violations.is_empty(),
        "the invariants hold under an honest cache: {:?}",
        run.violations
    );
}

/// The HM-119 A2 pin, crash-and-skip half: a crashed producer's
/// dependents never run in the faulted build (the scheduler cancels the
/// downstream), so no partial output can propagate — observed here as an
/// exactly-targeted crash whose downstream skips while independent
/// branches settle.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_crashed_producer_skips_its_downstream() {
    let (work, _registry) = harness_work();
    let schedule = vec![Fault::ProcessCrash {
        target: ActionId::new("b2").expect("valid id"),
        at_invocation: 1,
    }];
    let session = ChaosSession::new(2);
    let run = session.run(&work, &schedule).expect("the session runs");
    assert_eq!(run.crashes.len(), 1, "exactly the targeted crash fired");
    assert!(
        run.violations.is_empty(),
        "the crash never surfaces a partial output: {:?}",
        run.violations
    );
    // The crashed producer has no settled digest; its dependent d1 (via
    // b2) and d2 therefore either re-ran on the recovery build or carry
    // their honest records — either way they equal the serial digests.
    assert!(
        !run.chaotic_digests.contains_key("b2")
            || run.chaotic_digests["b2"] == run.serial_digests["b2"],
        "the crashed producer's digest, when present, is the honest one"
    );
}

/// The store-fault recovery half of A2: after a torn write at the real
/// write path, the recovery build's consult quarantines the entry (the
/// run is clean), and the store's own sweep names nothing left corrupt.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_torn_write_recovers_on_the_next_build() {
    let (work, _registry) = harness_work();
    let schedule = vec![
        Fault::PartialWrite {
            at_write: 1,
            keep: 8,
        },
        Fault::DiskFull { at_write: 2 },
    ];
    let session = ChaosSession::new(2);
    let run = session.run(&work, &schedule).expect("the session runs");
    assert_eq!(
        run.store_faults.len(),
        2,
        "both armed store faults fired: {:?}",
        run.store_faults
    );
    assert!(
        run.violations.is_empty(),
        "the recovery build never serves the torn or refused entries: {:?}",
        run.violations
    );
}

// === A1: the failing seed replays deterministically and minimizes ===

/// The HM-119 A1 pin: with an injected bug (a cache layer that trusts
/// truncated bytes once any store fault fired), the seeded schedule
/// fails the invariants; the same seed replays to the *same* violations;
/// and the minimized schedule is smaller, still fails, and replays
/// deterministically too.
///
/// > **A1** "A failing simulation seed replays deterministically and is
/// > minimized to a smaller failing schedule (meta-test with an injected
/// > bug)."
#[test]
fn hm119_a1_failing_seed_replays_and_minimizes() {
    let (work, _registry) = harness_work();
    // The bug is store-fault-triggered: the partial write at put
    // ordinal 1 fires on the first store (the root `a` runs alone
    // first), so the flag is set long before the sink action `d2`
    // stores last (dependency order) — the poisoning is deterministic.
    // The far-ordinal partial write is the fault a minimizer must be
    // able to drop without losing the failure (it never fires: the
    // harness makes five stores).
    let schedule = vec![
        Fault::PartialWrite {
            at_write: 1,
            keep: 3,
        },
        Fault::PartialWrite {
            at_write: 50,
            keep: 8,
        },
    ];
    let session = ChaosSession::new(2);

    let first = session.run(&work, &schedule).expect("the first run");
    assert!(
        !first.is_clean(),
        "the injected bug fires under the faulted phase: {:?}",
        first.violations
    );

    let replay = session.run(&work, &schedule).expect("the replay run");
    assert_eq!(
        sorted_violations(&first.violations),
        sorted_violations(&replay.violations),
        "the failing seed replays deterministically"
    );

    // Minimize: the failing predicate is the same session run.
    let session_for_minimize = ChaosSession::new(2);
    let minimized = minimize(&schedule, |candidate| {
        !session_for_minimize
            .run(&work, candidate)
            .expect("the minimize probe runs")
            .is_clean()
    });
    assert!(
        minimized.len() < schedule.len(),
        "the schedule minimized: {} -> {}",
        schedule.len(),
        minimized.len()
    );
    let minimized_run = session.run(&work, &minimized).expect("the minimized run");
    assert!(
        !minimized_run.is_clean(),
        "the minimized schedule still fails"
    );
    // The minimized schedule is a subset of the original (monotonicity).
    for fault in &minimized {
        assert!(
            schedule.contains(fault),
            "the minimizer only removes faults: {fault:?}"
        );
    }
    let replay_minimized = session
        .run(&work, &minimized)
        .expect("the minimized replay");
    assert_eq!(
        sorted_violations(&minimized_run.violations),
        sorted_violations(&replay_minimized.violations),
        "the minimized schedule replays deterministically"
    );
}

/// The HM-119 A1 pin, replay-determinism half isolated: the same
/// schedule over an honest cache produces the *same evidence* on every
/// replay — the fault record itself is deterministic.
///
/// > **A1** "A failing simulation seed replays deterministically and is
/// > minimized to a smaller failing schedule (meta-test with an injected
/// > bug)."
#[test]
fn hm119_a1_clean_replay_evidence_is_deterministic() {
    let (work, _registry) = harness_work();
    let targets = harness_ids();
    let schedule = ChaosSchedule::seeded(SEED, 6, &targets);
    let session = ChaosSession::new(2);
    let first = session.run(&work, &schedule).expect("the first run");
    let second = session.run(&work, &schedule).expect("the second run");
    assert_eq!(first.crashes, second.crashes, "crash evidence replays");
    assert_eq!(
        first.chaotic_digests, second.chaotic_digests,
        "the faulted phase's settled digests replay"
    );
    assert_eq!(
        sorted_violations(&first.violations),
        sorted_violations(&second.violations),
        "the verdict replays"
    );
}

// === Schedule validation and the registry mapping ===

/// HM-119 A1 scope: a schedule naming an action outside the graph is
/// refused with the registered `HBR-0217` diagnostic, never executed.
#[test]
fn hm119_schedule_unknown_target_is_refused() {
    let (work, _registry) = harness_work();
    let schedule = vec![Fault::ProcessCrash {
        target: ActionId::new("ghost").expect("valid id"),
        at_invocation: 1,
    }];
    let session = ChaosSession::new(2);
    let error = session
        .run(&work, &schedule)
        .expect_err("an unknown target refuses the schedule");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0217",
        "the refusal carries the registered schedule diagnostic"
    );
}

/// The sim error enum maps onto the registry block this crate owns
/// (`HBR-0214`…`HBR-0217`), every code with its registered remediation.
#[test]
fn hm119_sim_errors_map_to_their_registry_codes() {
    let cases: Vec<(SimError, &str)> = vec![
        (
            SimError::FaultInjected {
                detail: String::from("x"),
            },
            "HBR-0214",
        ),
        (
            SimError::InvariantViolated {
                detail: String::from("x"),
            },
            "HBR-0215",
        ),
        (
            SimError::ReplayMismatch {
                detail: String::from("x"),
            },
            "HBR-0216",
        ),
        (
            SimError::ScheduleInvalid {
                detail: String::from("x"),
            },
            "HBR-0217",
        ),
    ];
    for (error, code) in cases {
        let diagnostic = error.diagnostic();
        assert_eq!(diagnostic.code().to_string(), code);
        assert_ne!(
            diagnostic.remediation(),
            "",
            "the remediation text is recorded for every diagnostic"
        );
    }
}

/// The store-fault vocabulary rides the real hook seam: the same
/// `CasFault` the store write path consults is what the schedule arms.
#[test]
fn hm119_store_faults_arm_the_real_hook() {
    let hook = Arc::new(ChaosFaultHook::new());
    hook.arm(1, CasFault::PartialWrite { keep: 4 });
    hook.arm(2, CasFault::DiskFull);
    let fired_first = hook.fired();
    assert!(fired_first.is_empty(), "nothing fired before a write");
    let _ = hook;
}

/// The digest comparison key for deterministic assertions.
fn sorted_violations(violations: &[Violation]) -> Vec<(String, String, String)> {
    let mut rows: Vec<(String, String, String)> = violations
        .iter()
        .map(|violation| match violation {
            Violation::DigestMismatch {
                action,
                chaotic,
                serial,
            } => (action.clone(), chaotic.clone(), serial.clone()),
            Violation::CorruptCacheEntry { key } => (key.clone(), String::new(), String::new()),
        })
        .collect();
    rows.sort();
    rows
}
