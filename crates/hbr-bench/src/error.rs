//! The typed `hbr-bench` errors, mapped into the registry's `HBR-27xx`
//! block (HM-65): every refusal — an unbacked claim, a regressed hot
//! path, an unstamped hardware row, a missing scenario script — is a
//! stable diagnostic, never a silent pass.

use std::io;

use hbr_diag::codes::{
    BENCH_BASELINE_MISSING, BENCH_BISECT_SERIES_INVALID, BENCH_CLAIM_UNBACKED,
    BENCH_INSTRUCTION_REGRESSION, BENCH_LEDGER_INVALID, BENCH_RUNNER_UNAVAILABLE,
    BENCH_SCENARIO_UNSCRIPTED, BENCH_SLO_BUDGET_EXCEEDED, BENCH_SLO_INVALID,
    BENCH_SLO_RUNNER_MISMATCH, BENCH_SLO_SAMPLES_INSUFFICIENT, BENCH_SLO_UNMEASURED,
    BENCH_SPEEDUP_UNPINNED, BENCH_STAMP_MISSING,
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
    /// The SLO budget file is missing, unreadable or violates the
    /// `bench-slo-v1` schema (`HBR-2708`, HM-121 A1: "SLO budgets live
    /// in a versioned file").
    #[error("SLO budget file invalid at {path}: {detail}")]
    SloInvalid {
        /// The SLO file (default `bench/slo.toml`).
        path: String,
        /// What exactly failed.
        detail: String,
    },
    /// A recorded value on the pinned runner exceeds the budget by more
    /// than its tolerance (`HBR-2709`, HM-121 A1: "CI fails when the
    /// pinned runner exceeds a budget by more than its tolerance"). The
    /// gate fails the PR.
    #[error(
        "SLO budget exceeded: {id} {observed} vs budget {budget} \
         (+{delta_pct:.1}% > {tolerance_pct:.1}% tolerance)"
    )]
    SloExceeded {
        /// The budget id from the SLO file.
        id: String,
        /// The recorded (median) value.
        observed: f64,
        /// The budget value.
        budget: f64,
        /// The exceedance percentage over the budget.
        delta_pct: f64,
        /// The budget's configured tolerance percentage.
        tolerance_pct: f64,
    },
    /// No SLO budget covers the claim (`HBR-2710`). The bisect raises
    /// it when the claim it is asked to replay has no ceiling to bisect
    /// against.
    #[error("no SLO budget covers claim {claim}: {detail}")]
    SloUnmeasured {
        /// The claim id.
        claim: String,
        /// What exactly is missing.
        detail: String,
    },
    /// Rows exist for the claim, but none on the pinned runner named by
    /// the SLO file (`HBR-2711`, HM-121 A1/A3: a row from another
    /// machine never satisfies a budget or a published speedup).
    #[error("SLO budget {id} has no ledger row on the pinned runner {runner}: {detail}")]
    SloRunnerMismatch {
        /// The budget id from the SLO file.
        id: String,
        /// The pinned runner identity.
        runner: String,
        /// What exactly failed.
        detail: String,
    },
    /// The best pinned-runner row carries fewer samples than the
    /// budget's noise policy requires (`HBR-2712`, scope: "Noise
    /// controls; regression gate with tolerance"). The gate refuses
    /// instead of passing a thin sample set.
    #[error("SLO budget {id} needs at least {minimum} samples: {claim} recorded {observed}")]
    SloSamplesInsufficient {
        /// The budget id from the SLO file.
        id: String,
        /// The claim id of the thin row.
        claim: String,
        /// The policy minimum.
        minimum: usize,
        /// The recorded sample count.
        observed: usize,
    },
    /// The recorded series is unusable for the bisect (`HBR-2713`,
    /// HM-121 A2): fewer than two points, duplicate commit ids, or a
    /// bisect/linear-verifier disagreement (non-monotone crossing).
    #[error("bisect series invalid: {claim}: {detail}")]
    BisectSeriesInvalid {
        /// The claim the series was recorded for.
        claim: String,
        /// What exactly failed.
        detail: String,
    },
    /// A published speedup maps to no ledger row recorded on the pinned
    /// runner (`HBR-2714`, HM-121 A3: "Every published speedup in
    /// README and docs maps to a ledger row produced on the pinned
    /// hardware").
    #[error("published speedup is not backed by a pinned-hardware ledger row: {claim}: {detail}")]
    SpeedupUnpinned {
        /// The claim id (or the offending file for prose speedups).
        claim: String,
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
            Self::SloInvalid { path, detail } => Diagnostic::new(
                Code::new(BENCH_SLO_INVALID),
                format!("SLO budget file invalid at {path}: {detail}"),
                "fix bench/slo.toml against the bench-slo-v1 schema: one unique id per \
                 budget, a positive finite budget, a tolerance in 0..=100, a known metric \
                 and a named pinned runner; the gate never guesses a malformed budget",
            )
            .with_context("origin", "hbr-bench")
            .with_context("detail", detail.as_str()),
            Self::SloExceeded {
                id,
                observed,
                budget,
                delta_pct,
                tolerance_pct,
            } => Diagnostic::new(
                Code::new(BENCH_SLO_BUDGET_EXCEEDED),
                format!(
                    "SLO budget exceeded: {id} {observed} vs budget {budget} \
                     (+{delta_pct:.1}% > {tolerance_pct:.1}% tolerance)"
                ),
                "profile the regression against the recorded row before merging; if the \
                 host or toolchain changed, re-record the row on the pinned runner and \
                 raise the budget deliberately in bench/slo.toml with the re-run as \
                 evidence",
            )
            .with_context("origin", "hbr-bench")
            .with_context("id", id.as_str())
            .with_context("observed", observed.to_string())
            .with_context("budget", budget.to_string()),
            Self::SloUnmeasured { claim, detail } => Diagnostic::new(
                Code::new(BENCH_SLO_UNMEASURED),
                format!("no SLO budget covers claim {claim}: {detail}"),
                "add the budget to bench/slo.toml with its recorded ledger row, or drop \
                 the claim; a bisect without a budget has no ceiling to bisect against",
            )
            .with_context("origin", "hbr-bench")
            .with_context("claim", claim.as_str())
            .with_context("detail", detail.as_str()),
            Self::SloRunnerMismatch { id, runner, detail } => Diagnostic::new(
                Code::new(BENCH_SLO_RUNNER_MISMATCH),
                format!("SLO budget {id} has no ledger row on the pinned runner {runner}: {detail}"),
                "record the claim on the pinned runner named in bench/slo.toml; a row \
                 from another machine never satisfies the budget",
            )
            .with_context("origin", "hbr-bench")
            .with_context("id", id.as_str())
            .with_context("runner", runner.as_str()),
            Self::SloSamplesInsufficient {
                id,
                claim,
                minimum,
                observed,
            } => Diagnostic::new(
                Code::new(BENCH_SLO_SAMPLES_INSUFFICIENT),
                format!("SLO budget {id} needs at least {minimum} samples: {claim} recorded {observed}"),
                "re-run the recording script until the noise policy's sample count is \
                 met; a thin sample set cannot separate signal from noise, so the gate \
                 refuses instead of passing",
            )
            .with_context("origin", "hbr-bench")
            .with_context("id", id.as_str())
            .with_context("claim", claim.as_str()),
            Self::BisectSeriesInvalid { claim, detail } => Diagnostic::new(
                Code::new(BENCH_BISECT_SERIES_INVALID),
                format!("bisect series invalid: {claim}: {detail}"),
                "record at least two commits with unique ids in file order and a \
                 monotone crossing (a non-monotone series has no well-defined bisect); \
                 the linear verifier's disagreement is the evidence",
            )
            .with_context("origin", "hbr-bench")
            .with_context("claim", claim.as_str())
            .with_context("detail", detail.as_str()),
            Self::SpeedupUnpinned { claim, detail } => Diagnostic::new(
                Code::new(BENCH_SPEEDUP_UNPINNED),
                format!("published speedup is not backed by a pinned-hardware ledger row: {claim}: {detail}"),
                "record the speedup on the pinned runner named in bench/slo.toml and \
                 cite its ledger row (a `(ledger: <claim>)` citation for prose, the \
                 ledger cell for CLAIMS), or delete the published number",
            )
            .with_context("origin", "hbr-bench")
            .with_context("claim", claim.as_str())
            .with_context("detail", detail.as_str()),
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
