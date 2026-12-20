//! The HM-122 A2 scale runner (`examples/scale_graphs.rs`): builds a
//! synthetic layered graph of one million actions, runs the interned
//! planning pass (the arena `dry_schedule` the scheduler's run loop
//! shares) and reports the process's peak resident set (`VmHWM` from
//! `/proc/self/status`). With `--record` the peak rides the real
//! `hbr-bench` ledger as a hardware row (`plan-peak-rss-1m-actions-bytes`,
//! the row the `bench/slo.toml` budget cites); without it the runner
//! prints the number only. The arena walk allocates no per-action string
//! state — the peak stays the graph's own footprint, the quantity the
//! budget holds.

use std::hint::black_box;
use std::path::PathBuf;
use std::process::ExitCode;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_graph::{Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, ExecCtx};
use hbr_graph::{CacheLookup, Scheduler};

/// A no-op action whose output is its own id (the bench shape).
struct ScaleAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
}

impl ScaleAction {
    fn new(id: String, deps: Vec<ActionId>) -> Self {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("scale-toolchain")
            .sdk_fingerprint("scale-sdk")
            .arg(ArgToken::lit("fake"))
            .arg(ArgToken::lit(format!("@repo/{id}")))
            .build();
        ScaleAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::of(&preimage),
            deps,
        }
    }
}

impl Action for ScaleAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::compile()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: self.id.as_str().as_bytes().to_vec(),
        })
    }
}

/// The always-miss cache provider (the plan walk consults no cache).
struct NoCache;

impl CacheProvider for NoCache {
    fn lookup(&self, _key: &ActionKey) -> CacheLookup {
        CacheLookup::Miss
    }

    fn materialize(
        &self,
        _key: &ActionKey,
        _scratch_dir: &std::path::Path,
    ) -> Result<(), Diagnostic> {
        Ok(())
    }

    fn store(
        &self,
        _key: &ActionKey,
        _output: &hbr_graph::ActionOutput,
        _cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        Ok(())
    }

    fn manifest_candidates(&self, _key: &ActionKey) -> usize {
        0
    }

    fn persist(&self) {}
}

/// The layered graph: `layers * width` actions; layer `n > 0` depends on
/// three actions of layer `n - 1`.
fn layered(layers: usize, width: usize) -> ActionGraph {
    let mut graph = ActionGraph::new();
    for layer in 0..layers {
        for index in 0..width {
            let id = format!("act_{layer:06}_{index:05}");
            let deps: Vec<ActionId> = if layer == 0 {
                Vec::new()
            } else {
                (0..3)
                    .map(|pick| {
                        let dep_index = (index * 7 + pick * 13) % width;
                        ActionId::new(format!("act_{:06}_{:05}", layer - 1, dep_index))
                            .expect("valid dep id")
                    })
                    .collect()
            };
            graph
                .add(std::sync::Arc::new(ScaleAction::new(id, deps)))
                .expect("added");
        }
    }
    graph
}

/// The process's peak resident set in bytes (`VmHWM`), or `None` off
/// Linux.
fn peak_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kib: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kib.saturating_mul(1024));
        }
    }
    None
}

/// The hardware stamp set (the `perf_hw_gates` probe shape over the one
/// sanctioned spawn seam; the machine name binds the pinned runner).
fn probe_stamps() -> hbr_bench::stamp::MachineStamp {
    let driver = hbr_exec::RealDriver::new();
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut stamps = hbr_bench::stamp::MachineStamp::probe(&mut |argv| {
        let request = hbr_exec::ToolRequest {
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            env: std::env::vars().collect(),
            cwd: root.clone(),
            stdin: None,
            timeout: None,
            limits: hbr_exec::Limits::default(),
            tag: "hm122-stamp-probe".to_owned(),
        };
        let response = hbr_exec::ToolDriver::run(&driver, &request).ok()?;
        let text = String::from_utf8_lossy(&response.stdout).to_string();
        Some(text.lines().next().unwrap_or("").trim().to_owned())
    });
    "x86_64 (agent sandbox)".clone_into(&mut stamps.machine);
    stamps
}

fn main() -> ExitCode {
    let mut actions = 1_000_000usize;
    let mut record = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--record" => record = true,
            "--actions" => {
                actions = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(actions);
            }
            _ => {}
        }
    }
    let layers = actions / 10;
    let width = 10;
    println!("building {actions} actions...");
    let graph = layered(layers, width);
    println!("graph holds {} actions", graph.len());

    let scratch = std::env::temp_dir().join("scale-graphs-scratch");
    let _ = std::fs::create_dir_all(&scratch);
    let scheduler = Scheduler::new(
        std::sync::Arc::new(graph),
        std::sync::Arc::new(NoCache) as std::sync::Arc<dyn CacheProvider>,
        std::sync::Arc::new(
            hbr_events::Journal::open(
                &scratch,
                &hbr_events::BuildId::parse("scale-graphs").expect("id"),
            )
            .expect("journal"),
        ),
        1,
        hbr_events::BuildId::parse("scale-graphs").expect("id"),
        &scratch,
    );
    let order = scheduler.dry_schedule().expect("the plan walks");
    println!(
        "planned {} actions (the interned arena walk)",
        black_box(order.len())
    );

    let Some(rss) = peak_rss_bytes() else {
        eprintln!("peak RSS is unavailable off Linux (no /proc/self/status)");
        return ExitCode::from(1);
    };
    println!("peak rss (VmHWM): {rss} bytes");

    if record {
        let ledger_file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../bench/ledger.jsonl")
            .canonicalize()
            .expect("the repo ledger exists");
        let row = hbr_bench::ledger::LedgerRow {
            schema: "bench-ledger-v1".to_owned(),
            claim: "plan-peak-rss-1m-actions-bytes".to_owned(),
            app: "hbr-graph".to_owned(),
            scenario: "plan-peak-rss".to_owned(),
            metric: hbr_bench::ledger::Metric::Bytes,
            value: f64::from(u32::try_from(rss).unwrap_or(u32::MAX)),
            mad: None,
            samples: Some(1),
            hardware: true,
            stamps: Some(probe_stamps()),
            script: "crates/hbr-graph/examples/scale_graphs.rs".to_owned(),
            source: "session-102 real measurement".to_owned(),
            commit: None,
        };
        hbr_bench::ledger::append_row(&ledger_file, &row).expect("the row appends");
        println!("recorded {} into {}", row.claim, ledger_file.display());
    }
    ExitCode::SUCCESS
}
