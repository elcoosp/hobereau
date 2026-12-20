//! The HM-119 A3/A4 pins (`xtask/tests/mutants_pins.rs`): the ratchet
//! cannot decrease, the floors equal the last measured entry, and the
//! nightly chaos lane executes ten thousand schedules and logs the
//! seeds — enforced against the real repository files.

use std::path::PathBuf;

/// A temp root carrying the real ratchet and workflows (the negative
/// tests mutate the ratchet copy).
fn staged_root() -> (tempfile::TempDir, PathBuf) {
    let root = repo_root();
    let dir = tempfile::TempDir::new().expect("temp root");
    std::fs::create_dir_all(dir.path().join("tools/mutants")).expect("tools dir");
    std::fs::create_dir_all(dir.path().join(".github/workflows")).expect("workflows dir");
    let ratchet = dir.path().join("tools/mutants/ratchet.toml");
    std::fs::copy(root.join("tools/mutants/ratchet.toml"), &ratchet).expect("ratchet copied");
    for workflow in ["mutants.yml", "chaos.yml"] {
        std::fs::copy(
            root.join(".github/workflows").join(workflow),
            dir.path().join(".github/workflows").join(workflow),
        )
        .expect("workflow copied");
    }
    (dir, ratchet)
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level under the repo root")
        .to_path_buf()
}

/// **A3** "Mutation score for hbr-fs, hbr-cas and hbr-graph meets the
/// ratchet file and cannot decrease."
#[test]
fn a3_ratchet_check_is_green_over_the_real_tree() {
    let report = xtask::mutants::check(&repo_root()).expect("the ratchet check is green");
    assert_eq!(
        report.floors.len(),
        3,
        "exactly the scope crates have floors"
    );
    for crate_name in ["hbr-fs", "hbr-cas", "hbr-graph"] {
        assert!(
            report.floors.contains_key(crate_name),
            "{crate_name} floored"
        );
    }
    assert!(
        report.history_entries >= 3,
        "every crate has at least one measured entry"
    );
}

/// **A3** (the cannot-decrease mechanism): a history that decreases
/// fails the check with the registered refusal.
#[test]
fn a3_a_decreasing_history_fails_the_check() {
    let (dir, ratchet) = staged_root();
    let text = std::fs::read_to_string(&ratchet).expect("read");
    let lowered = text.replace(
        &format!("[[history]]\ncrate = \"hbr-cas\"\nscore = {}", 0),
        "[[history]]\ncrate = \"hbr-cas\"\nscore = 5\n\n[[history]]\ncrate = \"hbr-cas\"\nscore = 3",
    );
    assert_ne!(lowered, text, "the mutation applies");
    std::fs::write(&ratchet, lowered).expect("write");
    let error = xtask::mutants::check(dir.path()).expect_err("the decrease refuses");
    assert!(
        format!("{error}").contains("cannot decrease"),
        "the refusal names the ratchet rule: {error}"
    );
}

/// **A3** (the floor/history agreement): a floor that does not equal the
/// last measured entry fails the check.
#[test]
fn a3_a_floor_off_its_history_fails_the_check() {
    let (dir, ratchet) = staged_root();
    let text = std::fs::read_to_string(&ratchet).expect("read");
    let drifted = text.replace("[floors]\nhbr-fs = 0", "[floors]\nhbr-fs = 50");
    assert_ne!(drifted, text, "the mutation applies");
    std::fs::write(&ratchet, drifted).expect("write");
    let error = xtask::mutants::check(dir.path()).expect_err("the drift refuses");
    assert!(
        format!("{error}").contains("last history entry"),
        "the refusal names the agreement rule: {error}"
    );
}

/// **A4** "Nightly runs execute at least ten thousand schedules and log
/// their seeds." — the nightly lane exists, runs the example with the
/// schedule count, and uploads the seeds log.
#[test]
fn a4_nightly_runs_ten_thousand_schedules_and_logs_seeds() {
    let report = xtask::mutants::check(&repo_root()).expect("the parity check is green");
    assert_eq!(
        xtask::mutants::NIGHTLY_SCHEDULES,
        10_000,
        "the A4 schedule contract"
    );
    assert!(
        report.workflows.contains(&"chaos.yml"),
        "the nightly lane is part of the checked parity"
    );
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/chaos.yml"))
        .expect("the workflow reads");
    assert!(workflow.contains("schedules 10000"), "the schedule count");
    assert!(workflow.contains("seeds.ndjson"), "the seeds log");
    assert!(workflow.contains("upload-artifact"), "the artifact upload");
}
