//! The `.xcresult` compatibility reader (HM-94 A4 + the scope's read
//! subset): the modern `xcresulttool get test-results summary --path
//! <bundle> --compact` JSON parses into the counts and the failure
//! list — the pass/fail counts are the source's own, which is the pin.
//!
//! The reader is version-gated per the risk table ("xcresulttool
//! interface changed in Xcode 16"): the summary must carry the
//! bundled schema's every mandatory key (`title`,
//! `environmentDescription`, `topInsights`, `result`, `totalTestCount`,
//! `passedTests`, `failedTests`, `skippedTests`, `expectedFailures`,
//! `statistics`, `devicesAndConfigurations`, `testFailures`) — a
//! summary missing one is a shape this reader does not gate, and it
//! refuses typed rather than guessing. The recorded fixture (and its
//! field-by-field sources) live at
//! `fixtures/test/xcresulttool-summary.json` +
//! `fixtures/test/xcresulttool-provenance.md`. No writer: the FENCE
//! ("no xcresult writer") holds — this module reads, never produces.

use crate::error::{TestError, TestResult};

/// The summary input size ceiling: an input past it refuses typed
/// before the JSON parser scans it (HM-118 A2).
const MAX_XCRESULT_BYTES: usize = 16 * 1024 * 1024;

/// The mandatory keys the bundled summary schema requires (the
/// version gate; a summary missing one refuses `HBR-1724`).
pub const SUMMARY_MANDATORY_KEYS: [&str; 12] = [
    "title",
    "environmentDescription",
    "topInsights",
    "result",
    "totalTestCount",
    "passedTests",
    "failedTests",
    "skippedTests",
    "expectedFailures",
    "statistics",
    "devicesAndConfigurations",
    "testFailures",
];

/// One failure entry of the summary's `testFailures` array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XcresultFailure {
    /// The failure text (`failureText` — the runner's own message).
    pub failure_text: String,
    /// The target the failing test belongs to (`targetName`).
    pub target_name: String,
    /// The test name (`testName`).
    pub test_name: String,
    /// The identifier string (`testIdentifierString` — the
    /// non-deprecated spelling).
    pub identifier_string: String,
}

/// The parsed summary: the source's own counts and failure detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XcresultSummary {
    /// The run outcome string (`result`: Passed / Failed / Skipped /
    /// Expected Failure / unknown).
    pub result: String,
    /// The run title (`title`).
    pub title: String,
    /// `totalTestCount`.
    pub total: u64,
    /// `passedTests`.
    pub passed: u64,
    /// `failedTests`.
    pub failed: u64,
    /// `skippedTests`.
    pub skipped: u64,
    /// `expectedFailures`.
    pub expected_failures: u64,
    /// The `testFailures` entries, in the summary's order.
    pub failures: Vec<XcresultFailure>,
}

/// Parses one `xcresulttool get test-results summary` JSON document.
///
/// # Errors
///
/// [`TestError::XcresultSummaryUnreadable`] when the bytes are not
/// JSON, a mandatory key is missing (the version gate) or a count
/// field is not a non-negative integer.
pub fn parse_xcresult_summary(json: &str) -> TestResult<XcresultSummary> {
    if json.len() > MAX_XCRESULT_BYTES {
        return Err(TestError::XcresultSummaryUnreadable {
            detail: format!(
                "the summary is {} bytes over the {MAX_XCRESULT_BYTES}-byte parse limit",
                json.len() - MAX_XCRESULT_BYTES
            ),
        });
    }
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| TestError::XcresultSummaryUnreadable {
            detail: format!("not JSON: {error}"),
        })?;
    for key in SUMMARY_MANDATORY_KEYS {
        if value.get(key).is_none() {
            return Err(TestError::XcresultSummaryUnreadable {
                detail: format!("the summary carries no {key} key (the schema's mandatory set)"),
            });
        }
    }
    let count = |key: &str| -> TestResult<u64> {
        value
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| TestError::XcresultSummaryUnreadable {
                detail: format!("the summary's {key} is not a non-negative integer"),
            })
    };
    let failures_value = value
        .get("testFailures")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| TestError::XcresultSummaryUnreadable {
            detail: "the summary's testFailures is not an array".to_owned(),
        })?;
    let mut failures = Vec::with_capacity(failures_value.len());
    for entry in failures_value {
        let field = |key: &str| -> TestResult<String> {
            entry
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| TestError::XcresultSummaryUnreadable {
                    detail: format!("a testFailures entry carries no {key}"),
                })
        };
        failures.push(XcresultFailure {
            failure_text: field("failureText")?,
            target_name: field("targetName")?,
            test_name: field("testName")?,
            identifier_string: field("testIdentifierString")?,
        });
    }
    Ok(XcresultSummary {
        result: value
            .get("result")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| TestError::XcresultSummaryUnreadable {
                detail: "the summary carries no result string".to_owned(),
            })?
            .to_owned(),
        title: value
            .get("title")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| TestError::XcresultSummaryUnreadable {
                detail: "the summary carries no title".to_owned(),
            })?
            .to_owned(),
        total: count("totalTestCount")?,
        passed: count("passedTests")?,
        failed: count("failedTests")?,
        skipped: count("skippedTests")?,
        expected_failures: count("expectedFailures")?,
        failures,
    })
}
