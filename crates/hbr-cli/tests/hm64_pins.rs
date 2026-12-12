//! HM-64 CLI pins (`milestones/HM-64.md`) over the REAL `hobereau`
//! binary surface (A.12 T2): the additive `profile` command turns a
//! recorded journal into the `profile-report-v1` document — critical
//! path, cache savings, what-if — plus the self-contained `--html`
//! report and the `--diff` comparison.
//!
//! Plan pins exercised here (the analysis pins themselves live in
//! `crates/hbr-events/tests/hm64_pins.rs`):
//! - A1: "The critical path reported equals the longest
//!   dependency-weighted path of the recorded graph (property test)."
//!   (the CLI half)
//! - A2: "Time saved by cache equals the sum of recorded cost_ms of hit
//!   actions." (the CLI half)
//! - A4: "What-if with jobs=1 reproduces the serial sum of action
//!   durations." (the CLI half)
//! - Scope: "Perfetto and self-contained HTML reports, profile diff A B."

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_cli::cli::run_argv_with_output;
use hbr_events::{BuildId, CacheTier, Entry, Event};

/// Writes the test journal as real NDJSON the `JournalReader` reads
/// back: build 1 runs a chain (a(100) -> b(250)); build 2 runs a diamond
/// (s(100) -> {l(200), r(150)} -> t(50)) plus one cache hit carrying its
/// recorded cost. The last build is the diamond — the graph the report's
/// critical path and what-if analyze.
fn write_journal(path: &PathBuf) {
    let build_id_1 = BuildId::parse("build-1").expect("build id");
    let build_id_2 = BuildId::parse("build-2").expect("build id");
    let start = |id: &str, build: &BuildId, deps: &[&str]| Event::ActionStart {
        action_id: id.to_owned(),
        domain: "swiftc".to_owned(),
        key: format!("hbr:v1:swiftc:{id}"),
        deps: deps.iter().map(|d| (*d).to_owned()).collect(),
    };
    let end = |id: &str, build: &BuildId, ms: u64| Event::ActionEnd {
        action_id: id.to_owned(),
        domain: "swiftc".to_owned(),
        key: format!("hbr:v1:swiftc:{id}"),
        dur_ms: ms,
    };
    let entries = vec![
        Entry::at(0, build_id_1.clone(), Event::BuildStart),
        Entry::at(0, build_id_1.clone(), start("a", &build_id_1, &[])),
        Entry::at(0, build_id_1.clone(), end("a", &build_id_1, 100)),
        Entry::at(0, build_id_1.clone(), start("b", &build_id_1, &["a"])),
        Entry::at(0, build_id_1.clone(), end("b", &build_id_1, 250)),
        Entry::at(0, build_id_1, Event::BuildEnd { ok: true }),
        Entry::at(0, build_id_2.clone(), Event::BuildStart),
        Entry::at(0, build_id_2.clone(), start("s", &build_id_2, &[])),
        Entry::at(0, build_id_2.clone(), end("s", &build_id_2, 100)),
        Entry::at(0, build_id_2.clone(), start("l", &build_id_2, &["s"])),
        Entry::at(0, build_id_2.clone(), end("l", &build_id_2, 200)),
        Entry::at(0, build_id_2.clone(), start("r", &build_id_2, &["s"])),
        Entry::at(0, build_id_2.clone(), end("r", &build_id_2, 150)),
        Entry::at(0, build_id_2.clone(), start("t", &build_id_2, &["l", "r"])),
        Entry::at(0, build_id_2.clone(), end("t", &build_id_2, 50)),
        Entry::at(0, build_id_2.clone(), start("h", &build_id_2, &["t"])),
        Entry::at(
            0,
            build_id_2.clone(),
            Event::CacheHit {
                action_id: "h".to_owned(),
                key: "hbr:v1:swiftc:h".to_owned(),
                tier: CacheTier::Local,
                cost_ms: Some(100),
            },
        ),
        Entry::at(0, build_id_2, Event::BuildEnd { ok: true }),
    ];
    let mut lines = String::new();
    for entry in &entries {
        lines.push_str(&serde_json::to_string(&entry.to_map()).expect("entry serializes"));
        lines.push('\n');
    }
    std::fs::write(path, lines).expect("the journal writes");
}

/// The journal fixture path (fresh per test, temp dir — never a
/// wall-clock or hostname, C.3).
fn journal_path(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cli-hm64-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the scratch dir creates");
    let path = dir.join("journal.ndjson");
    write_journal(&path);
    path
}

/// Runs `hobereau` against the journal and captures stdout (the `--json`
/// document lands there per the CLI contract).
fn run_profile(argv: &[&str]) -> (i32, String) {
    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    let code =
        run_argv_with_output(argv, None, None, &mut out, &mut err).expect("the surface runs");
    (code, String::from_utf8_lossy(&out).to_string())
}

/// The CLI half of A1 + A2 + A4: `hobereau profile <journal>` prints the
/// `profile-report-v1` document whose critical path, cache savings and
/// what-if numbers answer the pins from the recorded journal.
#[test]
fn cli_profile_reports_the_pinned_numbers() {
    let path = journal_path("report");
    let (code, stdout) = run_profile(&[
        "hobereau",
        "profile",
        path.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code, 0, "the profile command exits 0");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("the report parses");
    assert_eq!(
        doc["schema"], "profile-report-v1",
        "the schema is versioned"
    );
    assert_eq!(
        doc["critical_path"]["total_ms"], 350,
        "the last build's path: s(100) + l(200) + t(50)"
    );
    assert_eq!(
        doc["critical_path"]["actions"],
        serde_json::json!(["s", "l", "t"]),
        "the path is the real dependency chain"
    );
    assert_eq!(doc["cache_savings_ms"], 100, "A2 through the CLI");
    assert_eq!(doc["what_if"]["jobs"], 1, "the default what-if is jobs=1");
    assert_eq!(
        doc["what_if"]["projected_ms"], 500,
        "A4 through the CLI: the diamond runs serially = 100+200+150+50"
    );
    assert_eq!(doc["hits"], 1);
    assert_eq!(doc["ran"], 6);
}

/// The what-if flag: `--jobs N` overrides the projection (the scope's
/// "what-if replay with N jobs") — the diamond overlaps its parallel legs
/// at two jobs.
#[test]
fn cli_profile_what_if_flag_projects_n_jobs() {
    let path = journal_path("jobs");
    let (code, stdout) = run_profile(&[
        "hobereau",
        "profile",
        path.to_str().expect("utf8 path"),
        "--jobs",
        "2",
        "--json",
    ]);
    assert_eq!(code, 0);
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("the report parses");
    assert_eq!(doc["what_if"]["jobs"], 2, "the flag reaches the report");
    assert_eq!(
        doc["what_if"]["projected_ms"], 350,
        "jobs=2: s(100), then l+r overlap (200), then t(50)"
    );
}

/// The self-contained HTML report: `--html PATH` writes a report that
/// carries its own styles (no external assets) and the pinned numbers.
#[test]
fn cli_profile_html_report_is_self_contained() {
    let path = journal_path("html");
    let html_path = path.with_extension("html");
    let (code, _stdout) = run_profile(&[
        "hobereau",
        "profile",
        path.to_str().expect("utf8 path"),
        "--html",
        html_path.to_str().expect("utf8 path"),
    ]);
    assert_eq!(code, 0);
    let html = std::fs::read_to_string(&html_path).expect("the report writes");
    assert!(html.contains("<!DOCTYPE html>"), "a real HTML document");
    assert!(
        html.contains("<style>"),
        "self-contained styles, no external assets"
    );
    assert!(
        html.contains("profile-report-v1"),
        "the report names its schema"
    );
    assert!(html.contains("350"), "the critical path number renders");
    let _ = std::fs::remove_file(&html_path);
}

/// The profile diff: `--diff OTHER` prints the `profile-diff-v1`
/// comparison (the scope's "profile diff A B").
#[test]
fn cli_profile_diff_compares_two_journals() {
    let path = journal_path("diff");
    let (code, stdout) = run_profile(&[
        "hobereau",
        "profile",
        path.to_str().expect("utf8 path"),
        "--diff",
        path.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code, 0);
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("the diff parses");
    assert_eq!(
        doc["schema"], "profile-diff-v1",
        "the diff schema is versioned"
    );
    assert_eq!(
        doc["cache_savings_ms"]["after"], doc["cache_savings_ms"]["before"],
        "diffing a journal against itself is zero on every field"
    );
    assert_eq!(doc["critical_path_total_ms"]["delta"], 0);
}
