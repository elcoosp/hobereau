//! T1/T2 tests for the HM-121 acceptance pins (quoted verbatim per the
//! testing-tiers convention): the versioned SLO budget file with its
//! tolerance gate, the ledger-series bisect replay, the pinned-hardware
//! speedup audit and the CLI-startup budget.

use std::path::PathBuf;

use hbr_bench::bisect::{self, SeriesPoint};
use hbr_bench::ledger::{self, LedgerRow, Metric};
use hbr_bench::slo::{self, SloVerdict};
use hbr_bench::stamp::MachineStamp;
use hbr_bench::startup::{self, STARTUP_CLAIM, ScriptedProbe, StartupProbe as _};
use hbr_bench::{BenchError, BenchResult};

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// The pinned-runner stamp every delivered hardware row carries (the
/// sandbox the recorded rows were measured on).
fn pinned_stamp() -> MachineStamp {
    MachineStamp {
        machine: "x86_64 (agent sandbox)".to_owned(),
        os: "Linux".to_owned(),
        xcode: "none".to_owned(),
        toolchain: "rustc 1.99.1 (58cf8f9c3 2026-10-13)".to_owned(),
    }
}

/// A hardware ledger row on the pinned runner.
fn pinned_row(claim: &str, metric: Metric, value: f64, samples: usize) -> LedgerRow {
    LedgerRow {
        schema: ledger::LEDGER_SCHEMA.to_owned(),
        claim: claim.to_owned(),
        app: "hello-macos".to_owned(),
        scenario: "clean".to_owned(),
        metric,
        value,
        mad: Some(value * 0.02),
        samples: Some(samples),
        hardware: true,
        stamps: Some(pinned_stamp()),
        script: "crates/hbr-bench/examples/perf_hw_gates.rs".to_owned(),
        source: "test".to_owned(),
        commit: None,
    }
}

/// The delivered SLO file (A1's "versioned file" is the checked-in
/// `bench/slo.toml`).
fn delivered_slo() -> BenchResult<hbr_bench::slo::SloFile> {
    let text = std::fs::read_to_string(repo_root().join(slo::DEFAULT_SLO)).map_err(|source| {
        BenchError::SloInvalid {
            path: slo::DEFAULT_SLO.to_owned(),
            detail: source.to_string(),
        }
    })?;
    slo::parse_slo(&text)
}

/// The delivered ledger (the recorded rows the budgets evaluate against).
fn delivered_ledger() -> BenchResult<Vec<LedgerRow>> {
    ledger::read_ledger(&repo_root().join(ledger::DEFAULT_LEDGER))
}

/// HM-121 A1: "SLO budgets live in a versioned file and CI fails when
/// the pinned runner exceeds a budget by more than its tolerance." —
/// the positive half: the delivered budget file parses, every budget
/// evaluates against the delivered ledger on the pinned runner, and the
/// recorded state passes.
#[test]
fn a1_delivered_slo_file_evaluates_pass_on_the_pinned_runner() {
    let slo_file = delivered_slo().expect("the delivered slo.toml parses");
    assert!(
        !slo_file.budgets.is_empty(),
        "the versioned file carries budgets"
    );
    let rows = delivered_ledger().expect("the delivered ledger reads");
    let verdicts = slo::evaluate(&slo_file, &rows).expect("budgets evaluate");
    assert_eq!(verdicts.len(), slo_file.budgets.len());
    for row in &verdicts {
        assert_eq!(
            row.verdict,
            SloVerdict::Pass,
            "budget {} must pass on the recorded state (observed {:?})",
            row.id,
            row.observed
        );
    }
}

/// HM-121 A1: "... and CI fails when the pinned runner exceeds a budget
/// by more than its tolerance." — a recorded value beyond
/// `budget * (1 + tolerance)` produces the exceeded verdict that blocks
/// CI, while a value inside the tolerance passes.
#[test]
fn a1_exceeding_a_budget_by_more_than_its_tolerance_blocks_ci() {
    let slo_file = delivered_slo().expect("the delivered slo.toml parses");
    let budget = slo_file
        .budgets
        .iter()
        .find(|budget| budget.metric == Metric::WallNs)
        .expect("a wall_ns budget exists");
    let within = pinned_row(&budget.claim, Metric::WallNs, budget.budget, 5);
    let beyond = pinned_row(&budget.claim, Metric::WallNs, budget.budget * 3.0, 5);
    let verdicts = slo::evaluate(&slo_file, &[within, beyond]).expect("evaluates");
    assert!(
        verdicts
            .iter()
            .any(|row| row.verdict == SloVerdict::Exceeded && row.blocks_ci()),
        "the beyond-tolerance row must produce the CI-blocking verdict: {verdicts:?}"
    );
    let only_within = slo::evaluate(
        &slo_file,
        &[pinned_row(&budget.claim, Metric::WallNs, budget.budget, 5)],
    )
    .expect("evaluates");
    assert!(only_within.iter().all(|row| !row.blocks_ci()));
}

/// The A1 noise controls (scope: "Noise controls; regression gate with
/// tolerance"): a row with fewer samples than the budget's noise policy
/// refuses the verdict instead of silently passing, and a row recorded
/// off the pinned runner never satisfies the budget.
#[test]
fn a1_noise_controls_refuse_thin_samples_and_foreign_runners() {
    let slo_file = delivered_slo().expect("the delivered slo.toml parses");
    let budget = &slo_file.budgets[0];
    let thin = pinned_row(&budget.claim, budget.metric, budget.budget, 1);
    let mut foreign = pinned_row(&budget.claim, budget.metric, budget.budget, 5);
    if let Some(stamps) = foreign.stamps.as_mut() {
        stamps.machine = "arm64".to_owned();
    }
    let verdicts = slo::evaluate(&slo_file, &[thin, foreign]).expect("evaluates");
    let verdicts: Vec<_> = verdicts
        .into_iter()
        .filter(|row| row.claim == budget.claim)
        .collect();
    assert!(
        verdicts
            .iter()
            .all(|row| row.verdict == SloVerdict::InsufficientSamples),
        "a below-policy row refuses: {verdicts:?}"
    );
    let mut sole_foreign = pinned_row(&budget.claim, budget.metric, budget.budget, 5);
    if let Some(stamps) = sole_foreign.stamps.as_mut() {
        stamps.machine = "arm64".to_owned();
    }
    let verdicts = slo::evaluate(&slo_file, &[sole_foreign]).expect("evaluates");
    assert!(
        verdicts
            .iter()
            .any(|row| row.verdict == SloVerdict::RunnerMismatch),
        "a row off the pinned runner never satisfies the budget: {verdicts:?}"
    );
}

/// The A1 file contract: the schema string, duplicate ids, an
/// out-of-range tolerance and a non-finite budget are refused typed.
#[test]
fn a1_slo_file_contract_refuses_malformed_budgets() {
    let text = std::fs::read_to_string(repo_root().join(slo::DEFAULT_SLO)).expect("file");
    let base = text
        .trim_start_matches("schema = \"bench-slo-v1\"")
        .to_owned();
    // Wrong schema.
    let wrong = format!("schema = \"bench-slo-v0\"\n{base}");
    let error = slo::parse_slo(&wrong).expect_err("schema");
    assert!(matches!(error, BenchError::SloInvalid { .. }), "{error:?}");
    // Duplicate budget id.
    let dup = slo::parse_slo(&format!(
        "{text}\n\n[[budget]]\nid = \"noop-warm-daemon-hit\"\nclaim = \"x\"\nmetric = \"wall_ns\"\nbudget = 1.0\ntolerance_pct = 1.0\n"
    ))
    .expect_err("duplicate id");
    assert!(matches!(dup, BenchError::SloInvalid { .. }), "{dup:?}");
    // Tolerance out of range.
    let bad_tol = slo::parse_slo(&format!(
        "{text}\n\n[[budget]]\nid = \"extra\"\nclaim = \"x\"\nmetric = \"wall_ns\"\nbudget = 1.0\ntolerance_pct = 200.0\n"
    ))
    .expect_err("tolerance");
    assert!(
        matches!(bad_tol, BenchError::SloInvalid { .. }),
        "{bad_tol:?}"
    );
    // Non-finite budget.
    let nan = slo::parse_slo(&format!(
        "{text}\n\n[[budget]]\nid = \"extra\"\nclaim = \"x\"\nmetric = \"wall_ns\"\nbudget = .nan\ntolerance_pct = 1.0\n"
    ))
    .expect_err("nan budget");
    assert!(matches!(nan, BenchError::SloInvalid { .. }), "{nan:?}");
}

/// The delivered SLO report is golden-pinned (T2 golden over the real
/// files: the rendered verdicts and the speedup audit).
#[test]
fn the_delivered_slo_report_is_golden_pinned() {
    let report = slo::evaluate_file(&repo_root()).expect("the delivered state evaluates");
    let golden = repo_root()
        .join("crates/hbr-bench")
        .join("tests/goldens/hm121_slo_report_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &report.render()).expect("the SLO report golden");
}

/// HM-121 A2: "xtask bench bisect identifies the first commit crossing
/// a budget on a recorded series (replay test)." — the replay fixture
/// series crosses `ceiling = budget * (1 + tolerance)` at `c004`; the
/// bisect identifies it and agrees with the linear verifier.
#[test]
fn a2_bisect_replay_identifies_the_first_crossing_commit() {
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
    let ceiling = bisect::ceiling(200.0, 10.0);
    assert!((ceiling - 220.0).abs() < 1e-9);
    let found =
        bisect::bisect_first_crossing("noop-replay", &series, ceiling).expect("bisect runs");
    assert_eq!(found, Some(3), "the first crossing commit is identified");
    assert_eq!(
        series[found.expect("found")].commit.as_str(),
        "c004",
        "the first crossing commit is identified"
    );
    assert_eq!(
        bisect::linear_first_crossing(&series, ceiling),
        found,
        "the bisect agrees with the linear verifier on the recorded series"
    );
}

/// The A2 refusal half: a series that is too short, carries duplicate
/// commits or is non-monotone (the bisect disagrees with the linear
/// verifier) refuses typed instead of guessing.
#[test]
fn a2_bisect_refuses_unusable_series() {
    let series = [
        SeriesPoint {
            commit: "c001".to_owned(),
            value: 100.0,
        },
        SeriesPoint {
            commit: "c002".to_owned(),
            value: 240.0,
        },
        SeriesPoint {
            commit: "c003".to_owned(),
            value: 90.0,
        },
        SeriesPoint {
            commit: "c004".to_owned(),
            value: 250.0,
        },
    ];
    let error =
        bisect::bisect_first_crossing("noop-replay", &series, 220.0).expect_err("non-monotone");
    assert!(
        matches!(error, BenchError::BisectSeriesInvalid { .. }),
        "{error:?}"
    );
    let short = [SeriesPoint {
        commit: "c001".to_owned(),
        value: 100.0,
    }];
    let error = bisect::bisect_first_crossing("noop-replay", &short, 220.0).expect_err("one point");
    assert!(
        matches!(error, BenchError::BisectSeriesInvalid { .. }),
        "{error:?}"
    );
    let dup = [
        SeriesPoint {
            commit: "c001".to_owned(),
            value: 100.0,
        },
        SeriesPoint {
            commit: "c001".to_owned(),
            value: 105.0,
        },
        SeriesPoint {
            commit: "c002".to_owned(),
            value: 240.0,
        },
    ];
    let error =
        bisect::bisect_first_crossing("noop-replay", &dup, 220.0).expect_err("duplicate commit");
    assert!(
        matches!(error, BenchError::BisectSeriesInvalid { .. }),
        "{error:?}"
    );
}

/// HM-121 A3: "Every published speedup in README and docs maps to a
/// ledger row produced on the pinned hardware." — the delivered
/// repository passes the audit: the CLAIMS speedup rows resolve to
/// hardware `speedup_ratio` rows on the pinned runner and no prose file
/// publishes an uncited speedup.
#[test]
fn a3_published_speedups_map_to_pinned_hardware_rows() {
    let slo_file = delivered_slo().expect("the delivered slo.toml parses");
    let rows = delivered_ledger().expect("the delivered ledger reads");
    let audit = slo::speedup_audit(&repo_root(), &slo_file, &rows).expect("the audit runs");
    assert!(
        audit.claims_speedups >= 2,
        "the CLAIMS speedup rows are audited: {audit:?}"
    );
    assert!(
        audit.violations.is_empty(),
        "every published speedup maps to a pinned-hardware row: {audit:?}"
    );
}

/// The A3 bite: a published speedup whose ledger row is software-only
/// (or absent) is a violation, never a silent pass.
#[test]
fn a3_software_row_backing_a_published_speedup_is_a_violation() {
    let slo_file = delivered_slo().expect("the delivered slo.toml parses");
    let mut rows = delivered_ledger().expect("the delivered ledger reads");
    for row in &mut rows {
        if row.metric == Metric::SpeedupRatio {
            row.hardware = false;
            row.stamps = None;
        }
    }
    let audit = slo::speedup_audit(&repo_root(), &slo_file, &rows).expect("the audit runs");
    assert!(
        !audit.violations.is_empty(),
        "software-only speedup rows must violate the pinned-hardware contract: {audit:?}"
    );
    let error = audit
        .into_error()
        .expect_err("violations fold into the typed error");
    assert!(
        matches!(error, BenchError::SpeedupUnpinned { .. }),
        "{error:?}"
    );
}

/// HM-121 A4: "CLI startup to first output meets the recorded budget."
/// — the scripted probe (the `FakeDriver` lane) records samples, the
/// recorder folds them into a validating ledger row, and the row
/// evaluates Pass against the delivered startup budget; a slow sample
/// set exceeds it.
#[test]
fn a4_startup_samples_meet_the_recorded_budget() {
    let mut fast = ScriptedProbe::new(vec![
        Some(8_400),
        Some(9_100),
        Some(8_600),
        Some(8_900),
        Some(8_500),
    ]);
    let sample = startup::measure_startup(&mut fast, &["hobereau --version".to_owned()], 5)
        .expect("the scripted samples record");
    assert_eq!(sample.samples, 5);
    assert!(sample.median_ns > 0.0);
    let row = startup::startup_row(&sample, pinned_stamp(), "test");
    ledger::validate_row(&row).expect("the startup row validates");
    assert_eq!(row.claim, STARTUP_CLAIM);
    assert_eq!(row.metric, Metric::WallNs);

    let slo_file = delivered_slo().expect("the delivered slo.toml parses");
    let verdicts = slo::evaluate(&slo_file, &[row]).expect("evaluates");
    assert!(
        verdicts
            .iter()
            .any(|row| row.claim == STARTUP_CLAIM && row.verdict == SloVerdict::Pass),
        "the recorded startup meets the budget: {verdicts:?}"
    );

    let mut slow = ScriptedProbe::new(vec![
        Some(90_000_000),
        Some(90_000_000),
        Some(90_000_000),
        Some(90_000_000),
        Some(90_000_000),
    ]);
    let sample = startup::measure_startup(&mut slow, &["hobereau --version".to_owned()], 5)
        .expect("the scripted samples record");
    let verdicts = slo::evaluate(
        &slo_file,
        &[startup::startup_row(&sample, pinned_stamp(), "test")],
    )
    .expect("evaluates");
    assert!(
        verdicts
            .iter()
            .any(|row| row.claim == STARTUP_CLAIM && row.verdict == SloVerdict::Exceeded),
        "a slow startup exceeds the budget: {verdicts:?}"
    );
}

/// The A4 real edge (T2): the real probe spawns a real child process and
/// measures to its first output byte — the seam issues real syscalls,
/// never a fabricated duration.
#[test]
fn a4_real_probe_spawns_a_child_and_measures_to_first_output() {
    let mut probe = startup::RealProbe::new();
    let ns = probe
        .first_output_ns(&[
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            "printf ok".to_owned(),
        ])
        .expect("the child spawns");
    let ns = ns.expect("the child produces output");
    assert!(ns > 0, "the measured duration is positive");
}

/// The delivered ledger carries the recorded startup and binary-size
/// rows (A4's "recorded budget" is backed by a recorded row, never a
/// number without provenance).
#[test]
fn a4_the_delivered_ledger_records_startup_and_binary_size() {
    let rows = delivered_ledger().expect("the delivered ledger reads");
    assert!(
        rows.iter()
            .any(|row| row.claim == STARTUP_CLAIM && row.hardware),
        "the startup row is recorded on real hardware"
    );
    assert!(
        rows.iter()
            .any(|row| row.claim == startup::BINARY_SIZE_CLAIM && row.hardware),
        "the binary-size row is recorded on real hardware"
    );
}
