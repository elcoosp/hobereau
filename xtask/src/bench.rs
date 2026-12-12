//! The HM-65 bench commands (`cargo xtask bench <claims|scenarios|gate>`):
//! the claims backing check (A1), the scenario matrix validation (A4)
//! and the deterministic Linux instruction-count gate (A2).
//!
//! Every spawn rides the `hbr-exec` [`RealDriver`] seam (HM-07 A1): the
//! gate builds the `hot-path` binary, verifies the measurement runner is
//! installed, captures each hot path under callgrind and parses the `Ir`
//! summary through the shared `hbr-bench` engine. A missing runner or a
//! missing baseline is an honest refusal (the A.11 exit 2), never a
//! fabricated measurement.

use std::path::{Path, PathBuf};

use hbr_bench::BenchError;
use hbr_bench::instruction::{self, Baseline, GateReport, HotPath};
use hbr_exec::ToolDriver;

use crate::error::{XtaskError, XtaskResult};

/// The measurement tool the gate requires (installed by the Linux CI
/// `bench-gate` job).
const CALLGRIND_TOOL: &str = "valgrind";

/// The `cargo xtask bench claims` command (A1): validates the delivered
/// CLAIMS file against the ledger, through the same engine
/// `docs-check` calls.
///
/// # Errors
///
/// [`XtaskError::BenchStep`] when a claim is not backed.
pub fn bench_claims(root: &Path) -> XtaskResult<hbr_bench::claims::ClaimsReport> {
    hbr_bench::claims::validate_claims(root).map_err(|error| bench_step("claims", &error))
}

/// The `cargo xtask bench scenarios` command (A4): validates the matrix
/// against the checkout.
///
/// # Errors
///
/// [`XtaskError::BenchStep`] when a scenario is unscripted.
pub fn bench_scenarios(root: &Path) -> XtaskResult<hbr_bench::scenario::MatrixReport> {
    hbr_bench::scenario::validate_matrix(root).map_err(|error| bench_step("scenarios", &error))
}

/// The gate runner: builds the `hot-path` binary once, then captures
/// each hot path under callgrind and returns the `Ir` total.
struct CallgrindRunner {
    driver: hbr_exec::RealDriver,
    binary: PathBuf,
    capture: PathBuf,
    root: PathBuf,
}

impl CallgrindRunner {
    /// Verifies the measurement runner is installed and builds the
    /// `hot-path` binary (release: the gate measures the shipped code).
    ///
    /// # Errors
    ///
    /// [`BenchError::RunnerUnavailable`] when valgrind is absent or the
    /// build fails.
    fn prepare(root: &Path) -> hbr_bench::BenchResult<Self> {
        let driver = hbr_exec::RealDriver::new();
        let probe = driver
            .run(&tool_request(
                root,
                &[CALLGRIND_TOOL.to_owned(), "--version".to_owned()],
                "bench-probe-valgrind",
            ))
            .map_err(|diagnostic| BenchError::RunnerUnavailable {
                tool: CALLGRIND_TOOL.to_owned(),
                detail: diagnostic.message().to_owned(),
            })?;
        if probe.exit != 0 {
            return Err(BenchError::RunnerUnavailable {
                tool: CALLGRIND_TOOL.to_owned(),
                detail: format!("`{CALLGRIND_TOOL} --version` exited {}", probe.exit),
            });
        }
        let build = driver
            .run(&tool_request(
                root,
                &[
                    "build".to_owned(),
                    "--release".to_owned(),
                    "-p".to_owned(),
                    "hbr-bench".to_owned(),
                    "--bin".to_owned(),
                    "hot-path".to_owned(),
                ],
                "bench-build-hot-path",
            ))
            .map_err(|diagnostic| BenchError::RunnerUnavailable {
                tool: "cargo".to_owned(),
                detail: diagnostic.message().to_owned(),
            })?;
        if build.exit != 0 {
            return Err(BenchError::RunnerUnavailable {
                tool: "cargo".to_owned(),
                detail: format!("the hot-path binary build exited {}", build.exit),
            });
        }
        let binary = root.join("target/release/hot-path");
        if !binary.exists() {
            return Err(BenchError::RunnerUnavailable {
                tool: "cargo".to_owned(),
                detail: "the hot-path binary is not where the build leaves it".to_owned(),
            });
        }
        let capture =
            std::env::temp_dir().join(format!("hbr-bench-callgrind-{}.out", std::process::id()));
        Ok(Self {
            driver,
            binary,
            capture,
            root: root.to_path_buf(),
        })
    }

    /// Captures one hot path under callgrind and parses the `Ir`
    /// summary.
    ///
    /// # Errors
    ///
    /// [`BenchError::RunnerUnavailable`] when the capture fails or does
    /// not parse.
    fn measure(&mut self, path: HotPath) -> hbr_bench::BenchResult<u64> {
        let capture_text = self.capture.display().to_string();
        let binary_text = self.binary.display().to_string();
        let response = self
            .driver
            .run(&tool_request(
                &self.root,
                &[
                    CALLGRIND_TOOL.to_owned(),
                    "--tool=callgrind".to_owned(),
                    format!("--callgrind-out-file={capture_text}"),
                    binary_text,
                    path.name().to_owned(),
                ],
                "bench-callgrind",
            ))
            .map_err(|diagnostic| BenchError::RunnerUnavailable {
                tool: CALLGRIND_TOOL.to_owned(),
                detail: diagnostic.message().to_owned(),
            })?;
        if response.exit != 0 {
            return Err(BenchError::RunnerUnavailable {
                tool: CALLGRIND_TOOL.to_owned(),
                detail: format!("the {} capture exited {}", path.name(), response.exit),
            });
        }
        let text = std::fs::read_to_string(&self.capture).map_err(|source| {
            BenchError::RunnerUnavailable {
                tool: CALLGRIND_TOOL.to_owned(),
                detail: format!("the capture is unreadable: {source}"),
            }
        })?;
        instruction::parse_callgrind_summary(&text)
    }
}

/// An `hbr-exec` request from a plain argv (the gate's child processes
/// are `cargo`/`valgrind`, not Apple tools: the inherited env, like the
/// gates runner — recorded in the HM-07 drift section).
fn tool_request(root: &Path, argv: &[String], tag: &str) -> hbr_exec::ToolRequest {
    let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    hbr_exec::ToolRequest {
        argv: argv.to_vec(),
        env,
        cwd: root.to_path_buf(),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: tag.to_owned(),
    }
}

/// Folds a [`BenchError`] into the xtask `BenchStep` variant (the xtask
/// 10xx block has no free code; the crate-level `HBR-27xx` diagnostic
/// rides the detail, following the HM-39 precedent).
fn bench_step(step: &str, error: &BenchError) -> XtaskError {
    XtaskError::BenchStep {
        step: step.to_owned(),
        exit: 1,
        detail: error.to_string(),
    }
}

/// The `cargo xtask bench gate [--update-baseline]` command (A2): runs
/// the instruction-count gate against the checked-in baseline, or
/// re-records the baseline when `--update-baseline` is passed. The
/// verdict maps to the A.11 exit codes: `Ok(report)` gates on
/// `report.pass()` (exit 1 on a regression), and the typed refusals —
/// no measurement runner, no baseline — come back as [`BenchError`] for
/// the CLI to map to exit 2 (an honest refusal, never a fabricated run).
///
/// # Errors
///
/// [`BenchError::RunnerUnavailable`] (no valgrind / build failure),
/// [`BenchError::BaselineMissing`] (no baseline and no
/// `--update-baseline`), [`BenchError::LedgerInvalid`] (the baseline or
/// its parent dir cannot be written).
pub fn bench_gate(root: &Path, update_baseline: bool) -> hbr_bench::BenchResult<GateReport> {
    if update_baseline {
        let mut runner = CallgrindRunner::prepare(root)?;
        let toolchain = probe_toolchain(root)?;
        let mut baseline = Baseline::new(&toolchain);
        for path in HotPath::ALL {
            let observed = runner.measure(path)?;
            baseline.insert(path, observed);
        }
        baseline.save(root)?;
        return Ok(GateReport { rows: Vec::new() });
    }
    let baseline = Baseline::load(root)?;
    let mut runner = CallgrindRunner::prepare(root)?;
    let mut observed = |path: &HotPath| runner.measure(*path);
    let report = instruction::run_gate(&baseline, baseline.threshold_pct, &mut observed)?;
    Ok(report)
}

/// Probes the toolchain identity for the baseline stamp (`rustc
/// --version` through the seam; `unknown` records the failure honestly).
///
/// # Errors
///
/// None: a failed probe records `unknown`.
fn probe_toolchain(root: &Path) -> hbr_bench::BenchResult<String> {
    let driver = hbr_exec::RealDriver::new();
    let response = driver
        .run(&tool_request(
            root,
            &["rustc".to_owned(), "--version".to_owned()],
            "bench-probe-rustc",
        ))
        .map_err(|error| BenchError::RunnerUnavailable {
            tool: "cargo".to_owned(),
            detail: error.message().to_owned(),
        })?;
    let text = String::from_utf8_lossy(&response.stdout).to_string();
    Ok(text.lines().next().unwrap_or("unknown").trim().to_owned())
}
