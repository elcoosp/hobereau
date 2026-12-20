//! T2 tests for the HM-121 xtask commands (`cargo xtask bench slo` and
//! `cargo xtask bench bisect <claim>`): the delivered-files gate and the
//! recorded-series replay, with synthetic-repo fixtures for the failure
//! halves (the acceptance pins are quoted verbatim per the testing-tiers
//! convention).

use std::fs;
use std::path::PathBuf;

use xtask::bench::{self, BisectOutcome};

/// The repository root (the workspace containing this crate: xtask/
/// sits one level below the root).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// A ledger row as one JSON line (the recorded shape; `commit` rides
/// the additive HM-121 field).
fn row_json(claim: &str, metric: &str, value: f64, commit: Option<&str>) -> String {
    let stamps = r#"{"machine": "x86_64 (agent sandbox)", "os": "Linux", "xcode": "none", "toolchain": "rustc 1.99.1 (58cf8f9c3 2026-10-13)"}"#;
    let commit_json =
        commit.map_or_else(String::new, |commit| format!(r#", "commit": "{commit}""#));
    format!(
        r#"{{"schema": "bench-ledger-v1", "claim": "{claim}", "app": "hobereau", "scenario": "test", "metric": "{metric}", "value": {value}, "mad": null, "samples": 10, "hardware": true, "stamps": {stamps}, "script": "tools/bench/scenarios/test.sh", "source": "test"{commit_json}}}"#
    )
}

/// A synthetic repo carrying a `bench/slo.toml` and a `bench/ledger.jsonl`
/// fixture pair.
fn synthetic_repo(name: &str, slo_toml: &str, ledger_rows: &[String]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("xtask-hm121-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bench")).expect("bench dir");
    fs::write(root.join("bench/slo.toml"), slo_toml).expect("slo fixture");
    fs::write(root.join("bench/ledger.jsonl"), ledger_rows.join("\n")).expect("ledger fixture");
    root
}

const SLO_FIXTURE: &str = "schema = \"bench-slo-v1\"\n\
pinned_runner = \"x86_64 (agent sandbox)\"\n\n\
[[budget]]\n\
id = \"fixture-noop\"\n\
claim = \"fixture-noop-wall-ns\"\n\
metric = \"wall_ns\"\n\
budget = 200.0\n\
tolerance_pct = 10.0\n\
min_samples = 5\n";

/// HM-121 A1: "SLO budgets live in a versioned file and CI fails when
/// the pinned runner exceeds a budget by more than its tolerance." —
/// the delivered repo evaluates clean: every budget passes and the
/// published speedups audit clean.
#[test]
fn a1_the_delivered_repo_passes_the_slo_gate() {
    let root = repo_root();
    let report = bench::bench_slo(&root).expect("the delivered state evaluates");
    assert!(
        !report.rows.is_empty(),
        "the delivered slo.toml carries budgets"
    );
    assert!(
        !report.blocks_ci(),
        "the delivered state is inside every budget: {report:?}"
    );
    assert!(
        report.speedups.claims_speedups >= 2,
        "the CLAIMS speedup rows are audited: {:?}",
        report.speedups
    );
}

/// The A1 failure half: a recorded value beyond the tolerance blocks CI
/// through the same gate command CI runs.
#[test]
fn a1_an_exceeded_budget_blocks_the_gate() {
    let root = synthetic_repo(
        "exceeded",
        SLO_FIXTURE,
        &[row_json(
            "fixture-noop-wall-ns",
            "wall_ns",
            400.0,
            Some("c001"),
        )],
    );
    let report = bench::bench_slo(&root).expect("evaluates");
    assert!(report.blocks_ci(), "400 > ceiling 220 blocks: {report:?}");
    let exceeded = report
        .rows
        .iter()
        .find(|row| row.verdict == hbr_bench::slo::SloVerdict::Exceeded)
        .expect("the exceeded verdict");
    let error = exceeded.error().expect_err("CI-blocking");
    assert!(
        error.to_string().contains("SLO budget exceeded"),
        "the typed diagnostic names the exceedance: {error}"
    );
}

/// HM-121 A2: "xtask bench bisect identifies the first commit crossing
/// a budget on a recorded series (replay test)." — the recorded series
/// (rows carrying commit ids in file order) replays through the xtask
/// command and names `c004`.
#[test]
fn a2_the_bisect_replay_names_the_first_crossing_commit() {
    let root = synthetic_repo(
        "bisect",
        SLO_FIXTURE,
        &[
            row_json("fixture-noop-wall-ns", "wall_ns", 100.0, Some("c001")),
            row_json("fixture-noop-wall-ns", "wall_ns", 105.0, Some("c002")),
            row_json("fixture-noop-wall-ns", "wall_ns", 98.0, Some("c003")),
            row_json("fixture-noop-wall-ns", "wall_ns", 240.0, Some("c004")),
            row_json("fixture-noop-wall-ns", "wall_ns", 260.0, Some("c005")),
        ],
    );
    let outcome = bench::bench_bisect(&root, "fixture-noop-wall-ns").expect("replays");
    let expected = BisectOutcome {
        claim: "fixture-noop-wall-ns".to_owned(),
        budget_id: "fixture-noop".to_owned(),
        // The same expression the engine uses (200 * 1.1 in f64).
        ceiling: hbr_bench::bisect::ceiling(200.0, 10.0),
        series_len: 5,
        crossing: Some(("c004".to_owned(), 240.0)),
    };
    assert_eq!(outcome, expected);
}

/// The A2 replay rendering is golden-pinned (compare-or-update behind
/// `HBR_UPDATE_GOLDENS)`: the recorded series names `c004` in the
/// documented shape.
#[test]
fn a2_the_bisect_replay_rendering_is_golden_pinned() {
    let root = synthetic_repo(
        "bisect-golden",
        SLO_FIXTURE,
        &[
            row_json("fixture-noop-wall-ns", "wall_ns", 100.0, Some("c001")),
            row_json("fixture-noop-wall-ns", "wall_ns", 105.0, Some("c002")),
            row_json("fixture-noop-wall-ns", "wall_ns", 98.0, Some("c003")),
            row_json("fixture-noop-wall-ns", "wall_ns", 240.0, Some("c004")),
            row_json("fixture-noop-wall-ns", "wall_ns", 260.0, Some("c005")),
        ],
    );
    let outcome = bench::bench_bisect(&root, "fixture-noop-wall-ns").expect("replays");
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm121_bisect_replay_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &outcome.render()).expect("the bisect golden");
}

/// The A2 honesty half: rows without commit ids predate the series
/// recording and are skipped — a series of fewer than two committed
/// rows refuses typed instead of guessing.
#[test]
fn a2_the_bisect_refuses_a_series_too_thin_to_replay() {
    let root = synthetic_repo(
        "thin",
        SLO_FIXTURE,
        &[row_json("fixture-noop-wall-ns", "wall_ns", 100.0, None)],
    );
    let error = bench::bench_bisect(&root, "fixture-noop-wall-ns")
        .expect_err("one committed row is not a series");
    assert!(
        matches!(error, hbr_bench::BenchError::BisectSeriesInvalid { .. }),
        "{error:?}"
    );
}

/// The A2 ceiling half: a claim no budget covers refuses typed (the
/// bisect has no ceiling to replay against).
#[test]
fn a2_the_bisect_refuses_a_claim_without_a_budget() {
    let root = synthetic_repo(
        "nobudget",
        SLO_FIXTURE,
        &[row_json("other-claim", "wall_ns", 100.0, Some("c001"))],
    );
    let error = bench::bench_bisect(&root, "other-claim").expect_err("no budget");
    assert!(
        matches!(error, hbr_bench::BenchError::SloUnmeasured { .. }),
        "{error:?}"
    );
}

/// HM-121 A4: "CLI startup to first output meets the recorded budget."
/// — the delivered ledger carries the recorded startup row and the SLO
/// gate evaluates it Pass (the recorded row backs the recorded budget).
#[test]
fn a4_the_recorded_startup_row_meets_its_budget() {
    let root = repo_root();
    let report = bench::bench_slo(&root).expect("the delivered state evaluates");
    let startup = report
        .rows
        .iter()
        .find(|row| row.claim == "cli-startup-first-output-wall-ns")
        .expect("the delivered file budgets CLI startup");
    assert_eq!(startup.verdict, hbr_bench::slo::SloVerdict::Pass);
}
