//! T1/T2 tests for the HM-65 acceptance pins (quoted verbatim per the
//! testing-tiers convention): the claims ledger, the machine stamps, the
//! instruction-count gate and the scenario matrix.

use std::path::PathBuf;

use hbr_bench::claims;
use hbr_bench::instruction::{self, Baseline, HotPath};
use hbr_bench::ledger::{self, LedgerRow, Metric};
use hbr_bench::scenario::{self, Scenario};
use hbr_bench::stamp::MachineStamp;
use hbr_bench::stats;
use hbr_bench::{BenchError, BenchResult};

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// A hardware ledger row with the full stamp set (the A3 shape).
fn hardware_row(claim: &str) -> LedgerRow {
    LedgerRow {
        schema: ledger::LEDGER_SCHEMA.to_owned(),
        claim: claim.to_owned(),
        app: "hello-macos".to_owned(),
        scenario: "clean".to_owned(),
        metric: Metric::WallMs,
        value: 120.0,
        mad: Some(2.5),
        samples: Some(5),
        hardware: true,
        stamps: Some(MachineStamp {
            machine: "arm64".to_owned(),
            os: "Darwin".to_owned(),
            xcode: "Xcode 16.2".to_owned(),
            toolchain: "rustc 1.99.1".to_owned(),
        }),
        script: "tools/bench/scenarios/clean.sh".to_owned(),
        source: "test".to_owned(),
        commit: None,
    }
}

/// HM-65 A1: "Every number in docs/CLAIMS.md has a script path and a
/// ledger row; the docs check fails otherwise." — the positive half: the
/// delivered claims file validates against the shipped ledger.
#[test]
fn a1_delivered_claims_all_have_script_and_ledger_row() {
    let report = claims::validate_claims(&repo_root()).expect("delivered claims validate");
    assert!(
        report.claims >= 1,
        "the shipped CLAIMS.md carries the recorded performance claims"
    );
}

/// HM-65 A1: "...; the docs check fails otherwise." — a claim whose script
/// path does not exist fails validation.
#[test]
fn a1_claim_with_missing_script_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("docs")).expect("docs dir");
    std::fs::create_dir_all(dir.path().join("bench")).expect("bench dir");
    std::fs::write(
        dir.path().join("docs/CLAIMS.md"),
        "# CLAIMS\n\n| claim | value | script | ledger row |\n|---|---|---|---|\n\
         | fast | 1.0x | crates/nope/missing.rs | some-claim |\n",
    )
    .expect("claims file");
    std::fs::write(dir.path().join("bench/ledger.jsonl"), "").expect("empty ledger");
    let error = claims::validate_claims(dir.path()).expect_err("script missing");
    assert!(
        matches!(error, BenchError::ClaimUnbacked { .. }),
        "{error:?}"
    );
}

/// HM-65 A1: a claim whose ledger row is absent fails validation.
#[test]
fn a1_claim_without_ledger_row_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("docs")).expect("docs dir");
    std::fs::create_dir_all(dir.path().join("bench")).expect("bench dir");
    std::fs::write(
        dir.path().join("docs/CLAIMS.md"),
        "# CLAIMS\n\n| claim | value | script | ledger row |\n|---|---|---|---|\n\
         | fast | 1.0x | README.md | ghost-claim |\n",
    )
    .expect("claims file");
    std::fs::write(dir.path().join("bench/ledger.jsonl"), "").expect("empty ledger");
    std::fs::write(dir.path().join("README.md"), "exists").expect("script stub");
    let error = claims::validate_claims(dir.path()).expect_err("ledger row missing");
    assert!(
        matches!(error, BenchError::ClaimUnbacked { .. }),
        "{error:?}"
    );
}

/// HM-65 A2: "The instruction-count gate fails a PR whose hot-path
/// instruction count regresses beyond the threshold on Linux CI." — the
/// gate verdict regresses and the report fails when a hot path blows
/// through the threshold (the compare engine; the callgrind capture
/// itself rides Linux CI).
#[test]
fn a2_gate_fails_when_hot_path_regresses_beyond_threshold() {
    let mut baseline = Baseline::new("rustc 1.99.1");
    for path in HotPath::ALL {
        baseline.insert(path, 1_000_000);
    }
    let mut observed = |path: &HotPath| {
        if *path == HotPath::PackPut {
            BenchResult::Ok(1_500_000_u64)
        } else {
            BenchResult::Ok(1_000_000_u64)
        }
    };
    let report = instruction::run_gate(&baseline, 10.0, &mut observed).expect("gate runs");
    assert!(
        !report.pass(),
        "a 50% pack-put regression must fail the gate"
    );
    let row = report
        .rows
        .iter()
        .find(|row| row.path == HotPath::PackPut)
        .expect("pack-put row");
    assert!(matches!(row.verdict, instruction::Verdict::Regressed));
    assert!((row.delta_pct - 50.0).abs() < 0.001, "{}", row.delta_pct);
}

/// HM-65 A2: a hot path within the threshold passes the gate.
#[test]
fn a2_gate_passes_within_threshold() {
    let mut baseline = Baseline::new("rustc 1.99.1");
    for path in HotPath::ALL {
        baseline.insert(path, 1_000_000);
    }
    let mut observed = |_: &HotPath| BenchResult::Ok(1_050_000_u64);
    let report = instruction::run_gate(&baseline, 10.0, &mut observed).expect("gate runs");
    assert!(report.pass(), "a 5% drift is within the 10% threshold");
}

/// HM-65 A2: a missing baseline refuses with the seeding remediation,
/// never a guess (honest refusal, A.11 exit 2 at the CLI).
#[test]
fn a2_missing_baseline_is_an_honest_refusal() {
    let mut baseline = Baseline::new("rustc 1.99.1");
    baseline.insert(HotPath::DiagRender, 1);
    let error = instruction::check_path(&baseline, HotPath::PbxprojParse, 1_000, 10.0)
        .expect_err("pbxproj-parse is missing from the baseline");
    assert!(
        matches!(error, BenchError::BaselineMissing { .. }),
        "{error:?}"
    );
}

/// HM-65 A3: "Hardware benchmark rows record machine, OS, Xcode and
/// toolchain stamps." — a hardware row without the full stamp set is
/// rejected at append time.
#[test]
fn a3_hardware_row_without_stamps_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ledger.jsonl");
    let mut row = hardware_row("stamped");
    row.stamps = None;
    let error = ledger::append_row(&path, &row).expect_err("stamps missing");
    assert!(
        matches!(error, BenchError::StampMissing { .. }),
        "{error:?}"
    );
}

/// HM-65 A3: a stamped hardware row round-trips through the ledger file.
#[test]
fn a3_stamped_hardware_row_round_trips() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ledger.jsonl");
    ledger::append_row(&path, &hardware_row("stamped")).expect("append");
    let rows = ledger::read_ledger(&path).expect("read back");
    assert_eq!(rows.len(), 1);
    let stamps = rows[0].stamps.as_ref().expect("stamps survive");
    assert_eq!(stamps.machine, "arm64");
    assert_eq!(stamps.xcode, "Xcode 16.2");
    assert_eq!(rows[0].claim, "stamped");
}

/// HM-65 A3: the stamp probe records a value for every field through the
/// injected runner (the hardware-run stamping contract).
#[test]
fn a3_probe_records_all_four_stamps() {
    let mut calls: Vec<Vec<String>> = Vec::new();
    let mut probe = |argv: &[&str]| {
        calls.push(argv.iter().map(|s| (*s).to_owned()).collect());
        Some("Darwin arm64".to_owned())
    };
    let stamps = MachineStamp::probe(&mut probe);
    assert_eq!(stamps.machine, "Darwin arm64");
    assert!(!stamps.os.is_empty(), "os probed");
    assert!(!stamps.toolchain.is_empty(), "toolchain probed");
    assert!(!stamps.xcode.is_empty(), "xcode probed");
    assert_eq!(
        calls.len(),
        4,
        "machine, os, xcode, toolchain probed once each"
    );
}

/// HM-65 A4: "Bench scenarios are scripted and reproducible from a clean
/// checkout." — every scenario in the matrix has a checked-in script and
/// every app dir exists in this repository.
#[test]
fn a4_matrix_scenarios_are_scripted_in_this_checkout() {
    let report = scenario::validate_matrix(&repo_root()).expect("matrix validates");
    assert_eq!(report.scenarios, Scenario::ALL.len());
    assert_eq!(report.combos, report.scenarios * report.apps);
    assert_eq!(
        report.scripts_present, report.combos,
        "every app x scenario combo has its script checked in"
    );
}

/// HM-65 A4: a scenario whose script is missing from the checkout fails
/// validation (the negative half).
#[test]
fn a4_missing_script_fails_matrix_validation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let error = scenario::validate_matrix(dir.path()).expect_err("no scripts here");
    assert!(
        matches!(error, BenchError::ScenarioUnscripted { .. }),
        "{error:?}"
    );
}

/// The median-of-N with MAD aggregation (the hardware-run noise policy).
#[test]
fn median_mad_aggregates_the_samples() {
    let (median, mad) = stats::median_mad(&[12.0, 10.0, 11.0, 30.0, 11.0]).expect("samples");
    assert!((median - 11.0).abs() < 1e-9, "median {median}");
    assert!((mad - 1.0).abs() < 1e-9, "mad {mad}");
}

/// Ledger round-trip: rows survive a JSONL write/read cycle with the
/// schema pinned.
#[test]
fn ledger_round_trip_keeps_the_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ledger.jsonl");
    let mut row = hardware_row("round-trip");
    row.hardware = false;
    row.stamps = None;
    ledger::append_row(&path, &row).expect("append");
    let rows = ledger::read_ledger(&path).expect("read");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].schema, ledger::LEDGER_SCHEMA);
    assert_eq!(rows[0].metric, Metric::WallMs);
}
