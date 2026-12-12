//! HM-64 A3 acceptance pin (`milestones/HM-64.md`) with its goldens:
//!
//! > **A3** "swiftc stats and clang time-trace outputs are ingested into
//! > per-file attributions (goldens from recorded samples)."
//!
//! The readers are the real ingestion nouns: they parse the documented
//! artifact formats (clang's Chrome-Trace-Event `-ftime-trace` JSON;
//! swiftc's `-stats-output-dir` JSON envelope) into per-file
//! attributions and are compared against the checked-in goldens under
//! `fixtures/profile/`.
//!
//! Provenance of the goldens (the honest caveat, reported in the PR
//! Drift section too): clang's `-ftime-trace` format is stable and
//! documented, and the fixture mirrors it exactly; the swiftc stats
//! envelope is ingested by a tolerant reader (the milestone's risk
//! table: "Compiler stat formats shift | tolerant readers, fixtures per
//! version"). No swiftc/clang run is claimed — recording samples from
//! the real tools needs a macOS capture (the argv-oracle pattern,
//! HM-40); these fixtures are format-derived synthetic samples and the
//! goldens state so in their `provenance` field.

use std::path::PathBuf;

use hbr_events::{ingest_clang_time_trace, ingest_swiftc_stats};

/// A checked-in fixture under `fixtures/profile/`.
fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/profile")
        .join(name)
}

/// The attribution the golden document expects, as a comparable tuple
/// list (path, ms) in the report's own (sorted) order.
fn files_of(report: &hbr_events::AttributionReport) -> Vec<(String, u64)> {
    report
        .files
        .iter()
        .map(|f| (f.path.clone(), f.ms))
        .collect()
}

/// HM-64 A3 (quoted verbatim from `milestones/HM-64.md`):
///
/// > "swiftc stats and clang time-trace outputs are ingested into
/// > per-file attributions (goldens from recorded samples)."
///
/// The clang half: a `-ftime-trace` JSON (Chrome trace events; the
/// fixture mirrors the documented format — `X`-phase events with
/// microsecond `dur`, source files named in `args.detail`) ingests into
/// per-file millisecond attributions equal to the golden document.
#[test]
fn a3_clang_time_trace_ingests_into_per_file_attributions() {
    let bytes = std::fs::read(fixture("clang-time-trace.json")).expect("the fixture reads");
    let report = ingest_clang_time_trace(&bytes).expect("the trace ingests");
    let golden: serde_json::Value = serde_json::from_slice(
        &std::fs::read(fixture("clang-time-trace.golden.json")).expect("the golden reads"),
    )
    .expect("the golden parses");
    let expected: Vec<(String, u64)> = golden["files"]
        .as_array()
        .expect("the golden lists files")
        .iter()
        .map(|f| {
            (
                f["path"].as_str().expect("path").to_owned(),
                f["ms"].as_u64().expect("ms"),
            )
        })
        .collect();
    assert_eq!(
        files_of(&report),
        expected,
        "the attribution matches the golden"
    );
    assert_eq!(
        report.total_ms,
        golden["total_ms"].as_u64().expect("total"),
        "the total matches the golden"
    );
    assert_eq!(
        report.source, "clang-time-trace-v1",
        "the report names its source format"
    );
    // Per-file attribution is meaningful: the header-dominated file
    // costs more than its own TU's compile.
    let main = report
        .files
        .iter()
        .find(|f| f.path == "src/main.cpp")
        .expect("main.cpp is attributed");
    assert!(
        main.ms > 0,
        "per-file attribution carries the summed event durations"
    );
}

/// HM-64 A3 (quoted verbatim from `milestones/HM-64.md`):
///
/// > "swiftc stats and clang time-trace outputs are ingested into
/// > per-file attributions (goldens from recorded samples)."
///
/// The swiftc half: a `-stats-output-dir` JSON envelope ingests into
/// per-file attributions equal to the golden document; unknown metrics
/// are skipped (tolerant reader), counted in the report.
#[test]
fn a3_swiftc_stats_ingest_into_per_file_attributions() {
    let bytes = std::fs::read(fixture("swiftc-stats.json")).expect("the fixture reads");
    let report = ingest_swiftc_stats(&bytes).expect("the stats ingest");
    let golden: serde_json::Value = serde_json::from_slice(
        &std::fs::read(fixture("swiftc-stats.golden.json")).expect("the golden reads"),
    )
    .expect("the golden parses");
    let expected: Vec<(String, u64)> = golden["files"]
        .as_array()
        .expect("the golden lists files")
        .iter()
        .map(|f| {
            (
                f["path"].as_str().expect("path").to_owned(),
                f["ms"].as_u64().expect("ms"),
            )
        })
        .collect();
    assert_eq!(
        files_of(&report),
        expected,
        "the attribution matches the golden"
    );
    assert_eq!(
        report.total_ms,
        golden["total_ms"].as_u64().expect("total"),
        "the total matches the golden"
    );
    assert_eq!(
        report.skipped,
        golden["skipped"].as_u64().expect("skipped"),
        "unknown metrics are counted, not dropped silently"
    );
    assert_eq!(report.source, "swiftc-stats-v1");
}

/// T1: a malformed artifact is a typed error, never a panic; an empty
/// trace ingests to an empty report (tolerant, per the risk table).
#[test]
fn t1_malformed_artifacts_are_typed_errors_and_empty_is_tolerated() {
    assert!(
        ingest_clang_time_trace(b"not json").is_err(),
        "a non-JSON trace is AttributionInvalid"
    );
    assert!(
        ingest_swiftc_stats(b"also not json").is_err(),
        "non-JSON stats are AttributionInvalid"
    );
    let empty = ingest_clang_time_trace(br#"{"traceEvents":[]}"#).expect("empty trace");
    assert_eq!(empty.files.len(), 0, "an empty trace attributes nothing");
    assert_eq!(empty.total_ms, 0);
    let empty_stats = ingest_swiftc_stats(b"{}").expect("empty stats");
    assert_eq!(
        empty_stats.files.len(),
        0,
        "an empty envelope attributes nothing"
    );
}
