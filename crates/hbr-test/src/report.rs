//! The report lane (HM-94 A1 + A3): one `TestReport` schema (JSON v1)
//! and the renderers `CI` needs — the human summary, the `JUnit` XML (with
//! the schema-as-code validator that round-trips the counts), the
//! GitHub workflow annotations (the `::error` commands escape exactly
//! per the runner's documented rules), and the Markdown step summary.
//!
//! The GitHub workflow-command escaping (verified against the runner's
//! own `actions/toolkit` `packages/core/src/command.ts`, cited in
//! `fixtures/test/xcresulttool-provenance.md`'s sibling sources): the
//! command DATA escapes `%`→`%25`, `\r`→`%0D`, `\n`→`%0A`; the
//! PROPERTY values additionally escape `:`→`%3A`, `,`→`%2C`. The
//! `%` replacement runs first, so a literal `%0A` in a message becomes
//! `%250A` (the order is the documented one, not URL encoding).
//!
//! The `JUnit` render is the de-facto `CI` schema: one `testsuites` root,
//! one `testsuite` per suite with the `tests`/`failures`/`errors`/
//! `skipped`/`time` attributes, one `testcase` per case with
//! `<failure message type>` or `<skipped message>` children. The
//! validator ([`TestReport::validate_junit`]) checks the document against that
//! contract element by element and returns the counts it read — the
//! A1 round-trip pins render → validate → counts equal the source.
//!
//! XML and workflow-command text render through `std::fmt::Write`
//! deterministically (no wall-clock field anywhere: the `JUnit`
//! `timestamp` attribute is omitted, not zero-faked).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{TestError, TestResult};
use crate::run::{TestCaseOutcome, TestOutcome, TestRunReport};

/// One case's failure record (the message and, when the runner gave
/// one, the `file:line` location).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailureRecord {
    /// The failure message (the runner's own text).
    pub message: String,
    /// The `file:line` location when the runner reported one.
    pub location: Option<String>,
}

/// One test case in a report: its suite, name, outcome, duration and
/// failure detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCaseRecord {
    /// The suite the case belongs to (the xctest identifier's
    /// `Module.Class` part; the swift-testing suite name).
    pub suite: String,
    /// The case name (the method or the test function).
    pub name: String,
    /// The outcome.
    pub outcome: TestOutcome,
    /// The reported duration, milliseconds.
    pub dur_ms: u64,
    /// The failure detail (failed cases only).
    pub failure: Option<FailureRecord>,
}

/// The report of one test run: the cases and the run title. The JSON
/// schema (`hbr-test.report-v1`) is additive and versioned: new
/// optional fields may join, existing field names never change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestReport {
    /// The run title (the lane's label).
    pub title: String,
    /// The cases, in run order.
    pub cases: Vec<TestCaseRecord>,
}

impl TestReport {
    /// Builds the report from the run lane's parsed outcome list (the
    /// xctest identifiers split into suite/name at the last dot of the
    /// `-[Module.Class method]` shape).
    #[must_use]
    pub fn from_run_report(title: &str, report: &TestRunReport) -> Self {
        let cases = report
            .cases
            .iter()
            .map(|case: &TestCaseOutcome| {
                let (suite, name) = split_identifier(&case.identifier);
                TestCaseRecord {
                    suite,
                    name,
                    outcome: case.outcome,
                    dur_ms: case.dur_ms,
                    failure: case.failure.as_ref().map(|failure| FailureRecord {
                        message: failure.message.clone(),
                        location: Some(failure.location.clone()),
                    }),
                }
            })
            .collect();
        Self {
            title: title.to_owned(),
            cases,
        }
    }

    /// The total case count.
    #[must_use]
    pub fn total(&self) -> usize {
        self.cases.len()
    }

    /// The passed count.
    #[must_use]
    pub fn passed(&self) -> usize {
        self.count_outcome(TestOutcome::Passed)
    }

    /// The failed count.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.count_outcome(TestOutcome::Failed)
    }

    /// The skipped count.
    #[must_use]
    pub fn skipped(&self) -> usize {
        self.count_outcome(TestOutcome::Skipped)
    }

    /// The whole run's duration (the cases' sum).
    #[must_use]
    pub fn total_time_ms(&self) -> u64 {
        self.cases.iter().map(|case| case.dur_ms).sum()
    }

    fn count_outcome(&self, outcome: TestOutcome) -> usize {
        self.cases
            .iter()
            .filter(|case| case.outcome == outcome)
            .count()
    }

    /// Renders the report JSON (`hbr-test.report-v1`; sorted keys, no
    /// wall-clock).
    ///
    /// # Errors
    ///
    /// [`TestError::ReportUnreadable`] when the model does not
    /// serialize (never in practice — the schema is total).
    pub fn render_json(&self) -> TestResult<String> {
        let cases: Vec<serde_json::Value> = self
            .cases
            .iter()
            .map(|case| {
                serde_json::json!({
                    "suite": case.suite,
                    "name": case.name,
                    "outcome": outcome_field(case.outcome),
                    "dur_ms": case.dur_ms,
                    "failure": case.failure.as_ref().map(|failure| {
                        serde_json::json!({
                            "message": failure.message,
                            "location": failure.location,
                        })
                    }),
                })
            })
            .collect();
        let rendered = serde_json::json!({
            "type": "hbr-test.report-v1",
            "title": self.title,
            "cases": cases,
            "totals": {
                "total": self.total(),
                "passed": self.passed(),
                "failed": self.failed(),
                "skipped": self.skipped(),
                "time_ms": self.total_time_ms(),
            },
        });
        serde_json::to_string(&rendered).map_err(|error| TestError::ReportUnreadable {
            detail: format!("the report does not serialize: {error}"),
        })
    }

    /// Reads a report JSON back (`hbr-test.report-v1`).
    ///
    /// # Errors
    ///
    /// [`TestError::ReportUnreadable`] when the bytes are not JSON or
    /// a case lacks its mandatory fields.
    pub fn read_report_json(json: &str) -> TestResult<Self> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|error| TestError::ReportUnreadable {
                detail: format!("not JSON: {error}"),
            })?;
        if value.get("type").and_then(serde_json::Value::as_str) != Some("hbr-test.report-v1") {
            return Err(TestError::ReportUnreadable {
                detail: "the report's type field does not name hbr-test.report-v1".to_owned(),
            });
        }
        let title = value
            .get("title")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| TestError::ReportUnreadable {
                detail: "the report carries no title".to_owned(),
            })?
            .to_owned();
        let cases_value = value
            .get("cases")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| TestError::ReportUnreadable {
                detail: "the report carries no cases array".to_owned(),
            })?;
        let mut cases = Vec::with_capacity(cases_value.len());
        for case in cases_value {
            let outcome_value = case
                .get("outcome")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| TestError::ReportUnreadable {
                    detail: "a case carries no outcome".to_owned(),
                })?;
            let outcome = match outcome_value {
                "passed" => TestOutcome::Passed,
                "failed" => TestOutcome::Failed,
                "skipped" => TestOutcome::Skipped,
                other => {
                    return Err(TestError::ReportUnreadable {
                        detail: format!("a case outcome is outside the schema: {other}"),
                    });
                }
            };
            cases.push(TestCaseRecord {
                suite: case
                    .get("suite")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| TestError::ReportUnreadable {
                        detail: "a case carries no suite".to_owned(),
                    })?
                    .to_owned(),
                name: case
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| TestError::ReportUnreadable {
                        detail: "a case carries no name".to_owned(),
                    })?
                    .to_owned(),
                outcome,
                dur_ms: case
                    .get("dur_ms")
                    .and_then(serde_json::Value::as_u64)
                    .ok_or_else(|| TestError::ReportUnreadable {
                        detail: "a case carries no dur_ms".to_owned(),
                    })?,
                failure: case.get("failure").and_then(|failure| {
                    let message = failure.get("message")?.as_str()?.to_owned();
                    Some(FailureRecord {
                        message,
                        location: failure
                            .get("location")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned),
                    })
                }),
            });
        }
        Ok(Self { title, cases })
    }

    /// Renders the `JUnit` XML document (the `CI`'s de-facto schema): one
    /// `testsuites` root with the run's totals, one `testsuite` per
    /// suite (sorted, deterministic), one `testcase` per case with the
    /// failure or skip child. XML-escapes the attribute values and the
    /// failure text (`&`, `<`, `>`, `"`, `'`).
    #[must_use]
    pub fn render_junit(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        let _ = writeln!(
            out,
            "<testsuites name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"0\" skipped=\"{}\" time=\"{}\">",
            xml_attr(&self.title),
            self.total(),
            self.failed(),
            self.skipped(),
            seconds(self.total_time_ms())
        );
        let suites = self.suites();
        for (suite, cases) in &suites {
            let failed = cases
                .iter()
                .filter(|case| case.outcome == TestOutcome::Failed)
                .count();
            let skipped = cases
                .iter()
                .filter(|case| case.outcome == TestOutcome::Skipped)
                .count();
            let time: u64 = cases.iter().map(|case| case.dur_ms).sum();
            let _ = writeln!(
                out,
                "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"0\" skipped=\"{}\" time=\"{}\">",
                xml_attr(suite),
                cases.len(),
                failed,
                skipped,
                seconds(time)
            );
            for case in cases {
                let _ = writeln!(
                    out,
                    "    <testcase name=\"{}\" classname=\"{}\" time=\"{}\">",
                    xml_attr(&case.name),
                    xml_attr(&case.suite),
                    seconds(case.dur_ms)
                );
                match (&case.outcome, &case.failure) {
                    (TestOutcome::Failed, Some(failure)) => {
                        let _ = writeln!(
                            out,
                            "      <failure message=\"{}\" type=\"assertion\">{}</failure>",
                            xml_attr(&failure.message),
                            xml_text(&failure.message)
                        );
                    }
                    (TestOutcome::Skipped, _) => {
                        let _ = writeln!(
                            out,
                            "      <skipped message=\"{}\" />",
                            xml_attr(&case.name)
                        );
                    }
                    _ => {}
                }
                let _ = writeln!(out, "    </testcase>");
            }
            let _ = writeln!(out, "  </testsuite>");
        }
        let _ = writeln!(out, "</testsuites>");
        out
    }

    /// Validates a `JUnit` document against the `CI` schema (the
    /// element/attribute contract [`TestReport::render_junit`]
    /// targets) and returns the counts the document carries: the
    /// suite-level `tests`/`failures`/`skipped` attributes must equal
    /// the case elements they claim to count.
    ///
    /// # Errors
    ///
    /// [`TestError::ReportUnreadable`] when the document is not the
    /// `JUnit` shape (a missing root, a counts attribute absent, or a
    /// count that disagrees with the elements below it).
    pub fn validate_junit(document: &str) -> TestResult<JunitCounts> {
        let document = document.trim();
        let root = document
            .strip_prefix("<?xml version=\"1.0\" encoding=\"UTF-8\"?>")
            .map(str::trim_start)
            .ok_or_else(|| TestError::ReportUnreadable {
                detail: "the document carries no XML declaration".to_owned(),
            })?;
        let root = root
            .strip_prefix("<testsuites ")
            .and_then(|rest| rest.strip_suffix("</testsuites>"))
            .ok_or_else(|| TestError::ReportUnreadable {
                detail: "the root element is not testsuites".to_owned(),
            })?;
        let open_end = root.find('>').ok_or_else(|| TestError::ReportUnreadable {
            detail: "the testsuites element does not close".to_owned(),
        })?;
        let root_attrs = attrs(&root[..open_end]);
        let root = &root[open_end + 1..];
        let mut counts = JunitCounts {
            tests: attr_usize(&root_attrs, "tests")?,
            failures: attr_usize(&root_attrs, "failures")?,
            skipped: attr_usize(&root_attrs, "skipped")?,
            suites: 0,
        };
        // One testsuite per declared count; the suite elements' own
        // counts must agree with their case children.
        let mut suites = 0usize;
        let mut case_total = 0usize;
        let mut failure_total = 0usize;
        let mut skip_total = 0usize;
        let mut rest = root;
        while let Some(start) = rest.find("  <testsuite ") {
            let body = &rest[start..];
            let open_end = body.find('>').ok_or_else(|| TestError::ReportUnreadable {
                detail: "a testsuite element does not close its open tag".to_owned(),
            })?;
            let suite_attrs = attrs(&body["  <testsuite ".len()..open_end]);
            let cases_expected = attr_usize(&suite_attrs, "tests")?;
            let failures_expected = attr_usize(&suite_attrs, "failures")?;
            let skipped_expected = attr_usize(&suite_attrs, "skipped")?;
            let after_open = &body[open_end + 1..];
            let close =
                after_open
                    .find("  </testsuite>")
                    .ok_or_else(|| TestError::ReportUnreadable {
                        detail: "a testsuite element does not close".to_owned(),
                    })?;
            let inner = &after_open[..close];
            let cases = inner.matches("    <testcase ").count();
            let failures = inner.matches("<failure ").count();
            let skips = inner.matches("<skipped ").count();
            if cases != cases_expected {
                return Err(TestError::ReportUnreadable {
                    detail: format!(
                        "a testsuite declares tests={cases_expected} but carries {cases} testcase elements"
                    ),
                });
            }
            if failures != failures_expected {
                return Err(TestError::ReportUnreadable {
                    detail: format!(
                        "a testsuite declares failures={failures_expected} but carries {failures} failure elements"
                    ),
                });
            }
            if skips != skipped_expected {
                return Err(TestError::ReportUnreadable {
                    detail: format!(
                        "a testsuite declares skipped={skipped_expected} but carries {skips} skipped elements"
                    ),
                });
            }
            case_total += cases;
            failure_total += failures;
            skip_total += skips;
            suites += 1;
            rest = &after_open[close + "  </testsuite>".len()..];
        }
        if suites == 0 {
            return Err(TestError::ReportUnreadable {
                detail: "the document carries no testsuite element".to_owned(),
            });
        }
        if case_total != counts.tests
            || failure_total != counts.failures
            || skip_total != counts.skipped
        {
            return Err(TestError::ReportUnreadable {
                detail: format!(
                    "the root counts (tests={}, failures={}, skipped={}) disagree with the suites \
                     (tests={case_total}, failures={failure_total}, skipped={skip_total})",
                    counts.tests, counts.failures, counts.skipped
                ),
            });
        }
        counts.suites = suites;
        Ok(counts)
    }

    /// The cases grouped per suite, sorted by suite name (the `JUnit`
    /// render's deterministic order).
    #[must_use]
    pub fn suites(&self) -> Vec<(String, Vec<&TestCaseRecord>)> {
        let mut grouped: BTreeMap<String, Vec<&TestCaseRecord>> = BTreeMap::new();
        for case in &self.cases {
            grouped.entry(case.suite.clone()).or_default().push(case);
        }
        grouped.into_iter().collect()
    }

    /// Renders the GitHub workflow annotations: one `::error` command
    /// per failed case, the file/line properties from the failure's
    /// location when the runner gave one, the message as the command
    /// data. Every property value escapes per the runner's
    /// `escapeProperty` (data rules plus `:` and `,`), the message per
    /// `escapeData` — the exact documented sequences.
    #[must_use]
    pub fn render_annotations(&self) -> String {
        let mut out = String::new();
        for case in &self.cases {
            let Some(failure) = &case.failure else {
                continue;
            };
            let _ = writeln!(
                out,
                "::error {}::{}",
                annotation_properties(&case.suite, &case.name, failure.location.as_deref()),
                escape_data(&failure.message)
            );
        }
        out
    }

    /// Renders the Markdown step summary: the counts heading, the
    /// suite table and the failed cases with their locations.
    #[must_use]
    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "## {}", self.title);
        let _ = writeln!(
            out,
            "\n{} cases: {} passed, {} failed, {} skipped in {} ms.",
            self.total(),
            self.passed(),
            self.failed(),
            self.skipped(),
            self.total_time_ms()
        );
        let _ = writeln!(out, "\n| Suite | Cases | Failed |\n| --- | --- | --- |");
        for (suite, cases) in self.suites() {
            let failed = cases
                .iter()
                .filter(|case| case.outcome == TestOutcome::Failed)
                .count();
            let _ = writeln!(out, "| {suite} | {} | {failed} |", cases.len());
        }
        let failures: Vec<&TestCaseRecord> = self
            .cases
            .iter()
            .filter(|case| case.outcome == TestOutcome::Failed)
            .collect();
        if !failures.is_empty() {
            let _ = writeln!(out, "\n### Failures\n");
            for case in failures {
                let Some(failure) = &case.failure else {
                    continue;
                };
                match &failure.location {
                    Some(location) => {
                        let _ =
                            writeln!(out, "- `{}` — {} ({location})", case.name, failure.message);
                    }
                    None => {
                        let _ = writeln!(out, "- `{}` — {}", case.name, failure.message);
                    }
                }
            }
        }
        out
    }
}

/// The counts a `JUnit` document declares (the validator's return).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JunitCounts {
    /// The declared `tests` total.
    pub tests: usize,
    /// The declared `failures` total.
    pub failures: usize,
    /// The declared `skipped` total.
    pub skipped: usize,
    /// The suites the document carries (filled by the validator).
    pub suites: usize,
}

/// Splits one xctest identifier (`-[Module.Class method]`) into the
/// suite and the case name; identifiers without the bracket shape
/// pass through whole as the name with an empty suite (the
/// swift-testing identifiers ride their own suite names upstream).
fn split_identifier(identifier: &str) -> (String, String) {
    let inner = identifier
        .strip_prefix("-[")
        .and_then(|rest| rest.strip_suffix(']'));
    match inner {
        Some(body) => match body.rsplit_once(' ') {
            Some((suite, name)) => (suite.to_owned(), name.to_owned()),
            None => (String::new(), body.to_owned()),
        },
        None => (String::new(), identifier.to_owned()),
    }
}

fn outcome_field(outcome: TestOutcome) -> &'static str {
    match outcome {
        TestOutcome::Passed => "passed",
        TestOutcome::Failed => "failed",
        TestOutcome::Skipped => "skipped",
    }
}

/// The milliseconds as the `JUnit` `time` attribute's seconds (three
/// fixed decimals).
fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// XML-escapes one attribute value.
fn xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// XML-escapes one element's text.
fn xml_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The `escapeProperty` sequence (the data rules plus `:` and `,`) —
/// the documented runner order: `%` first, then `\r`, `\n`, `:`, `,`.
fn escape_property(value: &str) -> String {
    escape_data(value).replace(':', "%3A").replace(',', "%2C")
}

/// The `escapeData` sequence: `%`→`%25`, `\r`→`%0D`, `\n`→`%0A`, in
/// the documented order.
fn escape_data(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// The annotation's property list: the case identity always rides
/// `title`; a `file:line` location splits into `file=`/`line=`.
fn annotation_properties(suite: &str, name: &str, location: Option<&str>) -> String {
    let mut properties = vec![format!(
        "title={}",
        escape_property(&format!("{suite} {name}"))
    )];
    if let Some(location) = location {
        if let Some((file, line)) = location.rsplit_once(':') {
            if line.chars().all(|c| c.is_ascii_digit()) && !line.is_empty() {
                properties.push(format!("file={}", escape_property(file)));
                properties.push(format!("line={line}"));
            } else {
                properties.push(format!("file={}", escape_property(location)));
            }
        } else {
            properties.push(format!("file={}", escape_property(location)));
        }
    }
    properties.join(",")
}

/// Parses the `name="v" name="v"` attribute list of one open tag.
fn attrs(tag: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pair in tag.split("\" ") {
        let mut halves = pair.splitn(2, "=\"");
        let name = match halves.next() {
            Some(name) => name.trim(),
            None => continue,
        };
        let Some(value) = halves.next() else {
            continue;
        };
        let value = value.strip_suffix('"').unwrap_or(value);
        if !name.is_empty() {
            out.insert(name.to_owned(), value.to_owned());
        }
    }
    out
}

fn attr_usize(attrs: &BTreeMap<String, String>, name: &str) -> TestResult<usize> {
    let value = attrs.get(name).ok_or_else(|| TestError::ReportUnreadable {
        detail: format!("a JUnit element carries no {name} attribute"),
    })?;
    value.parse().map_err(|_| TestError::ReportUnreadable {
        detail: format!("the JUnit {name} attribute is not a number: {value}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TestReport {
        TestReport {
            title: "Unit tests".to_owned(),
            cases: vec![
                TestCaseRecord {
                    suite: "MathTests".to_owned(),
                    name: "testAdd()".to_owned(),
                    outcome: TestOutcome::Passed,
                    dur_ms: 120,
                    failure: None,
                },
                TestCaseRecord {
                    suite: "MathTests".to_owned(),
                    name: "testDiv()".to_owned(),
                    outcome: TestOutcome::Failed,
                    dur_ms: 45,
                    failure: Some(FailureRecord {
                        message: "Expectation failed: \"a\" == \"b\"".to_owned(),
                        location: Some("MathTests.swift:29".to_owned()),
                    }),
                },
                TestCaseRecord {
                    suite: "IOTests".to_owned(),
                    name: "testFile()".to_owned(),
                    outcome: TestOutcome::Skipped,
                    dur_ms: 1,
                    failure: None,
                },
            ],
        }
    }

    #[test]
    fn junit_render_and_read_back_agree() {
        let report = sample();
        let junit = report.render_junit();
        let counts = TestReport::validate_junit(&junit).expect("the render validates");
        assert_eq!(
            counts,
            JunitCounts {
                tests: 3,
                failures: 1,
                skipped: 1,
                suites: 2,
            }
        );
    }

    #[test]
    fn escaping_follows_the_documented_sequences() {
        assert_eq!(escape_data("50% of\nlines"), "50%25 of%0Alines");
        assert_eq!(escape_data("a%0Ab"), "a%250Ab", "% escapes first");
        assert_eq!(escape_property("a,b:c"), "a%2Cb%3Ac");
        assert_eq!(escape_property("a\r\nb"), "a%0D%0Ab");
    }

    #[test]
    fn annotation_properties_split_the_location() {
        let properties = annotation_properties("FooTests", "fooTest()", Some("FooTests.swift:29"));
        assert_eq!(
            properties,
            "title=FooTests fooTest(),file=FooTests.swift,line=29"
        );
    }

    #[test]
    fn xml_escaping_covers_the_five_entities() {
        assert_eq!(xml_attr("a<b>&\"'"), "a&lt;b&gt;&amp;&quot;&apos;");
    }
}
