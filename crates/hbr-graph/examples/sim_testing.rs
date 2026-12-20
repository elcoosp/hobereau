//! The HM-119 runnable demo (`examples/sim_testing.rs`, milestones/
//! HM-119.md): the deterministic simulation executor over the real
//! scheduler, CAS store, journal and state store — a faulted population
//! build, its recovery rebuilds, the serial reference and the invariant
//! checks. Uses fakes on Linux: the actions and the cache wrapper are
//! harness-local, everything underneath is the production stack.
//!
//! Two modes:
//!
//! - default: one full chaos session (population + recovery + serial
//!   reference), printing the fired faults, the settled digests and the
//!   invariant verdicts — the demo a reviewer runs by hand.
//! - `schedules N`: the A4 nightly shape — `N` seeded schedules executed
//!   through the real executor, every seed logged (`{"seed":…}` lines),
//!   the cache integrity swept after each build and every 100th seed
//!   upgraded to the full serial-equivalence session. Exits non-zero on
//!   any invariant violation.
//!
//! Run with: `cargo run -p hbr-graph --example sim_testing` (or
//! `-- schedules 10000` for the nightly shape).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hbr_cas::sim::ChaosFaultHook;
use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, Digest, Get, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::sim::{ChaosSchedule, ChaosSession, ChaosWork, Fault};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, CacheLookup,
    CacheProvider, ExecCtx, OutputSlot,
};

// === The harness (the same shape the pins use) ===

fn preimage_for(id: &str) -> KeyPreimage {
    KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("sim-testing-toolchain")
        .sdk_fingerprint("sim-testing-sdk")
        .arg(ArgToken::lit("sim"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build()
}

/// A harness action: its payload folds the artifact bytes of every
/// dependency, so a corrupted *served* output propagates into the
/// digest chain. Single-level keys (HM-13 behavior); every tool
/// invocation rides the ctx driver with `argv[0]` naming the action id.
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
        let request = ToolRequest::new(&[self.id.as_str()], &ctx.scratch_dir, "sim");
        ctx.driver.run(&request)?;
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

type Registry = Arc<Mutex<BTreeMap<String, String>>>;

/// The harness cache: the real store for payloads plus the artifact
/// side channel materialize restores (the manifest-level equivalent).
struct HarnessCache {
    store: Arc<CasStore>,
    cache_root: PathBuf,
    registry: Registry,
}

impl HarnessCache {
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
        let bytes = match self
            .store
            .get(key)
            .expect("the read is infallible")
        {
            Get::Hit(bytes) => bytes,
            Get::Miss => {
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
        let artifact = scratch_dir.join("artifacts").join(format!("{id}.bin"));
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
        let artifact = self.cache_root.join("artifacts").join(format!("{id}.bin"));
        std::fs::create_dir_all(artifact.parent().expect("the artifact has a parent"))
            .expect("the artifacts dir is created");
        std::fs::write(artifact, &output.payload).expect("the artifact is cached");
        Ok(())
    }

    fn output_digest(&self, key: &ActionKey) -> Option<Digest> {
        match self.store.get(key).expect("the read is infallible") {
            Get::Hit(bytes) => Some(Digest::of_bytes(&bytes)),
            Get::Miss => None,
        }
    }
}

fn harness_work(registry: &Registry) -> ChaosWork {
    let registry_for_graph = Arc::clone(registry);
    let registry_for_cache = Arc::clone(registry);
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
    ChaosWork {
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
            Arc::new(HarnessCache {
                store,
                cache_root: dir.join("cas-root"),
                registry: Arc::clone(&registry_for_cache),
            }) as Arc<dyn CacheProvider>
        }),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let registry: Registry = Arc::new(Mutex::new(BTreeMap::new()));
    let work = harness_work(&registry);
    let targets: Vec<ActionId> = ["a", "b1", "b2", "d1", "d2"]
        .iter()
        .map(|id| ActionId::new(*id).expect("valid id"))
        .collect();

    match args.first().map(String::as_str) {
        Some("schedules") => {
            // The A4 nightly shape: N seeded schedules through the real
            // executor, every seed logged, every 100th upgraded to the
            // full serial-equivalence session.
            let count: usize = args
                .get(1)
                .and_then(|value| value.parse().ok())
                .unwrap_or(10_000);
            let session = ChaosSession::new(3);
            let mut unclean = 0usize;
            for index in 0..count {
                let seed = 0x1199_0000u64.wrapping_add(index as u64);
                let schedule = ChaosSchedule::seeded(seed, 6, &targets);
                let full = index % 100 == 0;
                let schedule_len = schedule.len();
                let outcome = if full {
                    session.run(&work, &schedule)
                } else {
                    session.run_population(&work, &schedule)
                };
                match outcome {
                    Ok(run) => {
                        let fired = run.crashes.len()
                            + run.partitions.len()
                            + run.store_faults.len();
                        let clean = run.is_clean();
                        if !clean {
                            unclean += 1;
                        }
                        println!(
                            "{{\"seed\":{seed},\"schedule\":{len},\"fired\":{fired},\"full\":{full},\"clean\":{clean}}}",
                            len = schedule_len
                        );
                        if !clean {
                            eprintln!("seed {seed} violated: {:?}", run.violations);
                        }
                    }
                    Err(error) => {
                        eprintln!("seed {seed} refused: {error}");
                        unclean += 1;
                    }
                }
            }
            if unclean == 0 {
                println!("sim_testing: {count} schedules clean");
            } else {
                eprintln!("sim_testing: {unclean} of {count} schedules violated");
                std::process::exit(1);
            }
        }
        _ => {
            // The demo: one full session over a fixed seed, evidence
            // printed, invariant verdicts asserted.
            let seed = 0x1199_0001u64;
            let mut schedule = ChaosSchedule::seeded(seed, 6, &targets);
            schedule.push(Fault::PartialWrite {
                at_write: 1,
                keep: 8,
            });
            let session = ChaosSession::new(3);
            let run = session.run(&work, &schedule).expect("the session runs");
            println!("chaos session seed {seed}");
            println!(
                "  schedule: {} faults; fired crashes {} partitions {} store faults {}",
                run.schedule.len(),
                run.crashes.len(),
                run.partitions.len(),
                run.store_faults.len()
            );
            println!(
                "  population build: ran {} cached {} failed {} skipped {}",
                run.report.ran, run.report.cached, run.report.failed, run.report.skipped
            );
            println!(
                "  recovery build:   ran {} cached {} failed {} skipped {}",
                run.recovery_report.ran,
                run.recovery_report.cached,
                run.recovery_report.failed,
                run.recovery_report.skipped
            );
            println!(
                "  settled digests: chaotic {} serial {}",
                run.chaotic_digests.len(),
                run.serial_digests.len()
            );
            println!("  invariants: {}", if run.is_clean() { "clean" } else { "VIOLATED" });
            for violation in &run.violations {
                println!("    {violation:?}");
            }
            assert!(
                run.is_clean(),
                "the demo's harness is honest: the invariants must hold"
            );
            println!("sim_testing: the faulted build matched its serial reference");
        }
    }
}
