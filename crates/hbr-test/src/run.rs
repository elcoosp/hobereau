//! The execution delegation (HM-91 A4): the runner's argv plans through
//! the sanctioned [`hbr_exec::ToolDriver`] seam — the macOS lane
//! delegates to the platform's `xctest` agent, the simulator/device
//! lanes delegate to `xcodebuild test-without-building` with the
//! generated `.xctestrun` document — and the runner's result lines
//! parse into the events model: pass and fail ride the action events
//! with their durations, a failure's location rides a registered
//! `Diagnostic` event, and a skip rides the
//! journal's extension mechanism (the native-kind widening is an
//! events-milestone decision, not this row's).

use std::path::PathBuf;

use blake3::Hasher;
use hbr_diag::Diagnostic;
use hbr_events::Event;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_model::DestinationSpec;

use crate::error::{TestError, TestResult};
use crate::select::Selection;

/// The event domain the test actions carry (the action events' `domain`
/// field: `hbr:v1:xctest:<blake3>` keys).
pub const TEST_DOMAIN: &str = "xctest";

/// The extension kind a skipped case rides (the journal schema's
/// extension mechanism preserves it losslessly; A4's "skip").
pub const TEST_SKIPPED_KIND: &str = "test_skipped";

/// The `HBR-1704` code string a failed case's diagnostic event carries.
pub const TEST_CASE_FAILED_CODE: &str = "HBR-1704";

/// One lane's execution description: what the delegation runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestLane {
    /// The macOS lane: the platform `xctest` agent over the built
    /// bundle (the agent path the xctestrun's `TestHostPath` names for
    /// logic tests).
    MacosXctest {
        /// The built `.xctest` bundle path.
        bundle: PathBuf,
    },
    /// The simulator/device lane: `xcodebuild test-without-building`
    /// over the generated document (the delegation owns boot, install
    /// and launch; the document is this crate's A1 product).
    SimulatorXcodebuild {
        /// The generated `.xctestrun` document path.
        xctestrun: PathBuf,
        /// The destination the delegation runs on (rendered into the
        /// argv; resolve it against a recorded device list with
        /// `hbr-device`'s real resolver when a list is available).
        destination: DestinationSpec,
    },
}

/// The run specification: the lane and the working directory the
/// delegation runs in.
#[derive(Clone, Debug)]
pub struct RunSpec {
    /// The lane's execution description.
    pub lane: TestLane,
    /// The working directory (the delegation runs rooted here).
    pub cwd: PathBuf,
}

impl RunSpec {
    /// The delegation's argv for this spec: the documented
    /// `xcodebuild test-without-building -xctestrun <path> -destination
    /// <spec>` form on the simulator lane, `xctest <bundle>` on the
    /// macOS lane, with the selection's `-only-testing:`/
    /// `-skip-testing:` elements riding the xcodebuild lane's argv.
    #[must_use]
    pub fn execution_argv(&self, selection: &Selection, blueprint_name: &str) -> Vec<String> {
        match &self.lane {
            TestLane::MacosXctest { bundle } => {
                vec!["xctest".to_owned(), bundle.display().to_string()]
            }
            TestLane::SimulatorXcodebuild {
                xctestrun,
                destination,
            } => {
                let mut argv = vec![
                    "xcodebuild".to_owned(),
                    "test-without-building".to_owned(),
                    "-xctestrun".to_owned(),
                    xctestrun.display().to_string(),
                    "-destination".to_owned(),
                    destination.render(),
                ];
                argv.extend(crate::select::selection_argv(selection, blueprint_name));
                argv
            }
        }
    }
}

/// One parsed test case outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCaseOutcome {
    /// The runner's verbatim case identifier (`-[Module.Class method]`).
    pub identifier: String,
    /// The outcome (pass, fail, skip).
    pub outcome: TestOutcome,
    /// The reported duration, milliseconds (the runner's seconds,
    /// rounded to the nearest millisecond).
    pub dur_ms: u64,
    /// The failure's location and message (failed cases only).
    pub failure: Option<TestFailure>,
}

/// A test outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestOutcome {
    /// The case passed.
    Passed,
    /// The case failed.
    Failed,
    /// The case skipped.
    Skipped,
}

impl TestOutcome {
    /// The stable wire text of the outcome.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// A failure's location and message, as the runner reported them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestFailure {
    /// The `file:line` location the failure block named.
    pub location: String,
    /// The failure message after the location.
    pub message: String,
}

/// A parsed run report: every case outcome and the delegation's exit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestRunReport {
    /// The cases in output order.
    pub cases: Vec<TestCaseOutcome>,
    /// The delegation's exit status.
    pub exit: i32,
}

impl TestRunReport {
    /// Whether every parsed case passed (a skipped case is not a
    /// failure).
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.cases
            .iter()
            .all(|case| case.outcome != TestOutcome::Failed)
    }
}

/// The documented result line the runner prints:
/// `Test Case '-[Module.Class method]' passed (0.001 seconds).`
/// (and the `failed`/`skipped` verbs). Returns the identifier, the
/// outcome and the seconds.
fn parse_case_line(line: &str) -> TestResult<Option<(String, TestOutcome, f64)>> {
    let Some(rest) = line.strip_prefix("Test Case '") else {
        return Ok(None);
    };
    // `rest` runs to end of line; the identifier ends at the `]' `
    // separator (the bracket stays part of the verbatim identifier).
    let Some(close) = rest.find("]' ") else {
        return Ok(None);
    };
    let identifier = &rest[..=close];
    if !identifier.starts_with("-[") || !identifier.ends_with(']') {
        return Err(TestError::ResultsUnreadable {
            detail: format!(
                "the case identifier {identifier:?} is not the '-[Module.Class method]' form"
            ),
        });
    }
    let verb_rest = &rest[close + 3..];
    let Some((verb, seconds)) = outcome_verb(verb_rest) else {
        // The `started` verb (and any other non-outcome line) is part
        // of the documented set but carries no outcome: it passes
        // through — only outcome-bearing lines parse.
        return Ok(None);
    };
    let Some(seconds_text) = seconds.strip_suffix(" seconds).") else {
        return Err(TestError::ResultsUnreadable {
            detail: format!("the case line {line:?} carries no duration"),
        });
    };
    let Ok(seconds) = seconds_text.parse::<f64>() else {
        return Err(TestError::ResultsUnreadable {
            detail: format!("the duration {seconds_text:?} does not parse"),
        });
    };
    let outcome = match verb {
        "passed" => TestOutcome::Passed,
        "failed" => TestOutcome::Failed,
        _ => TestOutcome::Skipped,
    };
    Ok(Some((identifier.to_owned(), outcome, seconds)))
}

/// The outcome verb of a `Test Case` line's tail: `passed`, `failed`
/// or `skipped`, with the rest after the opening paren. `None` for the
/// non-outcome verbs (`started` and friends).
fn outcome_verb(verb_rest: &str) -> Option<(&'static str, &str)> {
    if let Some(rest) = verb_rest.strip_prefix("passed (") {
        Some(("passed", rest))
    } else if let Some(rest) = verb_rest.strip_prefix("failed (") {
        Some(("failed", rest))
    } else if verb_rest.strip_prefix("skipped (").is_some() {
        Some(("skipped", &verb_rest["skipped (".len()..]))
    } else {
        None
    }
}

/// The documented failure block the runner prints before a failed case:
/// `<file>:<line>: error: -[Module.Class method] : <message>`.
fn parse_failure_line(line: &str) -> Option<(String, String, String)> {
    let error_at = line.find(": error: ")?;
    let location = line[..error_at].to_owned();
    let rest = &line[error_at + ": error: ".len()..];
    let close = rest.find("] : ")?;
    let identifier = &rest[..=close];
    let message = &rest[close + "] : ".len()..];
    Some((identifier.to_owned(), location, message.to_owned()))
}

/// Parses the runner's stdout into the case outcomes (the documented
/// `Test Case` line set; non-case lines pass through).
///
/// # Errors
///
/// [`TestError::ResultsUnreadable`] when a case line is malformed or a
/// failed case carries no failure block (the documented shape always
/// names the location).
pub fn parse_result_lines(stdout: &str) -> TestResult<Vec<TestCaseOutcome>> {
    let mut cases: Vec<TestCaseOutcome> = Vec::new();
    // The failure blocks seen since each case started, keyed by
    // identifier (the error line precedes the case's failed line).
    let mut failures: Vec<(String, TestFailure)> = Vec::new();
    for line in stdout.lines() {
        let line = line.trim_end();
        if let Some((identifier, location, message)) = parse_failure_line(line) {
            failures.push((identifier, TestFailure { location, message }));
            continue;
        }
        if let Some((identifier, outcome, seconds)) = parse_case_line(line)? {
            // The seconds-to-milliseconds conversion rides the textual
            // round-trip the plist engine's date rendering uses (no
            // float casts, the parse fails closed on nonsense).
            let dur_ms: u64 = format!("{:.0}", seconds * 1000.0).parse().unwrap_or(0);
            let failure = if outcome == TestOutcome::Failed {
                let position = failures
                    .iter()
                    .rposition(|(owner, _)| owner == &identifier)
                    .ok_or_else(|| TestError::ResultsUnreadable {
                        detail: format!("the failed case {identifier} carries no failure block"),
                    })?;
                let (_, failure) = failures.remove(position);
                Some(failure)
            } else {
                None
            };
            cases.push(TestCaseOutcome {
                identifier,
                outcome,
                dur_ms,
                failure,
            });
        }
    }
    Ok(cases)
}

/// The action key of one case (`hbr:v1:xctest:<blake3-hex>` over the
/// identifier — content-derived, never wall-clock or path keyed).
#[must_use]
pub fn test_case_key(identifier: &str) -> String {
    let mut hasher = Hasher::new();
    hasher.update(identifier.as_bytes());
    format!("hbr:v1:{TEST_DOMAIN}:{}", hasher.finalize().to_hex())
}

/// The events one parsed report reports through the events model (A4):
/// pass and fail ride `action_start`/`action_end` with their durations;
/// a failure's location rides a `diagnostic` event with the registered
/// `HBR-1704` code; a skip rides the journal's extension mechanism
/// (`test_skipped`, preserved losslessly).
#[must_use]
pub fn events_for(report: &TestRunReport) -> Vec<Event> {
    let mut events = Vec::with_capacity(report.cases.len() * 2);
    for case in &report.cases {
        let key = test_case_key(&case.identifier);
        match case.outcome {
            TestOutcome::Passed | TestOutcome::Failed => {
                events.push(Event::ActionStart {
                    action_id: case.identifier.clone(),
                    domain: TEST_DOMAIN.to_owned(),
                    key: key.clone(),
                    deps: Vec::new(),
                });
                events.push(Event::ActionEnd {
                    action_id: case.identifier.clone(),
                    domain: TEST_DOMAIN.to_owned(),
                    key: key.clone(),
                    dur_ms: case.dur_ms,
                });
                if let Some(failure) = &case.failure {
                    events.push(Event::Diagnostic {
                        action_id: case.identifier.clone(),
                        code: TEST_CASE_FAILED_CODE.to_owned(),
                        message: format!(
                            "the test case failed: {} at {}: {}",
                            case.identifier, failure.location, failure.message
                        ),
                    });
                }
            }
            TestOutcome::Skipped => {
                let mut fields = std::collections::BTreeMap::new();
                fields.insert(
                    "action_id".to_owned(),
                    serde_json::Value::String(case.identifier.clone()),
                );
                fields.insert("dur_ms".to_owned(), serde_json::Value::from(case.dur_ms));
                events.push(Event::Extension {
                    kind: TEST_SKIPPED_KIND.to_owned(),
                    fields,
                });
            }
        }
    }
    events
}

/// Runs the suite through the delegation seam: plans the argv, runs it
/// through `driver`, parses the result lines and reports every event
/// through `sink`. The delegation's non-zero exit with parsed case
/// outcomes is a failing suite (the report carries the exit); a
/// non-zero exit with no parseable outcomes is a tool-level failure
/// (typed `HBR-1707`), and a spawn refusal is the host-lane refusal
/// (`HBR-1706`).
///
/// # Errors
///
/// [`TestError::ResultsUnreadable`] when the runner's output does not
/// read; [`TestError::ExecutionUnavailable`] when the delegation
/// cannot spawn on this host; [`TestError::ExecutionFailed`] when the
/// runner fails before printing any documented result line.
pub fn run_tests<D: ToolDriver>(
    driver: &D,
    spec: &RunSpec,
    selection: &Selection,
    blueprint_name: &str,
    sink: &dyn hbr_events::EventSink,
) -> TestResult<TestRunReport> {
    let argv = spec.execution_argv(selection, blueprint_name);
    let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let request = ToolRequest::new(&argv_refs, spec.cwd.clone(), "test-execution");
    let response = driver.run(&request).map_err(|diagnostic| {
        let detail = format!("{}: {}", diagnostic.code(), diagnostic.message());
        if diagnostic.code().raw() == 1006 || diagnostic.code().raw() == 1007 {
            TestError::ExecutionUnavailable { detail }
        } else {
            TestError::ExecutionFailed { detail }
        }
    })?;
    finish_run(&response, sink)
}

/// Parses a [`ToolResponse`] into the report (the seam the driver and
/// the replay lane share) and reports the events through `sink`.
fn finish_run(
    response: &ToolResponse,
    sink: &dyn hbr_events::EventSink,
) -> TestResult<TestRunReport> {
    let stdout = String::from_utf8_lossy(&response.stdout).to_string();
    let stderr = String::from_utf8_lossy(&response.stderr).to_string();
    let cases = match parse_result_lines(&stdout) {
        Ok(cases) if !cases.is_empty() => cases,
        Ok(_) if response.exit != 0 => {
            return Err(TestError::ExecutionFailed {
                detail: format!(
                    "exit {} with no documented result line; the tool's own output: {stderr}",
                    response.exit
                ),
            });
        }
        Ok(_) => Vec::new(),
        Err(error) => return Err(error),
    };
    let report = TestRunReport {
        cases,
        exit: response.exit,
    };
    for event in events_for(&report) {
        sink.emit(event);
    }
    Ok(report)
}

/// The failing-run diagnostic of one report: the first failed case's
/// registered diagnostic (the CLI surfaces it after the run).
#[must_use]
pub fn failure_diagnostic(report: &TestRunReport) -> Option<Diagnostic> {
    let case = report
        .cases
        .iter()
        .find(|case| case.outcome == TestOutcome::Failed)?;
    let failure = case.failure.as_ref()?;
    Some(Diagnostic::new(
        hbr_diag::Code::new(crate::error::codes::CASE_FAILED),
        format!(
            "the test case failed: {} at {}: {}",
            case.identifier, failure.location, failure.message
        ),
        "read the failure location from the diagnostic (the message carries the case \
         identifier and the file:line the runner reported), open the referenced file at \
         that position and fix the failing assertion or the crash it observed",
    ))
}

/// A no-op sink for callers that only want the report (the events ride
/// the caller's journal otherwise).
#[derive(Debug, Default)]
pub struct NullSink;

impl hbr_events::EventSink for NullSink {
    fn emit(&self, _event: Event) {}
}
