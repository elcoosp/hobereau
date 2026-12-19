//! The typed `hbr-bench` errors, mapped into the registry's `HBR-27xx`
//! block (HM-65): every refusal — an unbacked claim, a regressed hot
//! path, an unstamped hardware row, a missing scenario script — is a
//! stable diagnostic, never a silent pass.

use std::io;

use hbr_diag::codes::{
    BENCH_BASELINE_MISSING, BENCH_CLAIM_UNBACKED, BENCH_INSTRUCTION_REGRESSION,
    BENCH_LEDGER_INVALID, BENCH_RUNNER_UNAVAILABLE, BENCH_SCENARIO_UNSCRIPTED, BENCH_STAMP_MISSING,
};
use hbr_diag::{Code, Diagnostic};

/// The typed bench error (HM-65 deliverable): every variant maps to its
/// registry diagnostic via [`BenchError::diagnostic`].
#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    /// The bench ledger is missing, unreadable or violates the
    /// `bench-ledger-v1` schema (`HBR-2701`).
    #[error("bench ledger invalid at {path}: {detail}")]
    LedgerInvalid {
        /// The ledger file (default `bench/ledger.jsonl`).
        path: String,
        /// What exactly failed.
        detail: String,
    },
    /// A `docs/CLAIMS.md` number has no script path or no ledger row
    /// behind it (`HBR-2702`, HM-65 A1: "the docs check fails
    /// otherwise").
    #[error("claim is not backed by a script and a ledger row: {claim}: {detail}")]
    ClaimUnbacked {
        /// The claim id from the CLAIMS row.
        claim: String,
        /// What is missing (the script, the ledger row).
        detail: String,
    },
    /// A scenario in the matrix has no checked-in script, or an app dir
    /// is missing (`HBR-2703`, HM-65 A4: "Bench scenarios are scripted").
    #[error("scenario is not scripted: {scenario} at {path}: {detail}")]
    ScenarioUnscripted {
        /// The scenario name (`clean`, `no-op`, ...).
        scenario: String,
        /// The missing script path (or the app dir).
        path: String,
        /// What exactly failed.
        detail: String,
    },
    /// A hardware ledger row lacks one of the machine, OS, Xcode or
    /// toolchain stamps (`HBR-2704`, HM-65 A3).
    #[error("hardware row is missing a stamp: {claim} lacks {field}")]
    StampMissing {
        /// The claim id of the row.
        claim: String,
        /// The missing stamp field (`machine`, `os`, `xcode`,
        /// `toolchain`).
        field: String,
    },
    /// The instruction baseline does not cover a hot path, or the
    /// baseline file is absent (`HBR-2705`). The gate refuses rather
    /// than guessing a baseline; the remediation is one command.
    #[error("instruction baseline is missing an entry for {path}")]
    BaselineMissing {
        /// The hot-path name (`pack-put`, ...).
        path: String,
    },
    /// A hot-path instruction count regressed beyond the threshold
    /// (`HBR-2706`, HM-65 A2). The gate fails the PR.
    #[error(
        "instruction count regressed: {path} {observed} vs baseline {baseline} \
         (+{delta_pct:.1}% > {threshold_pct:.1}% threshold)"
    )]
    InstructionRegression {
        /// The hot-path name (`pack-put`, ...).
        path: String,
        /// The recorded baseline instruction count.
        baseline: u64,
        /// The observed instruction count.
        observed: u64,
        /// The regression percentage.
        delta_pct: f64,
        /// The configured threshold percentage.
        threshold_pct: f64,
    },
    /// The measurement tool (callgrind) is unavailable on this host
    /// (`HBR-2707`): the honest A.11 refusal — exit 2 at the CLI, never
    /// a fabricated number.
    #[error("measurement runner unavailable: {tool}: {detail}")]
    RunnerUnavailable {
        /// The missing tool (`callgrind`).
        tool: String,
        /// What exactly failed.
        detail: String,
    },
}

/// A convenience alias.
pub type BenchResult<T> = Result<T, BenchError>;

impl BenchError {
    /// The registry diagnostic for this error (A.10: stable codes; the
    /// remediation never names an absolute path).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::LedgerInvalid { path, detail } => Diagnostic::new(
                Code::new(BENCH_LEDGER_INVALID),
                format!("bench ledger invalid at {path}: {detail}"),
                "check that the ledger is newline-delimited JSON with one \
                 bench-ledger-v1 row per line; repair or truncate the damaged line, \
                 never rewrite recorded rows",
            )
            .with_context("origin", "hbr-bench")
            .with_context("detail", detail.as_str()),
            Self::ClaimUnbacked { claim, detail } => Diagnostic::new(
                Code::new(BENCH_CLAIM_UNBACKED),
                format!("claim is not backed by a script and a ledger row: {claim}: {detail}"),
                "record the measurement first (run the script named in the claim and \
                 append its ledger row), then cite both in the CLAIMS row; delete the \
                 claim if the number is not reproducible",
            )
            .with_context("origin", "hbr-bench")
            .with_context("claim", claim.as_str())
            .with_context("detail", detail.as_str()),
            Self::ScenarioUnscripted {
                scenario,
                path,
                detail,
            } => Diagnostic::new(
                Code::new(BENCH_SCENARIO_UNSCRIPTED),
                format!("scenario is not scripted: {scenario} at {path}: {detail}"),
                "add the checked-in script under tools/bench/scenarios (one script per \
                 scenario) or drop the scenario from the matrix; a scenario that cannot \
                 be replayed from a clean checkout is not a claim",
            )
            .with_context("origin", "hbr-bench")
            .with_context("scenario", scenario.as_str()),
            Self::StampMissing { claim, field } => Diagnostic::new(
                Code::new(BENCH_STAMP_MISSING),
                format!("hardware row is missing a stamp: {claim} lacks {field}"),
                "record the machine, OS, Xcode and toolchain stamps on every hardware \
                 row (hbr_bench::stamp::MachineStamp::probe); a number without a \
                 machine identity is not a claim",
            )
            .with_context("origin", "hbr-bench")
            .with_context("claim", claim.as_str())
            .with_context("field", field.as_str()),
            Self::BaselineMissing { path } => Diagnostic::new(
                Code::new(BENCH_BASELINE_MISSING),
                format!("instruction baseline is missing an entry for {path}"),
                "run `cargo xtask bench gate --update-baseline` on a clean checkout of \
                 the main commit and commit the refreshed bench/baselines file; the \
                 gate never invents a baseline",
            )
            .with_context("origin", "hbr-bench")
            .with_context("path", path.as_str()),
            Self::InstructionRegression {
                path,
                baseline,
                observed,
                delta_pct,
                threshold_pct,
            } => Diagnostic::new(
                Code::new(BENCH_INSTRUCTION_REGRESSION),
                format!(
                    "instruction count regressed: {path} {observed} vs baseline {baseline} \
                     (+{delta_pct:.1}% > {threshold_pct:.1}% threshold)"
                ),
                "profile the regression against the baseline commit before merging; if \
                 the toolchain changed, re-baseline on the clean main commit with \
                 `cargo xtask bench gate --update-baseline` and record the bump",
            )
            .with_context("origin", "hbr-bench")
            .with_context("path", path.as_str())
            .with_context("baseline", baseline.to_string())
            .with_context("observed", observed.to_string()),
            Self::RunnerUnavailable { tool, detail } => Diagnostic::new(
                Code::new(BENCH_RUNNER_UNAVAILABLE),
                format!("measurement runner unavailable: {tool}: {detail}"),
                "run the gate on Linux CI where the deterministic measurement runner is \
                 installed, or install the tool locally; this host never fabricates a \
                 stand-in measurement",
            )
            .with_context("origin", "hbr-bench")
            .with_context("tool", tool.as_str()),
        }
    }
}

/// A ledger file read failure folded into [`BenchError::LedgerInvalid`]
/// (the io detail rides the message).
pub(crate) fn ledger_io(path: &std::path::Path, source: &io::Error) -> BenchError {
    BenchError::LedgerInvalid {
        path: path.display().to_string(),
        detail: source.to_string(),
    }
}
