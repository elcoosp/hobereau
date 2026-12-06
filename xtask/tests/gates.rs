//! T1/T2 tests for the gates runner (HM-03 acceptance pin A2, quoted
//! verbatim per the testing-tiers convention).

use std::fs;
use std::path::PathBuf;

use xtask::error::XtaskError;
use xtask::gates::{Gate, gates, run_gates, workspace_msrv};

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// HM-03 A2: "cargo xtask gates runs exactly the gates CI runs and exits
/// non-zero on the first failure." — the parity half: every gate command
/// line must appear verbatim in the CI workflow.
#[test]
fn a2_gate_list_matches_ci_workflow_commands() {
    let root = repo_root();
    let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("CI workflow exists");
    let msrv = workspace_msrv(&root).expect("workspace rust-version");
    let list = gates(&msrv);
    assert_eq!(list.len(), 8, "G0..G7 are the CI gates");
    for gate in &list {
        assert!(
            ci.contains(&gate.command_line()),
            "CI workflow is missing the exact command of {}: {}",
            gate.id,
            gate.command_line()
        );
    }
}

/// HM-03 A2: "... and exits non-zero on the first failure." — the stop-half:
/// gates after the first failure never run, and the error carries the gate.
#[test]
fn a2_first_failure_stops_the_run_and_is_an_error() {
    let mut ran: Vec<&'static str> = Vec::new();
    let mut runner = |gate: &Gate| {
        ran.push(gate.id);
        if gate.id == "G0" { 101 } else { 0 }
    };
    let error = run_gates(&repo_root(), &mut runner).expect_err("G0 failed");
    match &error {
        XtaskError::GateFailed { gate, exit } => {
            assert_eq!(*gate, "G0");
            assert_eq!(*exit, 101);
        }
        other => panic!("expected GateFailed, got {other:?}"),
    }
    assert_eq!(ran, vec!["G0"], "gates after the first failure never ran");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-1004",
        "gate failures are HBR-coded diagnostics"
    );
}

/// The runner executes every gate in G0..G7 order when all are green.
#[test]
fn all_green_runs_every_gate_in_order() {
    let mut ran: Vec<&'static str> = Vec::new();
    let mut runner = |gate: &Gate| {
        ran.push(gate.id);
        0
    };
    run_gates(&repo_root(), &mut runner).expect("all gates pass");
    assert_eq!(ran, vec!["G0", "G1", "G2", "G3", "G4", "G5", "G6", "G7"]);
}

/// The MSRV gate is pinned to the workspace `rust-version` claim.
#[test]
fn msrv_gate_uses_the_workspace_rust_version() {
    let msrv = workspace_msrv(&repo_root()).expect("rust-version");
    let list = gates(&msrv);
    let g7 = list.last().expect("G7 exists");
    assert_eq!(g7.id, "G7");
    assert!(
        g7.command_line().contains(&format!("+{msrv}")),
        "G7 checks with the claimed MSRV toolchain: {}",
        g7.command_line()
    );
}
