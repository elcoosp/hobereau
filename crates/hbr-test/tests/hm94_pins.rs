//! The HM-94 pins (`hbr-test` IV — reports, `JUnit`, annotations,
//! history). Every test quotes its acceptance pin verbatim in a
//! comment above it (ROADMAP C.5). The T2 tier replays recorded
//! bytes: the xctest output fixture (HM-91's recording), the
//! xcresulttool summary fixture (recorded from a real Xcode 16.4 run,
//! see `fixtures/test/xcresulttool-provenance.md`), and the history
//! fixture the A2 test records through the crate's own
//! [`hbr_test::append_history`] writer.

use std::path::Path;

use hbr_test::{
    FailureRecord, HistoryRecord, JunitCounts, TestCaseRecord, TestError, TestOutcome, TestReport,
    TestRunReport, XcresultSummary, append_history, balance_bound_ms, balance_shards,
    balance_spread_ms, parse_result_lines, parse_xcresult_summary, shard_union,
};

/// The recorded xctest result lines (HM-91's fixture: a real runner
/// output capture).
const RECORDED_XCTEST_OUTPUT: &str = include_str!("../../../fixtures/test/xctest-output.txt");

/// The recorded xcresulttool summary (see
/// `fixtures/test/xcresulttool-provenance.md`: the documented
/// `xcresulttool get test-results summary` shape with a real Xcode
/// 16.4 capture's values).
const RECORDED_XCRESULT_SUMMARY: &str =
    include_str!("../../../fixtures/test/xcresulttool-summary.json");

/// The recorded history (JSONL; recorded through the crate's own
/// writer — see `a2_...`'s generation branch).
const HISTORY_FIXTURE: &str = include_str!("../../../fixtures/test/timing-history.jsonl");

/// The golden helper (update with `HBR_UPDATE_GOLDENS=1`).
fn golden(name: &str, body: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/goldens/hm94_{name}"));
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(&path, body).expect("the golden writes");
    }
    std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("the golden {name} exists (generate with HBR_UPDATE_GOLDENS=1)"))
}

/// The report over the recorded runner output (the real parse seam
/// feeding the report builder).
fn recorded_report() -> TestReport {
    let cases = parse_result_lines(RECORDED_XCTEST_OUTPUT).expect("the recorded lines parse");
    let report = TestRunReport { cases, exit: 0 };
    TestReport::from_run_report("Test - FixtureModule", &report)
}

/// **A1** "`JUnit` output validates against the `JUnit` schema and
/// round-trips counts."
///
/// The report over the recorded runner output renders `JUnit`, the
/// schema validator reads the document back, and every count the
/// document declares equals the source report's counts — both at the
/// root and inside every suite.
#[test]
fn a1_junit_output_validates_against_the_junit_schema_and_round_trips_counts() {
    let report = recorded_report();
    let (passed, failed, skipped) = (report.passed(), report.failed(), report.skipped());
    assert!(report.total() > 0, "the recorded run carries cases");
    assert_eq!(
        passed + failed + skipped,
        report.total(),
        "the outcome counts partition the run"
    );

    let junit = report.render_junit();
    let counts = TestReport::validate_junit(&junit).expect("the render validates");
    assert_eq!(
        counts,
        JunitCounts {
            tests: report.total(),
            failures: failed,
            skipped,
            suites: report.suites().len(),
        },
        "the declared counts round-trip from the source report"
    );

    // The suite elements agree with their own children (the validator
    // already refuses a disagreement; the assert pins the property).
    for (suite, cases) in report.suites() {
        let suite_failed = cases
            .iter()
            .filter(|case| case.outcome == TestOutcome::Failed)
            .count();
        assert!(
            junit.contains(&format!("name=\"{suite}\"")),
            "the suite element renders"
        );
        assert!(
            junit.contains(&format!("failures=\"{suite_failed}\"")),
            "the suite counts render"
        );
    }

    // The JSON report round-trips too (the v1 schema read/write).
    let json = report.render_json().expect("the report serializes");
    let read_back = TestReport::read_report_json(&json).expect("the report reads back");
    assert_eq!(read_back, report, "the report JSON round-trips");

    // A document outside the schema refuses typed (no testsuite).
    let error = TestReport::validate_junit(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><testsuites tests=\"0\" failures=\"0\" skipped=\"0\"></testsuites>",
    )
    .expect_err("no testsuite element");
    assert!(matches!(error, TestError::ReportUnreadable { .. }));
    assert_eq!(
        error.diagnostic().code().raw(),
        1722,
        "the registered HBR-1722"
    );
}

/// **A2** "Timing-based sharding balances shards within a documented
/// tolerance on recorded history (fixture)."
///
/// The recorded history (written through the crate's own
/// `append_history`) balances into four shards by the LPT assignment;
/// every shard stays under the documented bound (the mean plus the
/// heaviest single case), the union of the shards is the full set with
/// no overlap, and the plan is deterministic.
#[test]
fn a2_timing_based_sharding_balances_shards_within_a_documented_tolerance() {
    // The fixture: recorded through the crate's own writer when the
    // goldens regenerate (the bytes the pins replay everywhere else).
    let fixture_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/test/timing-history.jsonl");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        let _ = std::fs::remove_file(&fixture_path);
        let records = timing_scenario();
        append_history(&fixture_path, &records).expect("the writer records the fixture");
    }
    assert!(fixture_path.is_file(), "the history fixture exists");
    assert_eq!(
        HISTORY_FIXTURE.trim().lines().count(),
        24,
        "the recorded scenario"
    );

    let records = hbr_test::read_history_str(HISTORY_FIXTURE).expect("the recorded history reads");
    let of = 4;
    let shards = balance_shards(&records, of).expect("the plan builds");
    assert_eq!(shards.len(), usize::try_from(of).expect("the count"));

    // The documented tolerance: no shard exceeds the mean plus the
    // heaviest single case (the LPT guarantee).
    let bound = balance_bound_ms(&records, of);
    let longest = records
        .iter()
        .map(|record| record.dur_ms)
        .max()
        .expect("the scenario");
    for shard in &shards {
        assert!(
            shard.total_ms <= bound,
            "shard {} carries {} ms over the {} ms bound",
            shard.index,
            shard.total_ms,
            bound
        );
    }
    // The union property: every recorded case is in exactly one shard.
    assert!(
        shard_union(&records, &shards),
        "the union of the shards is the full set with no overlap"
    );
    // The balance observable: the spread the plan achieved (reported,
    // and strictly under the naive worst case of everything-but-one on
    // one shard).
    let spread = balance_spread_ms(&shards);
    let total: u64 = records.iter().map(|record| record.dur_ms).sum();
    assert!(
        spread < total - longest,
        "the spread ({spread} ms) beats the unbalanced worst case"
    );
    // Determinism: the same history plans the same shards.
    assert_eq!(
        shards,
        balance_shards(&records, of).expect("the plan rebuilds")
    );
    // Zero shards refuses typed.
    assert!(balance_shards(&records, 0).is_err());
}

/// **A3** "GitHub annotation output escapes per the workflow-command
/// rules (golden)."
///
/// The annotations render one `::error` command per failed case; the
/// property values escape `%`, `\r`, `\n`, `:` and `,` (the runner's
/// `escapeProperty`) and the message data escapes `%`, `\r`, `\n`
/// (`escapeData`) — the golden pins the exact sequences on hostile
/// messages.
#[test]
fn a3_github_annotation_output_escapes_per_the_workflow_command_rules() {
    let report = TestReport {
        title: "Annotation fixture".to_owned(),
        cases: vec![
            TestCaseRecord {
                suite: "FooTests".to_owned(),
                name: "fooTest()".to_owned(),
                outcome: TestOutcome::Failed,
                dur_ms: 30,
                failure: Some(FailureRecord {
                    message: "Expectation failed: \"a\" == \"b\"\n  50% of lines differ\r\nend"
                        .to_owned(),
                    location: Some("FooTests.swift:29".to_owned()),
                }),
            },
            TestCaseRecord {
                suite: "BarTests".to_owned(),
                name: "barTest(), second: third".to_owned(),
                outcome: TestOutcome::Failed,
                dur_ms: 12,
                failure: Some(FailureRecord {
                    message: "literal %0A stays escaped".to_owned(),
                    location: None,
                }),
            },
            TestCaseRecord {
                suite: "BazTests".to_owned(),
                name: "bazTest()".to_owned(),
                outcome: TestOutcome::Passed,
                dur_ms: 8,
                failure: None,
            },
        ],
    };
    let annotations = report.render_annotations();
    let recorded = golden("annotations.txt", &format!("{annotations}\n"));
    assert_eq!(
        annotations.trim_end(),
        recorded.trim_end(),
        "the golden annotations"
    );

    // The exact sequences the runner documents, pinned on the hostile
    // fixtures above.
    assert!(annotations.contains("%0A"), "newlines escape in data");
    assert!(
        annotations.contains("%250A"),
        "a literal %0A escapes its % first"
    );
    assert!(
        annotations.contains("%2C"),
        "commas escape in property values"
    );
    assert!(
        annotations.contains("%3A"),
        "colons escape in property values"
    );
    assert!(
        annotations.contains("::error title=FooTests fooTest(),file=FooTests.swift,line=29::"),
        "the location splits into file= and line="
    );
    assert!(
        annotations.starts_with("::error "),
        "the command shape is the workflow-command form"
    );
    // The passed case produces no annotation.
    assert!(!annotations.contains("BazTests"));
}

/// **A4** "Reading an .xcresult summary JSON recorded from Xcode
/// yields the same pass and fail counts as the source."
///
/// The recorded summary parses (the mandatory-key version gate), and
/// every count the reader yields equals the source run's recorded
/// values — the totals, the per-config numbers and the failure entry's
/// fields.
#[test]
fn a4_reading_an_xcresult_summary_json_recorded_from_xcode_yields_the_same_pass_and_fail_counts() {
    let summary =
        parse_xcresult_summary(RECORDED_XCRESULT_SUMMARY).expect("the recorded summary parses");
    assert_eq!(
        summary,
        XcresultSummary {
            result: "Failed".to_owned(),
            title: "Test - MyApp".to_owned(),
            total: 11,
            passed: 10,
            failed: 1,
            skipped: 0,
            expected_failures: 0,
            failures: vec![hbr_test::XcresultFailure {
                failure_text: "Expectation failed: \"a\" == \"b\"".to_owned(),
                target_name: "MyAppTests".to_owned(),
                test_name: "fooTest()".to_owned(),
                identifier_string: "FooTests/fooTest()".to_owned(),
            }],
        },
        "the counts and the failure entry equal the source's recorded values"
    );

    // The version gate: a summary missing a mandatory key refuses
    // typed (the risk table's "interface changed in Xcode 16").
    let stripped: serde_json::Value = {
        let mut value: serde_json::Value =
            serde_json::from_str(RECORDED_XCRESULT_SUMMARY).expect("the fixture reads");
        value
            .as_object_mut()
            .expect("the object")
            .remove("totalTestCount");
        value
    };
    let error = parse_xcresult_summary(&serde_json::to_string(&stripped).expect("the strip"))
        .expect_err("the gate refuses");
    assert!(matches!(error, TestError::XcresultSummaryUnreadable { .. }));
    assert_eq!(
        error.diagnostic().code().raw(),
        1724,
        "the registered HBR-1724"
    );
    assert!(error.to_string().contains("totalTestCount"));
}

/// The balance scenario the A2 fixture records: 24 cases with the
/// durations the recorded T2 replays declare (varied enough to make
/// the balance property observable).
fn timing_scenario() -> Vec<HistoryRecord> {
    let mut records = Vec::new();
    for index in 0..12u32 {
        records.push(HistoryRecord {
            suite: "SwiftTests".to_owned(),
            name: format!("case{index:02}()"),
            dur_ms: 400 + u64::from(index) * 25,
        });
    }
    for index in 0..8u32 {
        records.push(HistoryRecord {
            suite: "IOTests".to_owned(),
            name: format!("file{index:02}()"),
            dur_ms: 1500 - u64::from(index) * 100,
        });
    }
    for index in 0..4u32 {
        records.push(HistoryRecord {
            suite: "UITests".to_owned(),
            name: format!("flow{index:02}()"),
            dur_ms: 3000 + u64::from(index) * 500,
        });
    }
    records
}
