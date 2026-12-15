//! The HM-92 pin suite (`hbr-test`). The pins ride the real interfaces:
//! the swift-testing stream parses over the normative ABI schema (see
//! `fixtures/test/provenance.md`), the events report through the real
//! `hbr-events` model (the journal wire encoding round-trips), sharding
//! buckets over the content hash, `--affected` walks the real
//! `hbr-graph` `ActionGraph`, and the retry lane runs over the real
//! `hbr-exec` `ToolDriver` seam with scripted responses.
//!
//! Plan pins, quoted verbatim from `milestones/HM-92.md`:
//!
//! > **A1** "Swift Testing JSON event streams parse into the events
//! > model (goldens from recorded streams)."
//!
//! > **A2** "Sharding is deterministic: the union of shards equals the
//! > full set with no overlap (property test)."
//!
//! > **A3** "--affected selects exactly the test targets whose
//! > transitive dependencies include changed files (graph test)."
//!
//! > **A4** "A test that fails then passes on retry is reported flaky
//! > with both attempts' outputs preserved."

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use hbr_events::Event;
use hbr_test::{
    DiscoveredTest, EventKind, SWIFT_TESTING_VERSIONS, StreamRecord, StreamVersion, discover_tests,
    events_from_stream, parse_stream, parse_stream_line, swift_test_key,
};
use serde_json::Value;

/// The recorded swift-testing stream (see `fixtures/test/provenance.md`
/// for the field-by-field sources).
const RECORDED: &str = include_str!("../../../fixtures/test/swift-testing-stream.jsonl");

/// **A1** "Swift Testing JSON event streams parse into the events model
/// (goldens from recorded streams)." (T2, parse half): every recorded
/// line parses, the manifest records are the discovery reading
/// (discovery via list), the version gate accepts the documented
/// versions and refuses a future one typed (`HBR-1710`), and the
/// `"6.3.0"` patch spelling normalizes onto the `6.3` schema.
#[test]
fn a1_t2_recorded_stream_parses_and_gates_the_version() {
    let records = parse_stream(RECORDED).expect("the recorded stream reads");
    assert_eq!(records.len(), 17, "the recorded line count");
    let discovered: Vec<DiscoveredTest> = discover_tests(&records);
    assert_eq!(discovered.len(), 4, "the manifest records");
    assert_eq!(
        discovered[0].id,
        "CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5"
    );
    assert!(!discovered[0].is_parameterized);
    assert!(discovered[2].is_parameterized, "the parameterized record");
    assert_eq!(
        discovered[3].time_limit,
        Some(60.0),
        "the 6.4+ timeLimit limit field reads"
    );
    assert_eq!(
        discovered[0]
            .source_location
            .as_ref()
            .expect("located")
            .position(),
        "CartTests/CartTotalTests.swift:12"
    );

    // The version gate: the supported list is exactly the ABI document's
    // version history, the future major refuses typed, the patch
    // spelling normalizes.
    assert_eq!(
        SWIFT_TESTING_VERSIONS,
        ["0", "6.3", "6.4", "6.5"],
        "the documented version history"
    );
    let future =
        serde_json::json!({"version": "7.0", "kind": "event", "payload": {"kind": "runStarted"}});
    let error =
        hbr_test::parse_stream_line(&future.to_string()).expect_err("a future major refuses");
    assert!(error.diagnostic().code().raw() == 1710, "HBR-1710");
    let patch =
        serde_json::json!({"version": "6.3.0", "kind": "event", "payload": {"kind": "runStarted"}});
    assert!(
        parse_stream_line(&patch.to_string()).is_ok(),
        "the 6.3.0 spelling"
    );
    let v0 = serde_json::json!({"version": 0, "kind": "test", "payload": {"id": "T.test()/T.swift:1:1", "name": "test()"}});
    assert!(
        parse_stream_line(&v0.to_string()).is_ok(),
        "the ST-0002 version"
    );
}

/// **A1** "Swift Testing JSON event streams parse into the events model
/// (goldens from recorded streams)." (T2, events half): the player maps
/// the recorded stream onto the events model — case starts/ends as
/// action events in the `swift-testing` domain with content-derived
/// keys, the failing issue as the `HBR-1704` diagnostic carrying the
/// issue's location, the skip/attachment/run boundaries as extensions —
/// and the mapped events round-trip through the journal wire encoding.
/// The events are golden-checked (update with `HBR_UPDATE_GOLDENS=1`).
#[test]
fn a1_t2_stream_maps_onto_the_events_model_golden() {
    let records = parse_stream(RECORDED).expect("the recorded stream reads");
    let events = events_from_stream(&records);

    // The event census: 4 started (3 tests + 1 case iteration) with
    // their 4 ends, 1 failing-issue diagnostic, 1 skip, 1 attachment,
    // 1 run boundary pair. The unrecognized-kind contract: the stream
    // carries none, so nothing is dropped.
    let action_starts = events
        .iter()
        .filter(|event| matches!(event, Event::ActionStart { .. }))
        .count();
    let action_ends = events
        .iter()
        .filter(|event| matches!(event, Event::ActionEnd { .. }))
        .count();
    let diagnostics = events
        .iter()
        .filter(|event| matches!(event, Event::Diagnostic { .. }))
        .count();
    let extensions = events
        .iter()
        .filter(|event| matches!(event, Event::Extension { .. }))
        .count();
    assert_eq!(action_starts, 4, "the started cases");
    assert_eq!(action_ends, 4, "the ended cases");
    assert_eq!(diagnostics, 1, "the failing issue");
    assert_eq!(extensions, 4, "skip + attachment + run start + run end");

    // The failing issue's diagnostic carries the registered code and
    // the issue's source location.
    let failure = events
        .iter()
        .find_map(|event| match event {
            Event::Diagnostic { code, message, .. } if code == "HBR-1704" => Some(message.clone()),
            _ => None,
        })
        .expect("the failure diagnostic");
    assert!(
        failure.contains("CartTotalTests.swift:19"),
        "the issue's location rides: {failure}"
    );
    assert!(
        failure.contains("Expectation failed"),
        "the stream's fail text rides"
    );

    // The case keys are content-derived and stable across runs (no
    // wall-clock, no path).
    assert_eq!(
        swift_test_key("CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5"),
        swift_test_key("CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5"),
        "content-derived"
    );
    assert!(
        swift_test_key("a").starts_with("hbr:v1:swift-testing:"),
        "the domain rides the key"
    );

    // The durations: the pass with the 0.01 seconds message renders 10
    // ms (instant delta and message agree).
    let ended = events
        .iter()
        .find_map(|event| match event {
            Event::ActionEnd {
                action_id, dur_ms, ..
            } if action_id.contains("totalWithTax") => Some(*dur_ms),
            _ => None,
        })
        .expect("the passed case ends");
    assert_eq!(ended, 10, "the 0.01 seconds case");

    // The golden: the journal wire encoding of the mapped events (update
    // with `HBR_UPDATE_GOLDENS=1`).
    let lines: Vec<String> = events
        .iter()
        .map(|event| serde_json::to_string(event).expect("the journal encoding"))
        .collect();
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm92_swift_testing_events.jsonl");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden.parent().expect("the goldens dir has a parent"))
            .expect("the goldens dir creates");
        std::fs::write(&golden, format!("{}\n", lines.join("\n"))).expect("the golden writes");
    }
    let recorded = std::fs::read_to_string(&golden)
        .expect("the golden exists (generate with HBR_UPDATE_GOLDENS=1)");
    let recorded: Vec<&str> = recorded.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(
        lines.len(),
        recorded.len(),
        "the event count matches the golden"
    );
    for (line, expected) in lines.iter().zip(recorded.iter()) {
        assert_eq!(line, *expected, "the journal encoding of one event");
        // And the round-trip: every mapped event reads back through the
        // journal schema losslessly.
        let parsed: Event = serde_json::from_str(line).expect("the event reads back");
        assert_eq!(
            serde_json::to_string(&parsed)
                .expect("the encoding")
                .as_str(),
            line,
            "the round-trip is lossless"
        );
    }
}

/// **A1** "Swift Testing JSON event streams parse into the events model
/// (goldens from recorded streams)." (T1, edge set): a malformed line
/// refuses `HBR-1711`, an unreadable payload refuses `HBR-1711`, an
/// unrecognized event kind is ignored per the ABI contract, and the
/// crashed-run tail (a `testStarted` with no matching end) reports no
/// invented end.
#[test]
fn a1_t1_stream_edges_refuse_and_ignore_by_contract() {
    // Not JSON.
    let error = parse_stream_line("definitely not json").expect_err("a non-JSON line refuses");
    assert_eq!(error.diagnostic().code().raw(), 1711, "HBR-1711");
    // Not an envelope.
    let error = parse_stream_line("[1, 2, 3]").expect_err("a non-object line refuses");
    assert_eq!(error.diagnostic().code().raw(), 1711, "HBR-1711");
    // An envelope without its payload.
    let error = parse_stream_line(r#"{"version": 0, "kind": "event"}"#).expect_err("no payload");
    assert_eq!(error.diagnostic().code().raw(), 1711, "HBR-1711");

    // The unrecognized-kind contract: the line parses, the player
    // ignores it (the ABI document: unrecognized kinds are ignored
    // line-by-line; additional kinds may be added).
    let unknown = r#"{"version": "6.3", "kind": "event", "payload": {"kind": "testPlanRerouted", "testID": "T.test()/T.swift:1:1"}}"#;
    let record = parse_stream_line(unknown)
        .expect("an unknown kind still parses")
        .expect("a record");
    let StreamRecord::Event(event) = &record else {
        panic!("the unknown-kind line is an event record");
    };
    assert_eq!(event.kind, EventKind::Other("testPlanRerouted".to_owned()));
    assert!(
        events_from_stream(std::slice::from_ref(&record)).is_empty(),
        "the unknown kind is ignored"
    );

    // The crashed-run tail: a started case with no end yields exactly
    // one event (the start), no invented end.
    let tail = r#"{"version": "6.3", "kind": "event", "payload": {"kind": "testStarted", "instant": {"absolute": 1.0, "since1970": 100.0}, "testID": "T.test()/T.swift:1:1"}}"#;
    let record = parse_stream_line(tail)
        .expect("the tail reads")
        .expect("a record");
    let events = events_from_stream(&[record]);
    assert_eq!(events.len(), 1, "only the start");
    assert!(matches!(events[0], Event::ActionStart { .. }));
}

/// The supported version list parses (the gate's own unit).
#[test]
fn a1_t1_version_values_parse() {
    assert_eq!(
        StreamVersion::parse(&serde_json::json!(0)).expect("the number"),
        StreamVersion::V0
    );
    assert_eq!(
        StreamVersion::parse(&serde_json::json!("6.3")).expect("the string"),
        StreamVersion::V63
    );
    assert_eq!(
        StreamVersion::parse(&serde_json::json!("6.3.0")).expect("the patch spelling"),
        StreamVersion::V63
    );
    let error =
        StreamVersion::parse(&serde_json::json!("5.9")).expect_err("an old version refuses");
    assert_eq!(error.diagnostic().code().raw(), 1710, "HBR-1710");
    let error = StreamVersion::parse(&serde_json::json!(true)).expect_err("a non-version refuses");
    assert_eq!(error.diagnostic().code().raw(), 1710, "HBR-1710");
}

/// The golden file covers the recorded stream end to end (the set of
/// action ids the golden carries is the set the player maps).
#[test]
fn a1_t2_golden_covers_the_recorded_set() {
    let records = parse_stream(RECORDED).expect("the recorded stream reads");
    let events = events_from_stream(&records);
    let mapped: BTreeSet<String> = events
        .iter()
        .filter_map(|event| match event {
            Event::ActionStart { action_id, .. } => Some(action_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(mapped.len(), 4, "one start per started case");
    let golden = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm92_swift_testing_events.jsonl"),
    )
    .expect("the golden exists");
    let golden_action_starts = golden
        .lines()
        .filter(|line| line.contains("\"action_start\""))
        .count();
    assert_eq!(golden_action_starts, 4, "the golden carries the starts");
}

/// The scripted sequence driver: one recorded response per invocation,
/// in call order — the attempt-sequenced fake the retry lane replays
/// (the real `ToolDriver` trait, a fake standing in for the runner).
struct ScriptedSequence {
    responses: std::sync::Mutex<Vec<hbr_exec::ToolResponse>>,
}

impl ScriptedSequence {
    fn new(responses: Vec<hbr_exec::ToolResponse>) -> Self {
        Self {
            responses: std::sync::Mutex::new(responses),
        }
    }
}

impl hbr_exec::ToolDriver for ScriptedSequence {
    fn run(
        &self,
        _req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        // One recorded response per invocation, consumed in call order —
        // the attempt-sequenced replay the retry lane runs against.
        let mut responses = self.responses.lock().expect("the script lock");
        if responses.is_empty() {
            return Err(hbr_diag::Diagnostic::new(
                hbr_diag::Code::new(301),
                "the script is exhausted".to_owned(),
                "record one response per attempt",
            ));
        }
        Ok(responses.remove(0))
    }
}

/// The capture sink (the three-line sink the `EventSink` contract names).
#[derive(Default)]
struct CaptureSink {
    events: std::sync::Mutex<Vec<Event>>,
}

impl hbr_events::EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.events.lock().expect("the capture lock").push(event);
    }
}

/// The xctest-style result text one attempt prints (the documented
/// `Test Case` line set with the failure block).
fn attempt_stdout(failures: &[(&str, &str, &str)]) -> String {
    let mut text = String::new();
    text.push_str("Test Suite 'CartTests' started\n");
    text.push_str("Test Case '-[CartTests.CartTotalTests totalWithTax]' started\n");
    if failures
        .iter()
        .any(|(case, _, _)| case.contains("totalWithTax"))
    {
        text.push_str(
            "Test Case '-[CartTests.CartTotalTests totalWithTax]' failed (0.01 seconds).\n",
        );
    } else {
        text.push_str(
            "Test Case '-[CartTests.CartTotalTests totalWithTax]' passed (0.01 seconds).\n",
        );
    }
    text.push_str("Test Case '-[CartTests.CartTotalTests totalWithEmptyCart]' started\n");
    for (case, location, message) in failures {
        let _ = writeln!(text, "{location}: error: -[CartTests.{case}] : {message}");
    }
    if failures
        .iter()
        .any(|(case, _, _)| case.contains("totalWithEmptyCart"))
    {
        text.push_str(
            "Test Case '-[CartTests.CartTotalTests totalWithEmptyCart]' failed (0.001 seconds).\n",
        );
    } else {
        text.push_str(
            "Test Case '-[CartTests.CartTotalTests totalWithEmptyCart]' passed (0.001 seconds).\n",
        );
    }
    text
}

/// **A4** "A test that fails then passes on retry is reported flaky
/// with both attempts' outputs preserved." (T2 over the real seam): the
/// retry lane runs the same delegation argv twice through the scripted
/// sequence driver — the first attempt fails one case, the second
/// passes it — and the report flags the case flaky with both attempts'
/// outputs preserved (the failure location and message of attempt one
/// and the clean pass of attempt two), while the passing case stays
/// Passed. The events carry every attempt's action ends plus the
/// `test_flaky` extension.
#[test]
fn a4_t2_fail_then_pass_is_flaky_with_both_attempts_preserved() {
    let driver = ScriptedSequence::new(vec![
        hbr_exec::ToolResponse::plain(
            1,
            attempt_stdout(&[(
                "CartTotalTests totalWithEmptyCart",
                "CartTotalTests.swift:19",
                "Expectation failed: (total → 0) == (expected → 1999)",
            )]),
            "",
        ),
        hbr_exec::ToolResponse::plain(0, attempt_stdout(&[]), ""),
    ]);
    let spec = hbr_test::RunSpec {
        lane: hbr_test::TestLane::MacosXctest {
            bundle: std::path::PathBuf::from("Products/UnitTests.xctest"),
        },
        cwd: std::path::PathBuf::from("."),
    };
    let sink = CaptureSink::default();
    let report = hbr_test::run_tests_with_retry(
        &driver,
        &spec,
        &hbr_test::Selection::default(),
        "CartTests",
        hbr_test::RetryPolicy::new(2).expect("the policy validates"),
        &sink,
    )
    .expect("the retry run reads");

    assert_eq!(report.attempts.len(), 2, "the fail then pass pair");
    assert!(report.all_passed(), "the rescue landed");
    let flaky = report.flaky();
    assert_eq!(flaky.len(), 1, "exactly one flaky case");
    let flaky = flaky[0].clone();
    assert!(
        flaky.contains("totalWithEmptyCart"),
        "the rescued case: {flaky}"
    );
    let case = report
        .cases
        .iter()
        .find(|case| case.identifier == flaky)
        .expect("the flaky case's verdict");
    assert_eq!(case.verdict, hbr_test::Verdict::Flaky);
    // Both attempts preserved: the failure output of attempt one and
    // the clean pass of attempt two.
    assert_eq!(case.attempts.len(), 2);
    assert_eq!(case.attempts[0].outcome, hbr_test::TestOutcome::Failed);
    let failure = case.attempts[0]
        .failure
        .as_ref()
        .expect("attempt one failed");
    assert_eq!(failure.location, "CartTotalTests.swift:19");
    assert!(
        failure.message.contains("Expectation failed"),
        "the message rides"
    );
    assert_eq!(case.attempts[1].outcome, hbr_test::TestOutcome::Passed);
    assert!(case.attempts[1].failure.is_none());

    // The never-failed case stays Passed with one attempt.
    let steady = report
        .cases
        .iter()
        .find(|case| case.identifier.contains("totalWithTax"))
        .expect("the steady case");
    assert_eq!(steady.verdict, hbr_test::Verdict::Passed);
    assert_eq!(steady.attempts.len(), 2, "both attempts still observed it");

    // The events: attempt one's failed action end, attempt two's passed
    // end, and the test_flaky extension carrying the outcome sequence
    // and both outputs.
    let events = sink.events.lock().expect("the capture lock").clone();
    let ends = events
        .iter()
        .filter(|event| matches!(event, Event::ActionEnd { .. }))
        .count();
    assert_eq!(ends, 4, "two cases across two attempts");
    let flaky_events: Vec<(String, String)> = events
        .iter()
        .filter_map(|event| match event {
            Event::Extension { kind, fields } if kind == hbr_test::TEST_FLAKY_KIND => Some((
                fields.get("action_id").and_then(Value::as_str)?.to_owned(),
                fields.get("outcomes").and_then(Value::as_str)?.to_owned(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(flaky_events.len(), 1, "one flaky extension");
    assert!(
        flaky_events[0].1.contains("failed,passed"),
        "the outcome sequence rides"
    );
}

/// **A4** (T1, policy edges): a policy of zero attempts refuses typed
/// (`HBR-1714`), a policy of one never retries, and a never-rescued
/// failure stays Failed with every attempt's output preserved.
#[test]
fn a4_t1_policy_edges_and_the_failed_verdict() {
    let zero = hbr_test::RetryPolicy::new(0).expect_err("zero attempts refuse");
    assert_eq!(zero.diagnostic().code().raw(), 1714, "HBR-1714");

    let driver = ScriptedSequence::new(vec![hbr_exec::ToolResponse::plain(
        1,
        attempt_stdout(&[(
            "CartTotalTests totalWithEmptyCart",
            "CartTotalTests.swift:19",
            "Expectation failed",
        )]),
        "",
    )]);
    let spec = hbr_test::RunSpec {
        lane: hbr_test::TestLane::MacosXctest {
            bundle: std::path::PathBuf::from("Products/UnitTests.xctest"),
        },
        cwd: std::path::PathBuf::from("."),
    };
    // One attempt: no retry, the case stays Failed with its output.
    let report = hbr_test::run_tests_with_retry(
        &driver,
        &spec,
        &hbr_test::Selection::default(),
        "CartTests",
        hbr_test::RetryPolicy::new(1).expect("the policy validates"),
        &hbr_test::NullSink,
    )
    .expect("the run reads");
    assert_eq!(report.attempts.len(), 1, "one attempt, no retry");
    assert!(!report.all_passed());
    let case = report
        .cases
        .iter()
        .find(|case| case.identifier.contains("totalWithEmptyCart"))
        .expect("the failing case");
    assert_eq!(case.verdict, hbr_test::Verdict::Failed);
    assert_eq!(case.attempts.len(), 1);
    assert!(
        case.attempts[0].failure.is_some(),
        "the failure output is preserved"
    );
    // The failure diagnostic surfaces from the final attempt.
    let diagnostic = hbr_test::retry_failure_diagnostic(&report).expect("the diagnostic");
    assert_eq!(diagnostic.code().raw(), 1704, "HBR-1704");
}

/// The time-limit observation (the scope's "time limits" line): a case
/// that ran longer than its manifest `timeLimit.limit` rides a
/// registered `HBR-1715` diagnostic event naming the case, the observed
/// duration and the budget; a case within budget rides none.
#[test]
fn time_limit_exceeded_rides_the_registered_diagnostic() {
    let discovered = vec![hbr_test::DiscoveredTest {
        id: "CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5".to_owned(),
        display_name: None,
        name: "totalWithTax()".to_owned(),
        is_parameterized: false,
        test_kind: "function".to_owned(),
        source_location: None,
        time_limit: Some(0.005),
        raw: serde_json::json!({}),
    }];
    let report = hbr_test::TestRunReport {
        cases: vec![hbr_test::TestCaseOutcome {
            identifier: "CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5"
                .to_owned(),
            outcome: hbr_test::TestOutcome::Passed,
            dur_ms: 10,
            failure: None,
        }],
        exit: 0,
    };
    let events = hbr_test::time_limit_events(&discovered, &report);
    assert_eq!(events.len(), 1, "the overrun is observed");
    let Event::Diagnostic { code, message, .. } = &events[0] else {
        panic!("the overrun rides a diagnostic");
    };
    assert_eq!(code, "HBR-1715");
    assert!(
        message.contains("10 ms") && message.contains("5 ms"),
        "the budget rides: {message}"
    );

    // Within budget: no observation.
    let quiet = hbr_test::TestRunReport {
        cases: vec![hbr_test::TestCaseOutcome {
            identifier: "CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5"
                .to_owned(),
            outcome: hbr_test::TestOutcome::Passed,
            dur_ms: 4,
            failure: None,
        }],
        exit: 0,
    };
    let quiet_events = hbr_test::time_limit_events(&discovered, &quiet);
    assert!(quiet_events.is_empty(), "within budget: no observation");
}
