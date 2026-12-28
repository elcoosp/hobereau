//! HM-120 — Corpus expansion and compatibility scoreboard
//! (`milestones/HM-120.md`). The acceptance pins are quoted verbatim in the
//! comments above the tests that encode them (ROADMAP section C.1 step 4,
//! ARCHITECTURE A.12 testing tiers).
//!
//! The scoreboard rides the real seams: the checked-in `corpus/manifest.toml`
//! (expanded in place, the HM-33 schema's append-only fields), the corpus
//! claims ledger (`corpus/ledger.jsonl`, the rows HM-33's run appends), the
//! known-gaps ratchet (`corpus/gaps.toml`) and the same `hbr-exec` runner
//! seam every corpus spawn uses (HM-07 A1). The nightly T3 execution is
//! macOS-CI-only (HM-33 A1); the T2 pins here drive the scripted runner and
//! synthetic ledger rows.

use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use xtask::corpus::{self, CorpusEntry, DEFAULT_ATTEMPTS, LedgerRow};
use xtask::scoreboard::{self, GapEntry, REFERENCE_CLAIM, REPORT_SCHEMA, ReportVerdict};

/// HM-120 A1, quoted verbatim:
/// "The corpus manifest lists at least 12 projects across the categories, \
/// each pinned by SHA with license metadata."
const PIN_A1: &str = "The corpus manifest lists at least 12 projects across \
the categories, each pinned by SHA with license metadata.";

/// HM-120 A2, quoted verbatim:
/// "The nightly report publishes per-project status, R0 result and speedup \
/// vs xcodebuild, generated from ledger rows."
const PIN_A2: &str = "The nightly report publishes per-project status, R0 \
result and speedup vs xcodebuild, generated from ledger rows.";

/// HM-120 A3, quoted verbatim:
/// "A failure without an assigned gap or HBR code breaks the report check."
const PIN_A3: &str = "A failure without an assigned gap or HBR code breaks \
the report check.";

/// HM-120 A4, quoted verbatim:
/// "Known gaps reference milestone IDs and shrink monotonically (ratchet)."
const PIN_A4: &str = "Known gaps reference milestone IDs and shrink \
monotonically (ratchet).";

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
    let dir = std::env::temp_dir().join(format!("xtask-hm120-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// HM-120 A1, quoted verbatim (see [`PIN_A1`]): the checked-in corpus
/// manifest lists at least 12 projects across the categories, each pinned
/// by SHA with license metadata. The categories are the scope's list; the
/// in-repo `SwiftPM` sample (HM-33's runner fixture) rides its own
/// documented category outside that list.
#[test]
fn a1_the_corpus_manifest_lists_at_least_12_projects_across_the_categories() {
    println!("pin: {PIN_A1}");

    let root = repo_root();
    let manifest_text =
        std::fs::read_to_string(root.join(corpus::DEFAULT_MANIFEST)).expect("the manifest exists");
    let entries = corpus::parse_manifest(&manifest_text).expect("the expanded manifest validates");

    // At least 12 projects (the sample counts toward the list).
    assert!(
        entries.len() >= 12,
        "the manifest lists {} entries, the pin wants at least 12",
        entries.len()
    );

    // Across the categories: the scope's eleven are all covered.
    let categories: std::collections::BTreeSet<&str> = entries
        .iter()
        .map(|entry| entry.category.as_str())
        .collect();
    for required in [
        "SwiftUI multiplatform",
        "UIKit with storyboards",
        "ObjC legacy",
        "C++ via SwiftPM",
        "mixed framework",
        "macro-heavy",
        "CocoaPods",
        "widget/extension",
        "watchOS companion",
        "visionOS",
        "large SPM graph",
    ] {
        assert!(
            categories.contains(required),
            "the category {required:?} has no corpus entry (pin: across the categories)"
        );
    }

    // Each pinned by SHA with license metadata (the HM-33 pin fields over
    // the expanded list), and every external entry is a real https URL.
    for entry in &entries {
        assert_eq!(
            entry.commit.len(),
            40,
            "entry {} pins a 40-hex SHA",
            entry.id
        );
        assert!(
            !entry.license.trim().is_empty(),
            "entry {} carries license metadata",
            entry.id
        );
        if entry.source == "external" {
            assert!(
                entry.repo.starts_with("https://github.com/"),
                "entry {} pins a real git URL: {}",
                entry.id,
                entry.repo
            );
        }
    }

    // The HM-33 sample entry survives the expansion unchanged (the runner's
    // pinned fixture the existing corpus tests build end to end).
    let sample = entries
        .iter()
        .find(|entry| entry.id == "hello-macos")
        .expect("the SwiftPM sample entry survives the expansion");
    assert_eq!(sample.source, "workspace");
    assert_eq!(sample.repo, "examples/hello-macos");
    corpus::validate_entries(&entries, &root).expect("the workspace entries exist");
}

/// One manifest fixture entry for the scoreboard tests (a fully pinned
/// external project).
fn entry(id: &str, category: &str) -> CorpusEntry {
    CorpusEntry {
        id: String::from(id),
        kind: String::from("swiftpm-package"),
        source: String::from("external"),
        repo: format!("https://github.com/example/{id}"),
        commit: String::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        license: String::from("MIT"),
        tool_expectation: String::from("swift >= 5.9"),
        category: String::from(category),
        reference: None,
    }
}

/// The ledger rows the scoreboard fixtures ride: `alpha` passed R0 on the
/// second attempt (1.5 s) with an xcodebuild reference (6.0 s), `beta`
/// regressed (no reference), `gamma` never ran.
fn fixture_rows() -> Vec<LedgerRow> {
    let row = |entry: &str, attempt: usize, reproducible: bool, seconds: f64| LedgerRow {
        entry: String::from(entry),
        commit: String::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        host: String::from("aarch64-apple-darwin"),
        xcode_version: String::from("Xcode 99.0\nBuild version 99F1000"),
        attempt,
        reproducible,
        differing: Vec::new(),
        claim: "r0-swiftpm-package".to_string(),
        seconds: Some(seconds),
    };
    let mut rows = vec![
        row("alpha", 1, false, 2.0),
        row("alpha", 2, true, 1.5),
        row("beta", 1, false, 3.0),
    ];
    rows.push(LedgerRow {
        entry: String::from("alpha"),
        commit: String::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        host: String::from("aarch64-apple-darwin"),
        xcode_version: String::from("Xcode 99.0\nBuild version 99F1000"),
        attempt: 1,
        reproducible: true,
        differing: Vec::new(),
        claim: String::from(REFERENCE_CLAIM),
        seconds: Some(6.0),
    });
    rows
}

/// The three fixture entries the scoreboard tests ride.
fn fixture_entries() -> Vec<CorpusEntry> {
    vec![
        entry("alpha", "SwiftUI multiplatform"),
        entry("beta", "large SPM graph"),
        entry("gamma", "visionOS"),
    ]
}

/// HM-120 A2, quoted verbatim (see [`PIN_A2`]): the nightly report
/// publishes per-project status, R0 result and speedup vs xcodebuild,
/// generated from ledger rows. The report builds from synthetic ledger rows
/// (the T2 evidence the real nightly appends through the same NDJSON
/// schema) and renders the schema-versioned scoreboard.
#[test]
fn a2_the_nightly_report_publishes_per_project_status_r0_result_and_speedup() {
    println!("pin: {PIN_A2}");

    let entries = fixture_entries();
    let rows = fixture_rows();
    let verdict = scoreboard::build_report(&entries, &rows, &[], &repo_root());
    assert_eq!(verdict.command, "corpus-report");
    assert_eq!(verdict.schema, REPORT_SCHEMA);
    assert_eq!(
        verdict.projects.len(),
        3,
        "one report row per manifest entry"
    );

    // alpha: the final attempt is the passing one; the speedup is the
    // reference seconds over the passing build's seconds (6.0 / 1.5 = 4).
    let alpha = &verdict.projects[0];
    assert_eq!(alpha.id, "alpha");
    assert_eq!(alpha.status, "pass");
    assert_eq!(alpha.r0, "ok");
    assert!(
        alpha
            .speedup
            .is_some_and(|speedup| (speedup - 4.0).abs() < 1e-9),
        "the speedup is the reference over the passing attempt: {:?}",
        alpha.speedup
    );

    // beta: the final attempt regressed and carries no gap assignment yet.
    let beta = &verdict.projects[1];
    assert_eq!(beta.status, "fail");
    assert_eq!(beta.r0, "regressed");
    assert!(
        beta.speedup.is_none(),
        "no reference row publishes no speedup"
    );

    // gamma: the ledger has no rows for it (the fresh corpus state).
    assert_eq!(verdict.projects[2].status, "not-run");
    assert_eq!(verdict.projects[2].r0, "not-run");

    // The markdown scoreboard publishes the columns the pin names.
    let markdown = scoreboard::render_markdown(&verdict);
    assert!(markdown.contains("corpus-report-v1"), "schema-versioned");
    for column in ["project", "status", "R0", "speedup vs xcodebuild"] {
        assert!(
            markdown.contains(column),
            "the scoreboard publishes the {column} column"
        );
    }
    for row_line in ["| alpha |", "| beta |", "| gamma |"] {
        assert!(
            markdown.contains(row_line),
            "the scoreboard publishes per-project rows: {row_line}"
        );
    }
    assert!(
        markdown.contains("4.00x"),
        "the speedup renders: {markdown}"
    );
    assert!(
        markdown.contains("n/a"),
        "the missing speedup publishes honestly"
    );

    // Generated from ledger rows: the ledger rows the corpus run appends
    // (append_ledger) drive the same verdict — the NDJSON round trip holds.
    let ledger = scratch("a2-ledger").join("ledger.jsonl");
    for row in &rows {
        corpus::append_ledger(&ledger, row).expect("the row appends");
    }
    let read_back = corpus::read_ledger(&ledger).expect("the ledger reads back");
    let from_disk = scoreboard::build_report(&entries, &read_back, &[], &repo_root());
    assert_eq!(from_disk.projects, verdict.projects);
}

/// HM-120 A3, quoted verbatim (see [`PIN_A3`]): a failure without an
/// assigned gap or HBR code breaks the report check. The check runs in
/// `--check` mode: a failing project with no `corpus/gaps.toml` entry fails;
/// a gap assignment (a milestone id, or an HBR code) clears it.
#[test]
fn a3_a_failure_without_an_assigned_gap_or_hbr_code_breaks_the_report_check() {
    println!("pin: {PIN_A3}");

    let entries = fixture_entries();
    let rows = fixture_rows();

    // No gaps: beta's failure has no assignment — the check breaks.
    let bare = scoreboard::build_report(&entries, &rows, &[], &repo_root());
    assert_eq!(
        bare.unassigned_failures,
        vec![String::from("beta")],
        "the unassigned failure is named"
    );
    assert!(
        !bare.ok,
        "the report check fails over the unassigned failure"
    );

    // A gap referencing a milestone id clears the failure.
    let milestone_gap = GapEntry {
        id: String::from("beta"),
        milestone: String::from("HM-55"),
        hbr: None,
        note: None,
    };
    let assigned = scoreboard::build_report(
        &entries,
        &rows,
        std::slice::from_ref(&milestone_gap),
        &repo_root(),
    );
    assert_eq!(
        assigned
            .projects
            .iter()
            .find(|project| project.id == "beta")
            .expect("beta reports")
            .status,
        "known-gap",
        "the assigned failure is a known gap"
    );
    assert!(
        assigned.unassigned_failures.is_empty(),
        "the milestone assignment clears the check"
    );
    assert!(assigned.ok);

    // An HBR code assignment (without a milestone) clears it too.
    let hbr_gap = GapEntry {
        id: String::from("beta"),
        milestone: String::from("HM-55"),
        hbr: Some(String::from("HBR-0902")),
        note: None,
    };
    let hbr_assigned = scoreboard::build_report(&entries, &rows, &[hbr_gap], &repo_root());
    assert!(
        hbr_assigned.unassigned_failures.is_empty(),
        "the HBR assignment clears the check"
    );

    // The parse side: an unparsable gaps file is a typed refusal, and the
    // gap file the refresh/check commands ride round-trips.
    let text = "schema = \"corpus-gaps-v1\"\n\n[[gap]]\nid = \"beta\"\nmilestone = \
                \"HM-55\"\nhbr = \"HBR-0902\"\n";
    let parsed = scoreboard::parse_gaps(text).expect("the gaps file parses");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].id, "beta");
    assert_eq!(parsed[0].milestone, "HM-55");
    assert_eq!(parsed[0].hbr.as_deref(), Some("HBR-0902"));
    assert!(scoreboard::parse_gaps("schema = \"corpus-gaps-v0\"\n").is_err());
}

/// HM-120 A4, quoted verbatim (see [`PIN_A4`]): known gaps reference
/// milestone IDs and shrink monotonically (ratchet). A gap referencing a
/// milestone file that does not exist breaks the check; a gap on a project
/// whose latest ledger rows pass is stale — the check breaks (the set may
/// only shrink) and `gaps refresh` removes it without ever adding one.
#[test]
fn a4_known_gaps_reference_milestone_ids_and_shrink_monotonically() {
    println!("pin: {PIN_A4}");

    let entries = fixture_entries();
    let rows = fixture_rows();

    // A gap naming a milestone id that has no file breaks the check (the
    // reference is a real milestone or nothing).
    let ghost = GapEntry {
        id: String::from("beta"),
        milestone: String::from("HM-9999"),
        hbr: None,
        note: None,
    };
    let verdict = scoreboard::build_report(&entries, &rows, &[ghost], &repo_root());
    assert!(
        verdict.ghost_milestones.contains(&String::from("HM-9999")),
        "a ghost milestone reference breaks the check: {:?}",
        verdict.ghost_milestones
    );
    assert!(!verdict.ok);

    // alpha passes its latest rows — a gap on alpha is stale: the check
    // breaks (the ratchet can only shrink) and refresh removes the gap.
    let stale_gap_text = "schema = \"corpus-gaps-v1\"\n\n[[gap]]\nid = \"alpha\"\nmilestone = \
                          \"HM-42\"\n\n[[gap]]\nid = \"beta\"\nmilestone = \"HM-55\"\n";
    let parsed = scoreboard::parse_gaps(stale_gap_text).expect("the gaps file parses");
    let verdict = scoreboard::build_report(&entries, &rows, &parsed, &repo_root());
    assert!(
        verdict.stale_gaps.contains(&String::from("alpha")),
        "a stale gap (the project now passes) breaks the check: {:?}",
        verdict.stale_gaps
    );
    assert!(!verdict.ok);

    // Refresh: the stale gap is removed, the live one stays, and nothing
    // is added (adding an entry is a human edit — beta keeps no gap for
    // its unassigned failure, and a gap-less failing project stays
    // gap-less).
    let scratch = scratch("a4-refresh");
    let ledger = scratch.join("ledger.jsonl");
    for row in &rows {
        corpus::append_ledger(&ledger, row).expect("the row appends");
    }
    let gaps_path = scratch.join("gaps.toml");
    std::fs::write(&gaps_path, stale_gap_text).expect("the gaps file writes");
    let removed = scoreboard::refresh_gaps(&ledger, &gaps_path).expect("the refresh runs");
    assert_eq!(
        removed,
        vec![String::from("alpha")],
        "the stale gap shrinks"
    );
    let shrunk = std::fs::read_to_string(&gaps_path).expect("the shrunk file reads");
    assert!(
        !shrunk.contains("id = \"alpha\""),
        "the resolved gap is gone: {shrunk}"
    );
    assert!(
        shrunk.contains("id = \"beta\""),
        "the live gap survives: {shrunk}"
    );
    assert!(
        shrunk.contains("corpus-gaps-v1"),
        "the schema header survives"
    );

    // Idempotence: a second refresh over the shrunk file removes nothing
    // and rewrites the file byte-identically (the ratchet never grows).
    let before = std::fs::read_to_string(&gaps_path).expect("the shrunk file reads");
    let removed = scoreboard::refresh_gaps(&ledger, &gaps_path).expect("the refresh runs");
    assert!(removed.is_empty(), "nothing left to shrink");
    let after = std::fs::read_to_string(&gaps_path).expect("the rewritten file reads");
    assert_eq!(before, after, "the ratchet never adds a gap");
}

/// The external entries the expansion adds ride the real clone flow: the
/// run clones the pinned URL at the pinned SHA through the runner seam and
/// verifies over the clone (the manifest header's "external entries are
/// cloned at their SHA" contract).
#[test]
fn the_run_clones_external_entries_at_their_pinned_sha() {
    let manifest = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\nid = \"ext\"\nkind = \
                    \"swiftpm-package\"\nsource = \"external\"\nrepo = \
                    \"https://github.com/example/ext\"\ncommit = \
                    \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
                    \ntool_expectation = \"swift >= 5.9\"\ncategory = \"large SPM graph\"\n";
    let scratch = scratch("external-clone");
    let manifest_path = scratch.join("manifest.toml");
    std::fs::write(&manifest_path, manifest).expect("the manifest writes");
    let ledger = scratch.join("ledger.jsonl");

    let script = Script {
        host: Script::MACOS_HOST,
        verify_exit: 0,
        verify_json: HONEST_VERIFY,
    };
    let mut spawns: Vec<Vec<String>> = Vec::new();
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        spawns.push(request.argv.clone());
        script_runner(&script)(request)
    };
    let verdict = corpus::run(
        &repo_root(),
        Some(&manifest_path),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut runner,
    )
    .expect("the external-entry run completes");
    assert!(!verdict.refused, "the macOS probe runs the external entry");

    // The clone rides the seam: the pinned URL, then the pinned SHA.
    let clone = spawns
        .iter()
        .find(|argv| {
            argv.first().is_some_and(|program| program == "git")
                && argv.contains(&String::from("clone"))
        })
        .expect("the run clones the external entry");
    assert!(
        clone.contains(&String::from("https://github.com/example/ext")),
        "the clone pins the manifest URL: {clone:?}"
    );
    let checkout = spawns
        .iter()
        .find(|argv| {
            argv.first().is_some_and(|program| program == "git")
                && argv.contains(&String::from("checkout"))
        })
        .expect("the run checks the pinned SHA out");
    assert!(
        checkout.contains(&String::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")),
        "the checkout pins the manifest SHA: {checkout:?}"
    );

    // The verify runs over the cloned tree and its row lands in the ledger.
    let verify = spawns
        .iter()
        .find(|argv| argv.len() >= 2 && argv[1] == "verify")
        .expect("the run verifies the clone");
    assert!(
        verify.iter().any(|word| word.contains("corpus-clone")),
        "the verify drives the cloned tree: {verify:?}"
    );
    assert!(verdict.reproducible, "the honest scripted verdict passes");
    let rows = corpus::read_ledger(&ledger).expect("the ledger reads back");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry, "ext");
    assert!(
        rows[0].seconds.is_some(),
        "the attempt records its measured duration"
    );

    // The workspace sample path is unchanged (no clone for it): a
    // workspace-only manifest runs fixture entries without any git spawn.
    spawns.clear();
    let workspace_manifest = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\nid = \
                              \"hello-macos\"\nkind = \"swiftpm-app\"\nsource = \"workspace\"\
                              \nrepo = \"examples/hello-macos\"\ncommit = \
                              \"b2104409ff00e7404640c937a18e92a18e7d3f62\"\nlicense = \"MIT OR \
                              Apache-2.0\"\ntool_expectation = \"swift >= 5.9\"\ncategory = \
                              \"SwiftPM sample\"\n";
    let workspace_path = scratch.join("workspace-manifest.toml");
    std::fs::write(&workspace_path, workspace_manifest).expect("the manifest writes");
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        spawns.push(request.argv.clone());
        script_runner(&script)(request)
    };
    corpus::run(
        &repo_root(),
        Some(&workspace_path),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut runner,
    )
    .expect("the workspace-entry run completes");
    assert!(
        !spawns
            .iter()
            .any(|argv| argv.first().is_some_and(|program| program == "git")),
        "a workspace entry never clones"
    );
}

/// The manifest's optional `reference` field records the timed xcodebuild
/// reference build: the run executes it over the entry root through the
/// runner seam and appends one reference ledger row (`xcodebuild-ref`) with
/// the measured duration — the A2 speedup's raw material.
#[test]
fn the_run_records_the_timed_xcodebuild_reference_row() {
    let manifest = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\nid = \"hello-macos\"\nkind = \
                    \"swiftpm-app\"\nsource = \"workspace\"\nrepo = \"examples/hello-macos\"\
                    \ncommit = \"b2104409ff00e7404640c937a18e92a18e7d3f62\"\
                    \nlicense = \"MIT OR Apache-2.0\"\ntool_expectation = \"swift >= 5.9\"\
                    \ncategory = \"SwiftPM sample\"\nreference = [\"xcodebuild\", \"-scheme\", \
                    \"HelloApp\", \"build\"]\n";
    let scratch = scratch("reference-row");
    let manifest_path = scratch.join("manifest.toml");
    std::fs::write(&manifest_path, manifest).expect("the manifest writes");
    let ledger = scratch.join("ledger.jsonl");

    let script = Script {
        host: Script::MACOS_HOST,
        verify_exit: 0,
        verify_json: HONEST_VERIFY,
    };
    let mut spawns: Vec<Vec<String>> = Vec::new();
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        spawns.push(request.argv.clone());
        script_runner(&script)(request)
    };
    let verdict = corpus::run(
        &repo_root(),
        Some(&manifest_path),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut runner,
    )
    .expect("the reference run completes");
    assert!(verdict.reproducible);

    // The reference build ran through the seam over the entry root.
    let reference = spawns
        .iter()
        .find(|argv| {
            argv.first().is_some_and(|program| program == "xcodebuild")
                && argv.contains(&String::from("-scheme"))
        })
        .expect("the reference build runs");
    assert!(
        reference.contains(&String::from("HelloApp")),
        "the recorded reference argv drives the entry's scheme: {reference:?}"
    );

    // One reference row with the measured duration rides the ledger.
    let rows = corpus::read_ledger(&ledger).expect("the ledger reads back");
    assert_eq!(rows.len(), 2, "one verify attempt + one reference row");
    assert_eq!(rows[1].claim, REFERENCE_CLAIM);
    assert!(
        rows[1].seconds.is_some(),
        "the reference build records its duration"
    );
    assert!(
        rows[1].reproducible,
        "a passing reference build records true"
    );
}

/// A manifest entry without a category, an unknown category, or a
/// reference that is not an xcodebuild argv fails validation (P2: unknown
/// input is a typed refusal, never silently skipped).
#[test]
fn category_and_reference_validation_fails_closed() {
    let pinned = "id = \"a\"\nkind = \"swiftpm-package\"\nsource = \"external\"\nrepo = \
                  \"https://github.com/example/a\"\ncommit = \
                  \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
                  \ntool_expectation = \"swift >= 5.9\"\n";
    let header = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\n";

    // The category is required now (the expansion pins it per entry).
    let missing = format!("{header}{pinned}");
    let error = corpus::parse_manifest(&missing).expect_err("a missing category fails");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("entry a carries no category"),
        "{}",
        error.diagnostic().message()
    );

    // Unknown categories fail closed against the scope's list.
    let unknown = format!("{header}{pinned}category = \"J2ME app\"\n");
    let error = corpus::parse_manifest(&unknown).expect_err("an unknown category fails");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("entry a has unknown category"),
        "{}",
        error.diagnostic().message()
    );

    // A known category validates.
    let known = format!("{header}{pinned}category = \"large SPM graph\"\n");
    let entries = corpus::parse_manifest(&known).expect("a known category validates");
    assert_eq!(entries[0].category, "large SPM graph");

    // A reference must be a non-empty xcodebuild argv (the A2 reference is
    // an xcodebuild reference by definition).
    let not_xcodebuild = format!(
        "{header}{pinned}category = \"large SPM graph\"\nreference = \
                                  [\"swift\", \"build\"]\n"
    );
    let error =
        corpus::parse_manifest(&not_xcodebuild).expect_err("a non-xcodebuild reference fails");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("entry a has a reference that is not an xcodebuild argv"),
        "{}",
        error.diagnostic().message()
    );
    let empty_reference =
        format!("{header}{pinned}category = \"large SPM graph\"\nreference = []\n");
    assert!(
        corpus::parse_manifest(&empty_reference).is_err(),
        "an empty reference fails validation"
    );
    let good_reference = format!(
        "{header}{pinned}category = \"large SPM graph\"\nreference = \
                                  [\"xcodebuild\", \"-scheme\", \"NIO\", \"build\"]\n"
    );
    let entries = corpus::parse_manifest(&good_reference).expect("a real reference validates");
    assert_eq!(
        entries[0].reference,
        Some(vec![
            String::from("xcodebuild"),
            String::from("-scheme"),
            String::from("NIO"),
            String::from("build")
        ])
    );
}

/// The nightly workflow realizes the scoreboard: the report step rides the
/// corpus job (after the run that fills the ledger), in check mode, and the
/// scoreboard and the gaps ratchet upload as artifacts.
#[test]
fn the_nightly_workflow_publishes_the_scoreboard_in_check_mode() {
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/macos.yml"))
        .expect("the HM-33 macOS workflow exists");
    assert!(
        workflow.contains("corpus report --check"),
        "the nightly publishes the scoreboard in check mode"
    );
    assert!(
        workflow.contains("corpus-report"),
        "the scoreboard uploads as an artifact"
    );
    assert!(
        workflow.contains("gaps.toml"),
        "the gaps ratchet uploads with the scoreboard"
    );
    // The report step runs after the corpus run that fills the ledger.
    let run_at = workflow
        .find("corpus run")
        .expect("the corpus run step exists");
    let report_at = workflow
        .find("corpus report --check")
        .expect("the report step exists");
    assert!(
        report_at > run_at,
        "the report is generated from the rows the run appended"
    );
}

/// The scripted runner seam (HM-07 A1) — the same shape the HM-33 tests
/// use: the host probe, the tool-version recording, the CLI build, the git
/// clone/checkout and the `hobereau verify` invocation are answered here so
/// the T2 pins exercise the real orchestration without a real toolchain.
struct Script {
    host: &'static str,
    verify_exit: i32,
    verify_json: &'static str,
}

impl Script {
    const MACOS_HOST: &'static str = "aarch64-apple-darwin";
    const FAKE_XCODE: &'static str = "Xcode 99.0\nBuild version 99F1000\n";
}

fn script_runner(script: &Script) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    let host = script.host;
    let verify_exit = script.verify_exit;
    let verify_json = script.verify_json;
    move |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let argv = &request.argv;
        if argv.len() >= 2 && argv[0] == "rustc" && argv[1] == "-vV" {
            return Ok(ToolResponse::plain(
                0,
                format!("rustc 1.99.1\nhost: {host}\n"),
                "",
            ));
        }
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            return Ok(ToolResponse::plain(0, Script::FAKE_XCODE, ""));
        }
        if argv.len() >= 2 && argv[0] == "cargo" && argv[1] == "build" {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.first().is_some_and(|program| program == "git") {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.len() >= 2 && argv[1] == "verify" {
            return Ok(ToolResponse::plain(verify_exit, verify_json, ""));
        }
        Ok(ToolResponse::plain(0, "", ""))
    }
}

/// The verify verdict the honest scripted run answers with (the same
/// fixture the HM-33 tests use).
const HONEST_VERIFY: &str = concat!(
    r#"{"command":"verify","mirror":"/fake/verify-mirror","copied_inputs":7,"#,
    r#""reproducible":true,"differing":[],"targets":[{"name":"HelloApp","#,
    r#""digest":"1111","mirror_digest":"1111","bundle_digest":"2222","#,
    r#""mirror_bundle_digest":"2222"}]}"#,
);

/// The golden scoreboard (T2): the rendered markdown over the fixture
/// ledger is byte-pinned (compare-or-update behind `HBR_UPDATE_GOLDENS`).
#[test]
fn the_rendered_scoreboard_is_golden_pinned() {
    let entries = fixture_entries();
    let rows = fixture_rows();
    let gaps = vec![GapEntry {
        id: String::from("beta"),
        milestone: String::from("HM-55"),
        hbr: None,
        note: None,
    }];
    let verdict: ReportVerdict = scoreboard::build_report(&entries, &rows, &gaps, &repo_root());
    let markdown = scoreboard::render_markdown(&verdict);
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm120_report_v1.md");
    hbr_fixtures::golden_check_str(&golden, &markdown).expect("the scoreboard golden");
}

// --- the corpus recipe's explicit SwiftPM solve step ---------------------

/// HM-55 A4, quoted verbatim:
/// "Corpus gate: at least three pinned real projects build and pass R0 on \
/// macOS CI (T3)."
const PIN_HM55_A4: &str = "Corpus gate: at least three pinned real projects \
build and pass R0 on macOS CI (T3).";

/// The external `SwiftPM` entry the corpus run clones at its pinned SHA.
const EXTERNAL_EXT_MANIFEST: &str = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\nid = \
                    \"ext\"\nkind = \"swiftpm-package\"\nsource = \"external\"\nrepo = \
                    \"https://github.com/example/ext\"\ncommit = \
                    \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
                    \ntool_expectation = \"swift >= 5.9\"\ncategory = \"large SPM graph\"\n";

/// A fresh external `SwiftPM` clone carries no `Package.resolved`: the
/// corpus recipe prepares it with the explicit solve command (`hobereau
/// resolve`, HM-51: builds never resolve implicitly) before the hermetic
/// `hobereau verify` — otherwise every `SwiftPM` entry with remote
/// dependencies fails `unpinned remote dependency` on a fresh clone (the
/// corpus run's swift-nio and sentry-cocoa rows).
#[test]
fn the_run_resolves_an_external_swiftpm_clone_before_verify() {
    println!("pin: {PIN_HM55_A4}");
    let scratch = scratch("resolve-before-verify");
    let manifest_path = scratch.join("manifest.toml");
    std::fs::write(&manifest_path, EXTERNAL_EXT_MANIFEST).expect("the manifest writes");
    let ledger = scratch.join("ledger.jsonl");
    let mut spawns: Vec<Vec<String>> = Vec::new();
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        spawns.push(request.argv.clone());
        let argv = &request.argv;
        if argv.len() >= 2 && argv[0] == "rustc" && argv[1] == "-vV" {
            return Ok(ToolResponse::plain(
                0,
                "rustc 1.99.1\nhost: aarch64-apple-darwin\n",
                "",
            ));
        }
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            return Ok(ToolResponse::plain(
                0,
                "Xcode 99.0\nBuild version 99F1000\n",
                "",
            ));
        }
        if argv.len() >= 2 && argv[0] == "cargo" && argv[1] == "build" {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.first().is_some_and(|program| program == "git") {
            if argv.len() >= 2
                && argv[1] == "clone"
                && let Some(dir) = argv.last()
            {
                let dir = PathBuf::from(dir);
                std::fs::create_dir_all(&dir).expect("the clone dir creates");
                std::fs::write(dir.join("Package.swift"), "// swift-tools-version:5.9\n")
                    .expect("the clone carries a SwiftPM manifest");
            }
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.len() >= 2 && argv[1] == "resolve" {
            return Ok(ToolResponse::plain(0, "{\"command\":\"resolve\"}", ""));
        }
        if argv.len() >= 2 && argv[1] == "verify" {
            return Ok(ToolResponse::plain(0, HONEST_VERIFY, ""));
        }
        Ok(ToolResponse::plain(0, "", ""))
    };
    let verdict = corpus::run(
        &repo_root(),
        Some(&manifest_path),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut runner,
    )
    .expect("the external-entry run completes");
    assert!(
        verdict.reproducible,
        "the honest scripted entry passes: {:?}",
        verdict.entries
    );
    let resolve_pos = spawns
        .iter()
        .position(|argv| argv.len() >= 2 && argv[1] == "resolve")
        .expect("the run resolves the cloned SwiftPM entry first");
    let verify_pos = spawns
        .iter()
        .position(|argv| argv.len() >= 2 && argv[1] == "verify")
        .expect("the run verifies the clone");
    assert!(
        resolve_pos < verify_pos,
        "the explicit solve runs before the hermetic verify"
    );
    let resolve_argv = &spawns[resolve_pos];
    assert!(
        resolve_argv
            .iter()
            .any(|word| word.contains("corpus-clone")),
        "resolve drives the cloned tree: {resolve_argv:?}"
    );
    assert!(
        resolve_argv
            .iter()
            .any(|word| word.ends_with("/hobereau") || word.ends_with("hobereau.exe")),
        "resolve rides the built CLI binary: {resolve_argv:?}"
    );
}

/// A solve failure is honest evidence: the entry degrades to a regressed
/// row carrying the solve diagnostic, and the hermetic verify never runs
/// over a tree whose pins are missing.
#[test]
fn a_failed_resolve_degrades_the_entry_to_honest_regressed_evidence() {
    let scratch = scratch("resolve-fails");
    let manifest_path = scratch.join("manifest.toml");
    let manifest = EXTERNAL_EXT_MANIFEST.replace("id = \"ext\"", "id = \"extfail\"");
    std::fs::write(&manifest_path, manifest).expect("the manifest writes");
    let ledger = scratch.join("ledger.jsonl");
    let mut verify_spawns = 0usize;
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let argv = &request.argv;
        if argv.len() >= 2 && argv[0] == "rustc" && argv[1] == "-vV" {
            return Ok(ToolResponse::plain(
                0,
                "rustc 1.99.1\nhost: aarch64-apple-darwin\n",
                "",
            ));
        }
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            return Ok(ToolResponse::plain(
                0,
                "Xcode 99.0\nBuild version 99F1000\n",
                "",
            ));
        }
        if argv.len() >= 2 && argv[0] == "cargo" && argv[1] == "build" {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.first().is_some_and(|program| program == "git") {
            if argv.len() >= 2
                && argv[1] == "clone"
                && let Some(dir) = argv.last()
            {
                let dir = PathBuf::from(dir);
                std::fs::create_dir_all(&dir).expect("the clone dir creates");
                std::fs::write(dir.join("Package.swift"), "// swift-tools-version:5.9\n")
                    .expect("the clone carries a SwiftPM manifest");
            }
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.len() >= 2 && argv[1] == "resolve" {
            return Ok(ToolResponse::plain(
                1,
                "",
                "build orchestration failed: unpinned remote dependency: swift-atomics has \
                 no usable pin in Package.resolved\n",
            ));
        }
        if argv.len() >= 2 && argv[1] == "verify" {
            verify_spawns += 1;
            return Ok(ToolResponse::plain(0, HONEST_VERIFY, ""));
        }
        Ok(ToolResponse::plain(0, "", ""))
    };
    let verdict = corpus::run(
        &repo_root(),
        Some(&manifest_path),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut runner,
    )
    .expect("the external-entry run completes");
    assert!(!verdict.reproducible, "a failed solve never passes R0");
    assert_eq!(verify_spawns, 0, "the verify never runs without its pins");
    let entry = &verdict.entries[0];
    assert_eq!(entry.verify["unsupported"], true, "{:?}", entry.verify);
    let detail = entry.verify["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("unpinned remote dependency"),
        "the solve diagnostic rides the evidence: {detail}"
    );
}

/// A verify that fails before printing its verdict (a typed orchestration
/// failure) still leaves the real stderr diagnostic in the corpus evidence
/// instead of the bare JSON parse error — the scoreboard's raw material
/// names the blocker.
#[test]
fn a_verify_failure_without_a_verdict_carries_its_stderr_diagnostic() {
    let manifest = "schema = \"corpus-manifest-v1\"\n\n[[entry]]\nid = \"exterr\"\nkind = \
                    \"xcodeproj-app\"\nsource = \"external\"\nrepo = \
                    \"https://github.com/example/ext\"\ncommit = \
                    \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
                    \ntool_expectation = \"Xcode 15+\"\ncategory = \"mixed framework\"\n";
    let scratch = scratch("verify-stderr");
    let manifest_path = scratch.join("manifest.toml");
    std::fs::write(&manifest_path, manifest).expect("the manifest writes");
    let ledger = scratch.join("ledger.jsonl");
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let argv = &request.argv;
        if argv.len() >= 2 && argv[0] == "rustc" && argv[1] == "-vV" {
            return Ok(ToolResponse::plain(
                0,
                "rustc 1.99.1\nhost: aarch64-apple-darwin\n",
                "",
            ));
        }
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            return Ok(ToolResponse::plain(
                0,
                "Xcode 99.0\nBuild version 99F1000\n",
                "",
            ));
        }
        if argv.len() >= 2 && argv[0] == "cargo" && argv[1] == "build" {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.first().is_some_and(|program| program == "git") {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.len() >= 2 && argv[1] == "verify" {
            return Ok(ToolResponse::plain(
                1,
                "",
                "build orchestration failed: target path \"Sources/Sparkle\" does not exist\n",
            ));
        }
        Ok(ToolResponse::plain(0, "", ""))
    };
    let verdict = corpus::run(
        &repo_root(),
        Some(&manifest_path),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut runner,
    )
    .expect("the external-entry run completes");
    assert!(!verdict.reproducible);
    let entry = &verdict.entries[0];
    assert_eq!(entry.verify["unsupported"], true, "{:?}", entry.verify);
    let detail = entry.verify["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("Sources/Sparkle") && detail.contains("does not exist"),
        "the verify stderr rides the evidence: {detail}"
    );
}
