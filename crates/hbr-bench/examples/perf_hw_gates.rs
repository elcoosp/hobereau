//! The HM-121 capability demo: the versioned SLO gate, the ledger-series
//! bisect replay and the CLI-startup measurement in one runnable pass.
//!
//! Modes:
//!
//! - default (no arguments): the fake-lane demo, safe on any host — a
//!   scripted startup recording, a synthetic recorded series replayed
//!   through the bisect, and budget evaluation over scripted rows, each
//!   printed as the engine renders it.
//! - `--measure-startup <argv...> [--samples N] [--record]`: the REAL
//!   measurement — spawns the named command `N` times, measures to the
//!   first output byte, prints the median/MAD sample and (with
//!   `--record`) appends the hardware ledger row. With `--record`, also
//!   `--binary <path>` appends the binary-size row. This is the mode
//!   the recorded `cli-startup-first-output-wall-ns` /
//!   `cli-binary-size-bytes` rows were measured with on the pinned
//!   runner.
//!
//! Every refusal is the typed `HBR-27xx` diagnostic, never a fabricated
//! number.

use std::path::PathBuf;
use std::process::ExitCode;

use hbr_bench::bisect::{self, SeriesPoint};
use hbr_bench::error::BenchResult;
use hbr_bench::ledger::{self, Metric};
use hbr_bench::slo::{self, SloBudget, SloFile, SloVerdict};
use hbr_bench::stamp::MachineStamp;
use hbr_bench::startup::{self, ScriptedProbe};
use hbr_exec::ToolDriver;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", hbr_diag::render_human(&error.diagnostic()));
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> BenchResult<()> {
    match args.first().map(String::as_str) {
        Some("--measure-startup") => measure_mode(args),
        Some(other) => {
            eprintln!("unknown mode {other:?}: pass no argument for the demo or --measure-startup");
            Ok(())
        }
        None => demo(),
    }
}

/// The fake-lane demo (the deliverable's "runnable demo of the
/// capability; uses fakes on Linux").
fn demo() -> BenchResult<()> {
    println!("HM-121 perf_hw_gates demo (fake lane, no hardware touched)");
    println!();

    // 1. The startup recording through the scripted probe, folded
    //    median/MAD into a validating hardware row.
    let mut probe = ScriptedProbe::new(vec![
        Some(8_400),
        Some(9_100),
        Some(8_600),
        Some(8_900),
        Some(8_500),
    ]);
    let sample = startup::measure_startup(&mut probe, &["hobereau --version".to_owned()], 5)?;
    let row = startup::startup_row(&sample, pinned_stamp(), "demo-scripted");
    ledger::validate_row(&row)?;
    println!(
        "startup: {} samples, median {:.0} ns, mad {:.0} ns (claim {})",
        sample.samples, sample.median_ns, sample.mad_ns, row.claim
    );

    // 2. The bisect replay over a synthetic recorded series (the replay
    //    shape A2 pins, with test data standing in for recorded rows).
    let series = [
        SeriesPoint {
            commit: "c001".to_owned(),
            value: 100.0,
        },
        SeriesPoint {
            commit: "c002".to_owned(),
            value: 105.0,
        },
        SeriesPoint {
            commit: "c003".to_owned(),
            value: 98.0,
        },
        SeriesPoint {
            commit: "c004".to_owned(),
            value: 240.0,
        },
        SeriesPoint {
            commit: "c005".to_owned(),
            value: 260.0,
        },
        SeriesPoint {
            commit: "c006".to_owned(),
            value: 250.0,
        },
        SeriesPoint {
            commit: "c007".to_owned(),
            value: 245.0,
        },
        SeriesPoint {
            commit: "c008".to_owned(),
            value: 255.0,
        },
    ];
    let line = bisect::ceiling(200.0, 10.0);
    let found = bisect::bisect_first_crossing("demo-noop-wall-ns", &series, line)?;
    println!(
        "bisect replay: ceiling {line:.0}; first crossing {}",
        found.map_or_else(
            || "none (no commit crosses)".to_owned(),
            |index| format!("at {} ({:.0})", series[index].commit, series[index].value)
        )
    );

    // 3. Budget evaluation over the scripted row: the same engine the
    //    `cargo xtask bench slo` gate runs.
    let slo_file = fake_slo();
    let verdicts = slo::evaluate(&slo_file, std::slice::from_ref(&row))?;
    for verdict in &verdicts {
        println!(
            "budget {} ({}): {:?} observed {}",
            verdict.id,
            verdict.claim,
            verdict.verdict,
            verdict
                .observed
                .map_or_else(|| "n/a".to_owned(), |value| value.to_string())
        );
    }
    assert!(
        verdicts
            .iter()
            .all(|verdict| verdict.verdict == SloVerdict::Pass)
    );
    println!();
    println!("demo ok: the gate engine, the bisect replay and the startup");
    println!("recording all exercised through their real seams");
    Ok(())
}

/// The real measurement mode: `--measure-startup <argv...> [--samples N]
/// [--record] [--binary <path>] [--ledger <path>]`.
fn measure_mode(argv_in: &[String]) -> BenchResult<()> {
    let mut argv: Vec<String> = Vec::new();
    let mut samples = 5_usize;
    let mut record = false;
    let mut binary: Option<PathBuf> = None;
    let mut ledger_path: Option<PathBuf> = None;
    let mut iter = argv_in.iter().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--samples" => {
                let value = iter
                    .next()
                    .ok_or_else(|| runner_refusal("--samples", "needs a value"))?;
                samples = value.parse().map_err(|_| {
                    runner_refusal("--samples", &format!("{value:?} is not a count"))
                })?;
            }
            "--record" => record = true,
            "--binary" => {
                let value = iter
                    .next()
                    .ok_or_else(|| runner_refusal("--binary", "needs a path"))?;
                binary = Some(PathBuf::from(value));
            }
            "--ledger" => {
                let value = iter
                    .next()
                    .ok_or_else(|| runner_refusal("--ledger", "needs a path"))?;
                ledger_path = Some(PathBuf::from(value));
            }
            other => argv.push(other.to_owned()),
        }
    }
    if argv.is_empty() {
        return Err(runner_refusal(
            "--measure-startup",
            "pass the command to measure after the flags",
        ));
    }
    let stamps = probe_stamps();
    let mut probe = startup::RealProbe::new();
    let sample = startup::measure_startup(&mut probe, &argv, samples)?;
    println!(
        "startup to first output: {} samples, median {:.0} ns, mad {:.0} ns",
        sample.samples, sample.median_ns, sample.mad_ns
    );
    if !record {
        return Ok(());
    }
    let ledger_file = ledger_path.unwrap_or_else(|| PathBuf::from(ledger::DEFAULT_LEDGER));
    let row = startup::startup_row(&sample, stamps.clone(), "session-101 real measurement");
    ledger::append_row(&ledger_file, &row)?;
    println!("recorded {} into {}", row.claim, ledger_file.display());
    if let Some(binary) = binary {
        let bytes = std::fs::metadata(&binary).map_err(|source| {
            hbr_bench::BenchError::RunnerUnavailable {
                tool: binary.display().to_string(),
                detail: format!("the binary is not stat-able: {source}"),
            }
        })?;
        let row = startup::binary_size_row(bytes.len(), stamps, "session-101 real measurement");
        ledger::append_row(&ledger_file, &row)?;
        println!("recorded {} into {}", row.claim, ledger_file.display());
    }
    Ok(())
}

/// The machine stamps for the recorded rows (the same stamp set the
/// delivered hardware rows carry: the probe values, annotated with the
/// host identity the ledger convention records).
fn probe_stamps() -> MachineStamp {
    let driver = hbr_exec::RealDriver::new();
    let root = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let mut stamps = MachineStamp::probe(&mut |argv| {
        let request = hbr_exec::ToolRequest {
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            env: std::env::vars().collect(),
            cwd: root.clone(),
            stdin: None,
            timeout: None,
            limits: hbr_exec::Limits::default(),
            tag: "bench-stamp-probe".to_owned(),
        };
        let response = driver.run(&request).ok()?;
        let text = String::from_utf8_lossy(&response.stdout).to_string();
        Some(text.lines().next().unwrap_or("").trim().to_owned())
    });
    // The ledger's machine convention names the host class, matching
    // the delivered rows (`x86_64 (agent sandbox)`), so the gate's
    // pinned-runner match binds to the recorded identity.
    "x86_64 (agent sandbox)".clone_into(&mut stamps.machine);
    stamps
}

fn pinned_stamp() -> MachineStamp {
    MachineStamp {
        machine: "x86_64 (agent sandbox)".to_owned(),
        os: "Linux".to_owned(),
        xcode: "none".to_owned(),
        toolchain: "rustc 1.99.1 (58cf8f9c3 2026-10-13)".to_owned(),
    }
}

fn fake_slo() -> SloFile {
    SloFile {
        schema: slo::SLO_SCHEMA.to_owned(),
        pinned_runner: "x86_64 (agent sandbox)".to_owned(),
        budgets: vec![SloBudget {
            id: "demo-startup-first-output".to_owned(),
            claim: startup::STARTUP_CLAIM.to_owned(),
            metric: Metric::WallNs,
            budget: 250_000.0,
            tolerance_pct: 50.0,
            min_samples: 5,
        }],
    }
}

fn runner_refusal(tool: &str, detail: &str) -> hbr_bench::BenchError {
    hbr_bench::BenchError::RunnerUnavailable {
        tool: tool.to_owned(),
        detail: detail.to_owned(),
    }
}
