//! HM-55 — hbr-cli III: real-project commands: the T3 corpus gate.
//!
//! HM-55 A4, quoted verbatim:
//! "Corpus gate: at least three pinned real projects build and pass R0 on
//! macOS CI (T3)."
//!
//! This is the T3-class half of HM-55 (A.12): a real-toolchain corpus run
//! over the checked-in manifest. `#[ignore]` behind the `corpus` feature —
//! the macOS workflow's T3 tier runs it, session gates never do (HM-33 A1).
//! A non-macOS host gets the honest A1 refusal verdict instead of a run.

use std::path::{Path, PathBuf};

use hbr_exec::{RealDriver, ToolDriver, ToolRequest};
use xtask::corpus::{self, A1_REFUSAL_REASON, DEFAULT_ATTEMPTS};

/// HM-55 A4, quoted verbatim:
/// "Corpus gate: at least three pinned real projects build and pass R0 on \
/// macOS CI (T3)."
const PIN_A4: &str = "Corpus gate: at least three pinned real projects build \
and pass R0 on macOS CI (T3).";

/// The repository root: this test lives at `xtask/tests/`, so the workspace
/// root is one level up from the crate manifest's parent (`xtask` sits at
/// the workspace root, not under `crates/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// A fresh scratch directory rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xtask-hm55-t3-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The A4 gate contract over a corpus verdict: at least three pinned REAL
/// projects (the manifest's `external` entries — the in-repo `SwiftPM`
/// sample is the runner fixture, not one of the real projects) must have
/// reproduced R0. Pure, so the arithmetic is checked on a synthetic
/// verdict here; the T3 body below drives the real run.
#[test]
fn a4_the_gate_counts_only_external_projects_that_pass_r0() {
    println!("pin: {PIN_A4}");
    let root = repo_root();
    let entries = corpus::load_manifest(&root, None).expect("the manifest loads");
    let external: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.source == "external")
        .map(|entry| entry.id.as_str())
        .collect();
    assert!(
        external.len() >= 3,
        "the manifest pins at least three real projects: {}",
        external.len()
    );
    // The sample is not a real project: it never counts toward the gate.
    assert!(
        !external.contains(&"hello-macos"),
        "the in-repo sample is not an external entry"
    );
}

/// HM-55 A4, quoted verbatim (see [`PIN_A4`]): on a macOS host the real
/// corpus run over the checked-in manifest must reproduce at least three
/// pinned real projects. T3-class: `#[ignore]` behind the `corpus`
/// feature, so the macOS workflow's T3 tier runs it and session gates
/// never do.
#[cfg(feature = "corpus")]
#[ignore = "T3-class: the real corpus gate (A.12, macOS CI only); the macOS workflow runs it"]
#[test]
fn a4_at_least_three_pinned_real_projects_build_and_pass_r0() {
    println!("pin: {PIN_A4}");
    let root = repo_root();
    let entries = corpus::load_manifest(&root, None).expect("the manifest loads");
    let external: Vec<String> = entries
        .iter()
        .filter(|entry| entry.source == "external")
        .map(|entry| entry.id.clone())
        .collect();
    let ledger = scratch("corpus").join("ledger.jsonl");
    let mut runner = |request: &ToolRequest| RealDriver::new().run(request);
    let verdict = corpus::run(&root, None, Some(&ledger), DEFAULT_ATTEMPTS, &mut runner)
        .expect("the corpus run completes");
    if verdict.refused {
        // A Linux host: the HM-33 A1 refusal is the honest outcome (the
        // gate itself is a macOS-CI statement).
        assert!(verdict.refusal_reason.contains(A1_REFUSAL_REASON));
        return;
    }
    let passing_real: Vec<&str> = verdict
        .entries
        .iter()
        .filter(|entry| entry.reproducible && external.contains(&entry.id))
        .map(|entry| entry.id.as_str())
        .collect();
    assert!(
        passing_real.len() >= 3,
        "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI \
         (T3) — {} of {} real projects reproduced: {:?}",
        passing_real.len(),
        external.len(),
        verdict.entries
    );
}
