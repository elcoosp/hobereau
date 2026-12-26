//! HM-55 — hbr-cli III: real-project commands: the per-project oracle
//! parity table the compatibility scoreboard publishes (the aggregator
//! over the oracle milestones that landed: HM-39 settings parity, HM-40
//! argv conformance, and the real-project capability rows HM-55 depends
//! on).
//!
//! The aggregation is proven at two levels: the pure [`parity::aggregate`]
//! seam over synthetic oracle reports (T1/T2 — deterministic, no model)
//! and the repository-side [`parity::collect`] over the checked-in
//! captures through the real resolution seams (the exact inputs the nightly
//! `oracle diff` / `argv-oracle diff` steps read). Negative and fail-closed
//! cases ride the same file: hostile project paths, unknown tuple ids and
//! absent inputs refuse typed instead of publishing an invented row.

use std::path::{Path, PathBuf};

use xtask::argv_oracle::{ArgvReport, REPORT_SCHEMA as ARGV_REPORT_SCHEMA, TuSummary};
use xtask::corpus::{self, CorpusEntry};
use xtask::oracle::{OracleReport, REPORT_SCHEMA as SETTINGS_REPORT_SCHEMA, Tuple, TupleSummary};
use xtask::parity::{self, PARITY_COMMAND, PARITY_SCHEMA};
use xtask::scoreboard;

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
    let dir = std::env::temp_dir().join(format!("xtask-hm55-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// One tuple fixture: `(id, project, target)`.
fn tuple(id: &str, project: &str, target: &str) -> Tuple {
    Tuple {
        id: String::from(id),
        project: String::from(project),
        target: String::from(target),
        configuration: String::from("Debug"),
        sdk: String::from("macosx"),
        destination: None,
    }
}

/// One corpus entry fixture.
fn entry(id: &str, source: &str, repo: &str) -> CorpusEntry {
    CorpusEntry {
        id: String::from(id),
        kind: String::from("swiftpm-app"),
        source: String::from(source),
        repo: String::from(repo),
        commit: String::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        license: String::from("MIT"),
        tool_expectation: String::from("swift >= 5.9"),
        category: String::from("SwiftPM sample"),
        reference: None,
    }
}

/// One settings-oracle tuple summary fixture.
fn settings_summary(
    tuple_id: &str,
    keys_compared: usize,
    matched: usize,
    ratcheted: usize,
) -> TupleSummary {
    TupleSummary {
        tuple: String::from(tuple_id),
        keys_compared,
        matched,
        ratcheted,
        allowlisted: 0,
    }
}

/// One argv-oracle TU summary fixture.
fn argv_summary(
    tuple_id: &str,
    tu: &str,
    flags_compared: usize,
    matched: usize,
    ratcheted: usize,
    oracle_only: usize,
) -> TuSummary {
    TuSummary {
        tuple: String::from(tuple_id),
        tu: String::from(tu),
        tool: String::from("swiftc"),
        planned_present: true,
        flags_compared,
        matched,
        allowlisted: 0,
        ratcheted,
        oracle_only,
        ours_only: 0,
    }
}

/// A settings-oracle report over the given tuple summaries.
fn settings_report(tuples: Vec<TupleSummary>) -> OracleReport {
    OracleReport {
        schema: String::from(SETTINGS_REPORT_SCHEMA),
        command: String::from("oracle-diff"),
        tuples_checked: tuples.len(),
        tuples,
        keys_compared: 0,
        matched: 0,
        ratcheted: 0,
        allowlisted: 0,
        regressions: Vec::new(),
        improvements: Vec::new(),
        coverage_percent: 0,
        parity: true,
    }
}

/// An argv-oracle report over the given TU summaries.
fn argv_report(tuples: Vec<TuSummary>) -> ArgvReport {
    ArgvReport {
        schema: String::from(ARGV_REPORT_SCHEMA),
        command: String::from("argv-oracle-diff"),
        tuples_checked: 0,
        tus_checked: tuples.len(),
        tuples,
        oracle_only: Vec::new(),
        ours_only: Vec::new(),
        improvements: Vec::new(),
        conformance: true,
    }
}

/// The synthetic aggregate fixture: `examples/alpha` is captured in both
/// oracles (settings across two tuples, argv across two TUs), `examples/beta`
/// is a workspace corpus entry with no capture at all, and `ext` is an
/// external corpus entry (never a project row).
fn aggregate_fixture() -> xtask::parity::ParityReport {
    let entries = vec![
        entry("alpha", "workspace", "examples/alpha"),
        entry("beta", "workspace", "examples/beta"),
        entry("ext", "external", "https://github.com/example/ext"),
    ];
    let settings_tuples = vec![
        tuple("t1", "examples/alpha", "Alpha"),
        tuple("t2", "examples/alpha", "Alpha"),
        tuple("t3", "examples/beta", "Beta"),
    ];
    let settings = settings_report(vec![
        settings_summary("t1", 10, 7, 3),
        settings_summary("t2", 5, 5, 0),
    ]);
    let argv_tuples = vec![
        tuple("a1", "examples/alpha", "Alpha"),
        tuple("a2", "examples/beta", "Beta"),
    ];
    let argv = argv_report(vec![
        argv_summary("a1", "Alpha", 8, 6, 1, 0),
        argv_summary("a1", "AlphaTests", 4, 4, 0, 0),
    ]);
    parity::aggregate(&entries, &settings_tuples, &settings, &argv_tuples, &argv)
        .expect("the synthetic aggregate succeeds")
}

/// The per-project parity table aggregates the two oracle reports per
/// project: the sums are the project's tuples/TUs, a project without a
/// capture publishes `not-captured` honestly, the corpus id joins the
/// manifest entry when one exists, and an external entry is never a
/// project row.
#[test]
fn the_per_project_parity_table_aggregates_the_oracle_reports() {
    let report = aggregate_fixture();
    assert_eq!(report.command, PARITY_COMMAND);
    assert_eq!(report.schema, PARITY_SCHEMA);
    assert!(report.ok, "no regression exists over the fixture");

    let projects: Vec<&str> = report
        .projects
        .iter()
        .map(|project| project.project.as_str())
        .collect();
    assert_eq!(
        projects,
        vec!["examples/alpha", "examples/beta"],
        "the union of workspace entries and tuple projects, sorted; external URLs are not \
         project rows"
    );

    let alpha = &report.projects[0];
    assert_eq!(alpha.corpus.as_deref(), Some("alpha"));
    assert_eq!(alpha.settings.tuples, 2, "both alpha settings tuples");
    assert_eq!(alpha.settings.compared, 15);
    assert_eq!(alpha.settings.matched, 12);
    assert_eq!(alpha.settings.ratcheted, 3);
    assert_eq!(alpha.settings.regressions, 0);
    assert_eq!(alpha.settings.status, "ok");
    assert!(alpha.settings.ok);
    assert_eq!(alpha.argv.tuples, 2, "both alpha TUs");
    assert_eq!(alpha.argv.compared, 12);
    assert_eq!(alpha.argv.matched, 10);
    assert_eq!(alpha.argv.ratcheted, 1);
    assert_eq!(alpha.argv.regressions, 0);
    assert_eq!(alpha.argv.status, "ok");
    assert!(alpha.argv.ok);

    let beta = &report.projects[1];
    assert_eq!(beta.corpus.as_deref(), Some("beta"));
    assert_eq!(beta.settings.status, "not-captured");
    assert_eq!(beta.settings.tuples, 0);
    assert_eq!(beta.settings.compared, 0);
    assert!(beta.settings.ok, "no evidence of divergence is ok");
    assert_eq!(beta.argv.status, "not-captured");

    // The schema-versioned JSON rendering carries the same rows.
    let json = report.to_json_value();
    assert_eq!(json["schema"], PARITY_SCHEMA);
    assert_eq!(json["ok"], true);
    assert_eq!(json["projects"].as_array().map(Vec::len), Some(2));
    assert_eq!(json["projects"][0]["project"], "examples/alpha");
    assert_eq!(json["projects"][0]["settings"]["compared"], 15);
    assert!(
        json["projects"][1].get("corpus").is_some(),
        "the corpus join rides the row"
    );
}

/// A regression in either dimension makes the parity report fail, and the
/// attached scoreboard verdict breaks its check (the A3-style bite): the
/// rendered scoreboard names the regression, and the JSON verdict carries
/// the parity table (absent when the report is built without it — the
/// HM-120 shape stays additive-compatible).
#[test]
fn a_regression_in_either_dimension_breaks_the_report_check() {
    let entries = vec![entry("alpha", "workspace", "examples/alpha")];
    let settings_tuples = vec![tuple("t1", "examples/alpha", "Alpha")];
    let argv_tuples = vec![tuple("a1", "examples/alpha", "Alpha")];

    // Clean parity: the report check stays green.
    let clean = parity::aggregate(
        &entries,
        &settings_tuples,
        &settings_report(vec![settings_summary("t1", 4, 4, 0)]),
        &argv_tuples,
        &argv_report(vec![argv_summary("a1", "Alpha", 3, 3, 0, 0)]),
    )
    .expect("the clean aggregate succeeds");
    assert!(clean.ok);
    let clean_verdict =
        scoreboard::build_report(&entries, &[], &[], &repo_root()).with_parity(clean);
    assert!(
        clean_verdict.ok,
        "the clean parity keeps the report check green"
    );
    let clean_markdown = scoreboard::render_markdown(&clean_verdict);
    assert!(
        clean_markdown.contains("## Per-project oracle parity (HM-55)"),
        "the scoreboard publishes the parity table: {clean_markdown}"
    );

    // One unexplained oracle-only flag: the argv dimension regresses.
    let regressed = parity::aggregate(
        &entries,
        &settings_tuples,
        &settings_report(vec![settings_summary("t1", 4, 4, 0)]),
        &argv_tuples,
        &argv_report(vec![argv_summary("a1", "Alpha", 3, 2, 0, 1)]),
    )
    .expect("the regressed aggregate succeeds");
    assert!(!regressed.ok, "an oracle-only flag is a regression");
    let alpha = &regressed.projects[0];
    assert_eq!(alpha.argv.status, "regression");
    assert!(!alpha.argv.ok);
    assert_eq!(alpha.argv.regressions, 1);
    assert!(alpha.settings.ok, "the settings dimension is untouched");

    let verdict = scoreboard::build_report(&entries, &[], &[], &repo_root()).with_parity(regressed);
    assert!(
        !verdict.ok,
        "a parity regression breaks the scoreboard check"
    );
    let markdown = scoreboard::render_markdown(&verdict);
    assert!(markdown.contains("regression"), "{markdown}");
    let json = serde_json::to_value(&verdict).expect("the verdict serializes");
    assert_eq!(json["parity"]["schema"], PARITY_SCHEMA);
    assert_eq!(json["parity"]["ok"], false);
    assert_eq!(json["ok"], false);

    // Without the parity attachment the verdict carries no parity key
    // (the HM-120 JSON shape is unchanged).
    let bare = scoreboard::build_report(&entries, &[], &[], &repo_root());
    let bare_json = serde_json::to_value(&bare).expect("the bare verdict serializes");
    assert!(bare_json.get("parity").is_none());
}

/// HM-55 A4 context (see [`PIN_A4`]): the scoreboard's per-project parity
/// table over the repository's checked-in oracle inputs — the real
/// settings-oracle and argv-oracle resolution seams over the captures in
/// `tools/oracle/` and `tools/argv-oracle/`. The `SwiftPM` sample the corpus
/// lists joins to its corpus id; the pbxproj sample the argv oracle pins
/// appears without one; both dimensions carry real compared counts.
#[test]
fn the_checked_in_oracles_publish_a_per_project_parity_table() {
    println!("pin context: {PIN_A4}");

    let root = repo_root();
    let report = parity::collect(&root).expect("the checked-in oracle inputs resolve");
    assert_eq!(report.schema, PARITY_SCHEMA);
    assert!(
        report.ok,
        "the checked-in oracles carry no regression: {:?}",
        report.projects
    );

    let hello_macos = report
        .projects
        .iter()
        .find(|project| project.project == "examples/hello-macos")
        .expect("the SwiftPM sample has a parity row");
    assert_eq!(
        hello_macos.corpus.as_deref(),
        Some("hello-macos"),
        "the corpus manifest entry joins the row"
    );
    let hello_pbxproj = report
        .projects
        .iter()
        .find(|project| project.project == "examples/hello-pbxproj")
        .expect("the pbxproj sample has a parity row");
    assert_eq!(
        hello_pbxproj.corpus, None,
        "an oracle sample outside the corpus publishes no corpus id"
    );
    assert!(
        hello_pbxproj.settings.tuples > 0 && hello_pbxproj.settings.compared > 0,
        "the pbxproj sample's settings oracle compares real keys: {:?}",
        hello_pbxproj.settings
    );
    assert!(
        hello_macos.argv.tuples > 0 && hello_macos.argv.compared > 0,
        "the SwiftPM sample's argv oracle compares real TUs: {:?}",
        hello_macos.argv
    );
    assert!(
        hello_pbxproj.argv.tuples > 0,
        "the pbxproj sample's argv capture is covered: {:?}",
        hello_pbxproj.argv
    );

    // The scoreboard publishes the table in its markdown and its JSON.
    let entries = corpus::load_manifest(&root, None).expect("the manifest loads");
    let verdict = scoreboard::build_report(&entries, &[], &[], &root).with_parity(report);
    assert!(verdict.ok, "the scoreboard check stays green");
    let markdown = scoreboard::render_markdown(&verdict);
    assert!(
        markdown.contains("## Per-project oracle parity (HM-55)"),
        "{markdown}"
    );
    assert!(
        markdown.contains("| examples/hello-macos | hello-macos |"),
        "the corpus sample's parity row publishes: {markdown}"
    );
    assert!(
        markdown.contains("| examples/hello-pbxproj | - |"),
        "the pbxproj sample's parity row publishes: {markdown}"
    );
    let json = serde_json::to_value(&verdict).expect("the verdict serializes");
    assert_eq!(json["parity"]["command"], PARITY_COMMAND);
    assert_eq!(json["parity"]["projects"].as_array().map(Vec::len), Some(2));
}

/// Fail-closed cases: a hostile project path (absolute, parent-escape,
/// empty) refuses typed, a report tuple the manifest does not define
/// refuses typed, a duplicate tuple id refuses typed, and an absent oracle
/// input (an empty root) refuses typed instead of publishing an invented
/// row.
#[test]
fn hostile_paths_unknown_tuples_and_absent_evidence_fail_closed() {
    let entries = vec![entry("alpha", "workspace", "examples/alpha")];
    let argv_tuples = vec![tuple("a1", "examples/alpha", "Alpha")];
    let settings_tuples = vec![tuple("t1", "examples/alpha", "Alpha")];

    for hostile in [
        "../escape",
        "/absolute/path",
        "",
        "examples/../escape",
        "./",
    ] {
        let bad_tuples = vec![tuple("t1", hostile, "Alpha")];
        let error = parity::aggregate(
            &entries,
            &bad_tuples,
            &settings_report(Vec::new()),
            &argv_tuples,
            &argv_report(Vec::new()),
        )
        .expect_err("a hostile project path refuses");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("not a workspace-relative path"),
            "the refusal names the path shape: {}",
            error.diagnostic().message()
        );
    }

    // A hostile workspace entry repo refuses too.
    let hostile_entry = vec![entry("alpha", "workspace", "../outside")];
    assert!(
        parity::aggregate(
            &hostile_entry,
            &settings_tuples,
            &settings_report(Vec::new()),
            &argv_tuples,
            &argv_report(Vec::new()),
        )
        .is_err(),
        "a hostile corpus repo path refuses"
    );

    // The report carries a tuple the tuples manifest does not define.
    let error = parity::aggregate(
        &entries,
        &settings_tuples,
        &settings_report(vec![settings_summary("ghost", 1, 1, 0)]),
        &argv_tuples,
        &argv_report(Vec::new()),
    )
    .expect_err("a ghost settings tuple refuses");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("with no tuples-manifest entry"),
        "{}",
        error.diagnostic().message()
    );
    let error = parity::aggregate(
        &entries,
        &settings_tuples,
        &settings_report(Vec::new()),
        &argv_tuples,
        &argv_report(vec![argv_summary("ghost", "Alpha", 1, 1, 0, 0)]),
    )
    .expect_err("a ghost argv tuple refuses");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("with no tuples-manifest entry"),
        "{}",
        error.diagnostic().message()
    );

    // A duplicate tuple id refuses instead of double-counting.
    let duplicate_tuples = vec![
        tuple("t1", "examples/alpha", "Alpha"),
        tuple("t1", "examples/alpha", "Alpha"),
    ];
    assert!(
        parity::aggregate(
            &entries,
            &duplicate_tuples,
            &settings_report(Vec::new()),
            &argv_tuples,
            &argv_report(Vec::new()),
        )
        .is_err(),
        "a duplicate tuple id refuses"
    );

    // Absent evidence: an empty root has no corpus manifest and no oracle
    // inputs — `collect` refuses typed, never emits an empty-table pass.
    let empty = scratch("absent-evidence");
    let error = parity::collect(&empty).expect_err("an empty root refuses");
    let diagnostic = error.diagnostic();
    let message = diagnostic.message();
    assert!(
        message.contains("corpus") || message.contains("manifest"),
        "the refusal names the missing input: {message}"
    );
}

/// The rendered parity table is golden-pinned (T2): the same synthetic
/// aggregate renders byte-identically every time (no wall clock, no
/// absolute paths — P1).
#[test]
fn the_rendered_parity_table_is_golden_pinned() {
    let report = aggregate_fixture();
    let markdown = parity::render_markdown(&report);
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm55_parity_v1.md");
    hbr_fixtures::golden_check_str(&golden, &markdown).expect("the parity-table golden");
    assert!(
        !markdown.contains(std::env::temp_dir().to_str().unwrap_or("___")),
        "no absolute path in the published table"
    );
}
