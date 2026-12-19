//! T2 tests for the HM-65 bench commands and the docs-check claims
//! enforcement (the acceptance pins are quoted verbatim per the
//! testing-tiers convention).

use std::fs;
use std::path::{Path, PathBuf};

use xtask::bench;
use xtask::docs_check::check;

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// A synthetic repo with the milestone fixtures plus the bench layout
/// (the CLAIMS file and an empty ledger).
fn synthetic_repo(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("xtask-hm65-bench-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("milestones")).expect("milestones dir");
    fs::create_dir_all(root.join("docs/archive")).expect("docs dirs");
    fs::create_dir_all(root.join("bench")).expect("bench dir");
    fs::write(
        root.join("docs/ARCHITECTURE.md"),
        "# hobereau — Architecture v2\n",
    )
    .expect("v2 doc");
    fs::write(root.join("docs/archive/ARCHITECTURE-v1.md"), "# v1\n").expect("v1 doc");
    fs::write(
        root.join("Cargo.toml"),
        "[workspace.package]\nrust-version = \"1.90\"\n",
    )
    .expect("manifest");
    fs::write(
        root.join("ROADMAP.md"),
        "## B.2 Milestone index\n\
         | ID | Title | Release | Size | Lane | Depends on |\n\
         |---|---|---|---|---|---|\n\
         | [HM-01](milestones/HM-01.md) | t1 | v0.1 | S | Core engine | - |\n",
    )
    .expect("roadmap");
    write_milestone(&root, "HM-01");
    fs::write(root.join("bench/ledger.jsonl"), "").expect("empty ledger");
    root
}

fn write_milestone(root: &Path, id: &str) {
    let n: u32 = id[3..].parse().expect("fixture id is HM-<number>");
    let body = format!(
        "---\nid: {id}\nkey: {id}\ntitle: \"t{n}\"\nrelease: v0.1\nkind: feature\nsize: S\n\
         status: done\nlane: core\ncrates: [hbr-diag]\ntiers: [T1]\ndepends_on: []\n---\n\n# {id}\n"
    );
    fs::write(root.join("milestones").join(format!("{id}.md")), body).expect("milestone fixture");
}

/// HM-65 A1: "Every number in docs/CLAIMS.md has a script path and a
/// ledger row; the docs check fails otherwise." — the wiring half: the
/// delivered repo's docs-check passes and counts the shipped claims.
#[test]
fn a1_docs_check_enforces_claims_on_the_delivered_repo() {
    let root = repo_root();
    let report = check(&root).expect("the delivered repo passes docs-check");
    assert!(
        report.claims_checked >= 1,
        "the shipped CLAIMS.md rows are counted by docs-check"
    );
}

/// HM-65 A1: the failure half — a claim without a ledger row fails the
/// docs check (the same path the CLI takes).
#[test]
fn a1_docs_check_fails_on_an_unbacked_claim() {
    let root = synthetic_repo("unbacked");
    fs::write(
        root.join("docs/CLAIMS.md"),
        "# CLAIMS\n\n| claim | value | script | ledger row |\n|---|---|---|---|\n\
         | fast | 1.0x | milestones/HM-01.md | ghost-claim |\n",
    )
    .expect("claims");
    let error = check(&root).expect_err("an unbacked claim must fail docs-check");
    match &error {
        xtask::error::XtaskError::BenchStep { step, detail, .. } => {
            assert_eq!(step, "docs-check claims");
            assert!(detail.contains("ghost-claim"), "{detail}");
        }
        other => panic!("expected a bench step: {other:?}"),
    }
}

/// HM-65 A1: the standalone `bench claims` command validates the
/// delivered claims (the same engine).
#[test]
fn a1_bench_claims_command_validates_the_delivered_claims() {
    let root = repo_root();
    let report = bench::bench_claims(&root).expect("delivered claims validate");
    assert!(report.claims >= 1);
}

/// HM-65 A4: "Bench scenarios are scripted and reproducible from a clean
/// checkout." — the xtask scenarios command validates the delivered
/// matrix.
#[test]
fn a4_bench_scenarios_command_validates_the_delivered_matrix() {
    let root = repo_root();
    let report = bench::bench_scenarios(&root).expect("the delivered matrix validates");
    assert_eq!(report.combos, 14, "7 scenarios x 2 apps");
    assert_eq!(report.scripts_present, report.combos);
}

/// HM-65 A4: a missing script fails the matrix command (the negative
/// half).
#[test]
fn a4_bench_scenarios_command_fails_without_scripts() {
    let root = synthetic_repo("no-scripts");
    let error = bench::bench_scenarios(&root).expect_err("no scripts here");
    match &error {
        xtask::error::XtaskError::BenchStep { step, detail, .. } => {
            assert_eq!(step, "scenarios");
            assert!(
                detail.contains("tools/bench/scenarios/clean.sh"),
                "{detail}"
            );
        }
        other => panic!("expected a bench step: {other:?}"),
    }
}
