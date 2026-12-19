//! Retry-and-flag-flaky (HM-92 A4): a failing run re-runs under the
//! same lane and argv through the same sanctioned
//! [`ToolDriver`] seam, every attempt's outcomes
//! are preserved, and a case that fails then passes is reported flaky —
//! with both attempts' outputs (the failure locations and messages)
//! carried in the report. The `repeat` scope line is the policy's
//! attempt count; the time-limit scope line rides
//! [`time_limit_events`] (the manifest's declared `timeLimit` budget
//! observed against the run's durations).
//!
//! The journal keeps every attempt's events (the append-only model —
//! each attempt's action end is a real observation) and every flaky
//! case additionally rides a `test_flaky` extension carrying the
//! outcome sequence, the same extension mechanism HM-91's skips use.

use std::collections::BTreeMap;

use hbr_diag::Diagnostic;
use hbr_events::Event;
use hbr_exec::ToolDriver;
use serde_json::Value;

use crate::error::{TestError, TestResult};
use crate::run::{RunSpec, TestOutcome, TestRunReport, run_tests};
use crate::select::Selection;

/// The extension kind a flaky case rides (the journal's extension
/// mechanism preserves it losslessly — the HM-91 skip precedent).
pub const TEST_FLAKY_KIND: &str = "test_flaky";

/// The retry policy: the total attempt count (1 means no retry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// The total attempt count (>= 1).
    pub attempts: u32,
}

impl RetryPolicy {
    /// Plans a policy, refusing the invalid one typed.
    ///
    /// # Errors
    ///
    /// [`TestError::RetryPolicyInvalid`] when `attempts` is zero (a run
    /// that executes nothing is never a policy).
    pub fn new(attempts: u32) -> TestResult<Self> {
        if attempts == 0 {
            return Err(TestError::RetryPolicyInvalid {
                detail: "zero attempts executes nothing (attempts must be >= 1)".to_owned(),
            });
        }
        Ok(Self { attempts })
    }
}

/// One attempt's outcome of a single case (the preserved output).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptOutcome {
    /// The attempt's outcome.
    pub outcome: TestOutcome,
    /// The reported duration, milliseconds.
    pub dur_ms: u64,
    /// The attempt's failure location and message, when it failed.
    pub failure: Option<crate::run::TestFailure>,
}

/// The verdict one case received across the attempts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every attempt passed (no retry consumed for the case).
    Passed,
    /// The case failed in every attempt it ran (or never passed after
    /// failing — a retry never rescues a case into Flaky more than
    /// once).
    Failed,
    /// The case failed then passed on a later attempt: flaky, with every
    /// attempt's output preserved in [`CaseVerdict::attempts`].
    Flaky,
}

impl Verdict {
    /// The stable wire text of the verdict.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Flaky => "flaky",
        }
    }
}

/// One case's cross-attempt record: the verdict and every attempt's
/// outcome (the both-attempts-preserved guarantee lives here — the
/// report never collapses the history).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseVerdict {
    /// The case's verbatim identifier.
    pub identifier: String,
    /// Every attempt's outcome, in attempt order.
    pub attempts: Vec<AttemptOutcome>,
    /// The verdict the attempts determine.
    pub verdict: Verdict,
}

/// The retry run's report: every attempt's full report (outputs
/// preserved at the run level too) and every case's cross-attempt
/// verdict.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RetryReport {
    /// Every attempt's parsed report, in attempt order.
    pub attempts: Vec<TestRunReport>,
    /// Every case's cross-attempt verdict (sorted by identifier, so the
    /// report is deterministic for a given run set).
    pub cases: Vec<CaseVerdict>,
}

impl RetryReport {
    /// Whether the final attempt's suite passed (every case passed or
    /// skipped).
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.attempts.last().is_some_and(TestRunReport::all_passed)
    }

    /// The flaky cases' identifiers, sorted.
    #[must_use]
    pub fn flaky(&self) -> Vec<String> {
        self.cases
            .iter()
            .filter(|case| case.verdict == Verdict::Flaky)
            .map(|case| case.identifier.clone())
            .collect()
    }
}

/// Runs the suite under the retry policy through the same delegation
/// seam [`run_tests`] uses: attempt 1 through
/// `policy.attempts`, stopping at the first attempt whose suite passes.
/// Every attempt's report is preserved; the per-case verdicts are the
/// cross-attempt determination (fail then pass is flaky).
///
/// # Errors
///
/// [`TestError::RetryPolicyInvalid`] when the policy is invalid; the
/// [`run_tests`] errors surface from the attempt
/// that produced them (a spawn refusal or an unreadable output is not
/// retried — only a failing suite is).
pub fn run_tests_with_retry<D: ToolDriver>(
    driver: &D,
    spec: &RunSpec,
    selection: &Selection,
    blueprint_name: &str,
    policy: RetryPolicy,
    sink: &dyn hbr_events::EventSink,
) -> TestResult<RetryReport> {
    let mut attempts: Vec<TestRunReport> = Vec::with_capacity(policy.attempts as usize);
    for _ in 0..policy.attempts {
        let report = run_tests(driver, spec, selection, blueprint_name, sink)?;
        attempts.push(report);
        if attempts.last().is_some_and(TestRunReport::all_passed) {
            break;
        }
    }
    let report = RetryReport {
        cases: case_verdicts(&attempts),
        attempts,
    };
    for event in flaky_events(&report) {
        sink.emit(event);
    }
    Ok(report)
}

/// The cross-attempt verdicts: one record per case identifier, the
/// attempts in order, the verdict from the outcome sequence (fail then
/// pass is flaky; pass everywhere is passed; anything else is failed).
/// The case order is the identifier sort (deterministic).
#[must_use]
pub fn case_verdicts(attempts: &[TestRunReport]) -> Vec<CaseVerdict> {
    let mut by_identifier: BTreeMap<String, Vec<AttemptOutcome>> = BTreeMap::new();
    for attempt in attempts {
        for case in &attempt.cases {
            by_identifier
                .entry(case.identifier.clone())
                .or_default()
                .push(AttemptOutcome {
                    outcome: case.outcome,
                    dur_ms: case.dur_ms,
                    failure: case.failure.clone(),
                });
        }
    }
    by_identifier
        .into_iter()
        .map(|(identifier, attempts)| {
            let mut ever_failed = false;
            let mut verdict = Verdict::Passed;
            for outcome in &attempts {
                match outcome.outcome {
                    TestOutcome::Failed => ever_failed = true,
                    TestOutcome::Passed | TestOutcome::Skipped => {
                        if ever_failed {
                            verdict = Verdict::Flaky;
                        }
                    }
                }
            }
            if verdict == Verdict::Passed && ever_failed {
                verdict = Verdict::Failed;
            }
            CaseVerdict {
                identifier,
                attempts,
                verdict,
            }
        })
        .collect()
}

/// The flaky extension events: one `test_flaky` extension per flaky
/// case, carrying the attempt count, the outcome sequence and every
/// attempt's failure output (the compact trace beside the preserved
/// reports).
#[must_use]
pub fn flaky_events(report: &RetryReport) -> Vec<Event> {
    report
        .cases
        .iter()
        .filter(|case| case.verdict == Verdict::Flaky)
        .map(|case| {
            let mut fields = BTreeMap::new();
            fields.insert(
                "action_id".to_owned(),
                Value::String(case.identifier.clone()),
            );
            fields.insert(
                "attempts".to_owned(),
                Value::from(u64::try_from(case.attempts.len()).unwrap_or(u64::MAX)),
            );
            fields.insert(
                "outcomes".to_owned(),
                Value::String(
                    case.attempts
                        .iter()
                        .map(|outcome| outcome.outcome.as_str())
                        .collect::<Vec<&str>>()
                        .join(","),
                ),
            );
            fields.insert(
                "failures".to_owned(),
                Value::String(
                    case.attempts
                        .iter()
                        .filter_map(|outcome| outcome.failure.as_ref())
                        .map(|failure| format!("{}: {}", failure.location, failure.message))
                        .collect::<Vec<String>>()
                        .join(" | "),
                ),
            );
            Event::Extension {
                kind: TEST_FLAKY_KIND.to_owned(),
                fields,
            }
        })
        .collect()
}

/// The time-limit observations (the scope's "time limits" line): every
/// case whose attempt duration exceeds the budget its manifest record
/// declared (`timeLimit.limit`) rides a registered `HBR-1715`
/// diagnostic event naming the case, the observed duration and the
/// budget. The declared budget is advisory here (the runner owns
/// enforcement); this is the observation the report carries.
#[must_use]
pub fn time_limit_events(
    discovered: &[crate::swift_testing::DiscoveredTest],
    report: &TestRunReport,
) -> Vec<Event> {
    let budgets: BTreeMap<&str, u64> = discovered
        .iter()
        .filter_map(|test| {
            test.time_limit.map(|limit| {
                // The seconds-to-milliseconds conversion rides the
                // textual round-trip (no float casts — the same rule
                // the result-line parser applies).
                let ms: u64 = format!("{:.0}", limit * 1000.0).parse().unwrap_or(0);
                (test.id.as_str(), ms)
            })
        })
        .collect();
    let mut events = Vec::new();
    for case in &report.cases {
        let Some(budget_ms) = budgets.get(case.identifier.as_str()) else {
            continue;
        };
        if case.dur_ms > *budget_ms {
            events.push(Event::Diagnostic {
                action_id: case.identifier.clone(),
                code: format!("HBR-{}", crate::error::codes::TIME_LIMIT_EXCEEDED),
                message: format!(
                    "the test case exceeded its declared time limit: {} ran {} ms against the declared {} ms",
                    case.identifier, case.dur_ms, budget_ms
                ),
            });
        }
    }
    events
}

/// The failing-run diagnostic of a retry report: the final attempt's
/// first failed case's registered diagnostic (the CLI surfaces it after
/// the run; a flaky rescue means no diagnostic).
#[must_use]
pub fn retry_failure_diagnostic(report: &RetryReport) -> Option<Diagnostic> {
    let attempt = report.attempts.last()?;
    crate::run::failure_diagnostic(attempt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{TestCaseOutcome, TestFailure};

    /// One case's outcome line (the report shapes the verdicts read).
    fn case(
        identifier: &str,
        outcome: TestOutcome,
        failure: Option<(&str, &str)>,
    ) -> TestCaseOutcome {
        TestCaseOutcome {
            identifier: identifier.to_owned(),
            outcome,
            dur_ms: 1,
            failure: failure.map(|(location, message)| TestFailure {
                location: location.to_owned(),
                message: message.to_owned(),
            }),
        }
    }

    /// The verdict matrix: pass-pass is Passed, fail-fail is Failed,
    /// fail-pass is Flaky (the pin's shape), pass-fail is Failed (a
    /// later failure is not a rescue).
    #[test]
    fn verdict_matrix() {
        let verdicts = case_verdicts(&[
            TestRunReport {
                cases: vec![
                    case("A", TestOutcome::Passed, None),
                    case("B", TestOutcome::Failed, Some(("B.swift:1", "boom"))),
                    case("C", TestOutcome::Failed, Some(("C.swift:1", "boom"))),
                    case("D", TestOutcome::Passed, None),
                ],
                exit: 1,
            },
            TestRunReport {
                cases: vec![
                    case("A", TestOutcome::Passed, None),
                    case("B", TestOutcome::Failed, Some(("B.swift:1", "boom again"))),
                    case("C", TestOutcome::Passed, None),
                ],
                exit: 0,
            },
        ]);
        let verdict = |identifier: &str| {
            verdicts
                .iter()
                .find(|case| case.identifier == identifier)
                .map(|case| case.verdict)
        };
        assert_eq!(verdict("A"), Some(Verdict::Passed));
        assert_eq!(verdict("B"), Some(Verdict::Failed));
        assert_eq!(verdict("C"), Some(Verdict::Flaky), "fail then pass");
        assert_eq!(verdict("D"), Some(Verdict::Passed));
        // Both attempts preserved on the flaky case: the outcomes and
        // the failure outputs of both attempts ride.
        let flaky = verdicts
            .iter()
            .find(|case| case.identifier == "C")
            .expect("C");
        assert_eq!(flaky.attempts.len(), 2);
        assert_eq!(flaky.attempts[0].outcome, TestOutcome::Failed);
        assert_eq!(
            flaky.attempts[0]
                .failure
                .as_ref()
                .expect("the failure")
                .message,
            "boom"
        );
        assert_eq!(flaky.attempts[1].outcome, TestOutcome::Passed);
        assert!(
            flaky.attempts[1].failure.is_none(),
            "the rescue carries no failure"
        );
    }

    /// The flaky extension carries the outcome sequence and both
    /// failures' outputs.
    #[test]
    fn flaky_extension_carries_both_attempts() {
        let report = RetryReport {
            attempts: Vec::new(),
            cases: vec![CaseVerdict {
                identifier: "C".to_owned(),
                attempts: vec![
                    AttemptOutcome {
                        outcome: TestOutcome::Failed,
                        dur_ms: 2,
                        failure: Some(TestFailure {
                            location: "C.swift:1".to_owned(),
                            message: "boom".to_owned(),
                        }),
                    },
                    AttemptOutcome {
                        outcome: TestOutcome::Passed,
                        dur_ms: 1,
                        failure: None,
                    },
                ],
                verdict: Verdict::Flaky,
            }],
        };
        let events = flaky_events(&report);
        assert_eq!(events.len(), 1);
        let Event::Extension { kind, fields } = &events[0] else {
            panic!("the flaky event is an extension");
        };
        assert_eq!(kind, "test_flaky");
        assert_eq!(
            fields.get("outcomes"),
            Some(&Value::String("failed,passed".to_owned()))
        );
        assert_eq!(
            fields.get("failures"),
            Some(&Value::String("C.swift:1: boom".to_owned()))
        );
    }
}
