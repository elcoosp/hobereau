//! The Swift Testing JSON event stream (HM-92 A1): the runner's
//! `--event-stream-output-path` JSON Lines output parses into the events
//! model. The envelope and payload shapes are the normative
//! `Documentation/ABI/JSON.md` BNF (swiftlang/swift-testing) — the
//! `{version, kind, payload}` envelope, the test-manifest records
//! (`kind: "test"`, discovery via list) and the event records
//! (`kind: "event"`, `payload.kind` one of the documented enumeration).
//! The ABI is versioned and the reader gates on it: versions `0`
//! (Swift 6.0, ST-0002) and `6.3`/`6.4`/`6.5` read; an unknown version
//! refuses typed (`HBR-1710`) before any payload is read — the row's
//! risk-table version gate. Unrecognized *event kinds* pass through
//! ignored line-by-line, exactly as the ABI document instructs.
//!
//! The mapped events ride the same model HM-91's results ride: case
//! starts and ends are action events in the `swift-testing` domain
//! (content-derived keys), a failed issue is the registered `HBR-1704`
//! diagnostic carrying the issue's source location, a skip rides the
//! journal's extension mechanism (`test_skipped`, HM-91's precedent), the
//! run boundaries and the cancelled/attachment events ride extensions
//! (lossless), and an unrecognized kind is dropped per the ABI contract.

use std::collections::BTreeMap;

use blake3::Hasher;
use hbr_events::Event;
use serde_json::Value;

use crate::error::{TestError, TestResult};
use crate::run::{TEST_CASE_FAILED_CODE, TEST_SKIPPED_KIND};

/// The event domain the swift-testing case events carry (the action
/// events' `domain` field: `hbr:v1:swift-testing:<blake3>` keys).
pub const SWIFT_TESTING_DOMAIN: &str = "swift-testing";

/// The stream versions the reader accepts (the version gate): `0` is the
/// ST-0002 schema, the semver strings are the ABI document's version
/// history (`6.3` severity/isFailure/cancellation/`filePath`, `6.4`
/// tags/bugs/timeLimit/`iteration`, `6.5` issue metadata). Anything else
/// refuses `HBR-1710`.
pub const SWIFT_TESTING_VERSIONS: &[&str] = &["0", "6.3", "6.4", "6.5"];

/// The extension kind a cancelled case or run rides (the journal's
/// extension mechanism preserves it losslessly).
pub const TEST_CANCELLED_KIND: &str = "test_cancelled";

/// The extension kind a value attachment rides.
pub const TEST_ATTACHMENT_KIND: &str = "test_attachment";

/// The extension kinds the run boundaries ride (`runStarted` /
/// `runEnded` carry their message texts and instants).
pub const TEST_RUN_STARTED_KIND: &str = "test_run_started";
/// The extension kind the run's `runEnded` record rides.
pub const TEST_RUN_ENDED_KIND: &str = "test_run_ended";

/// The issue a `issueRecorded` event carries (the ABI document's `issue`
/// object: `severity`, `isFailure`, `isKnown`, the optional
/// `sourceLocation`; `expression`/`error`/`confirmationMiscount`/
/// `exceededTimeLimit` ride the raw value losslessly — see [`Issue::raw`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// The issue severity (`"error"` in the recorded captures).
    pub severity: Option<String>,
    /// Whether the issue fails the test (only failing issues map to the
    /// `HBR-1704` diagnostic event).
    pub is_failure: bool,
    /// Whether the issue was recorded with `#expect(knownIssue:)`.
    pub is_known: bool,
    /// The location the issue was recorded at, when the event names one.
    pub source_location: Option<SourceLocation>,
    /// The raw issue object as the stream carried it (the fields this
    /// schema version adds — `expression`, `error`, `isKnown` comment
    /// forms, `confirmationMiscount`, `exceededTimeLimit` — stay
    /// recoverable).
    pub raw: Value,
}

/// A source location (`sourceLocation`): the optional `fileID`, the
/// `filePath` (version 6.3+; the version-0 records carry the same value
/// under the `_filePath` coding key, which the reader normalizes here),
/// and the 1-based `line`/`column`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLocation {
    /// The module-qualified file identifier (`#fileID`).
    pub file_id: Option<String>,
    /// The path (`#filePath`).
    pub file_path: Option<String>,
    /// The 1-based line.
    pub line: u32,
    /// The 1-based column.
    pub column: u32,
}

impl SourceLocation {
    /// The `file:line` rendering the diagnostics carry (the file is the
    /// `fileID` when present, else the `filePath`, else the bare
    /// `<unknown>` placeholder — a locationless issue is still reported,
    /// it just names no position).
    #[must_use]
    pub fn position(&self) -> String {
        let file = self
            .file_id
            .as_deref()
            .or(self.file_path.as_deref())
            .unwrap_or("<unknown>");
        format!("{file}:{}", self.line)
    }
}

/// The instant an event occurred at (`instant`): floating-point seconds
/// both from the system-defined epoch (`absolute`) and from 1970
/// (`since1970`). The `since1970` pair across a started/ended event pair
/// yields the case's duration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instant {
    /// Seconds from the system-defined epoch.
    pub absolute: f64,
    /// Seconds from 1970-01-01 00:00:00 UT.
    pub since1970: f64,
}

/// One `{symbol, text}` message of an event (the symbols the ABI
/// document enumerates: `default`, `skip`, `pass`, `passWithKnownIssue`,
/// `fail`, `difference`, `warning`, `details`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamMessage {
    /// The abstract message symbol.
    pub symbol: String,
    /// The human-readable text.
    pub text: String,
}

/// The event kinds the ABI document enumerates. Unrecognized kinds — the
/// document adds kinds in future versions and instructs readers to
/// ignore them line-by-line — parse into [`EventKind::Other`] and the
/// player drops them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// The run started.
    RunStarted,
    /// A test (a case or a suite) started.
    TestStarted,
    /// A parameterized test's case iteration started.
    TestCaseStarted,
    /// An issue was recorded against a test.
    IssueRecorded,
    /// A parameterized test's case iteration ended.
    TestCaseEnded,
    /// A test ended (the outcome-bearing record).
    TestEnded,
    /// A test was skipped.
    TestSkipped,
    /// The run ended.
    RunEnded,
    /// A value was attached to a test.
    ValueAttached,
    /// The run was cancelled.
    TestCancelled,
    /// A case iteration was cancelled.
    TestCaseCancelled,
    /// A kind this schema version does not know (kept so the reader
    /// counts what it ignored).
    Other(String),
}

impl EventKind {
    /// The ABI document's `kind` text for this event.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::RunStarted => "runStarted",
            Self::TestStarted => "testStarted",
            Self::TestCaseStarted => "testCaseStarted",
            Self::IssueRecorded => "issueRecorded",
            Self::TestCaseEnded => "testCaseEnded",
            Self::TestEnded => "testEnded",
            Self::TestSkipped => "testSkipped",
            Self::RunEnded => "runEnded",
            Self::ValueAttached => "valueAttached",
            Self::TestCancelled => "testCancelled",
            Self::TestCaseCancelled => "testCaseCancelled",
            Self::Other(kind) => kind,
        }
    }

    /// Parses the payload's `kind` text.
    #[must_use]
    pub fn parse(kind: &str) -> Self {
        match kind {
            "runStarted" => Self::RunStarted,
            "testStarted" => Self::TestStarted,
            "testCaseStarted" => Self::TestCaseStarted,
            "issueRecorded" => Self::IssueRecorded,
            "testCaseEnded" => Self::TestCaseEnded,
            "testEnded" => Self::TestEnded,
            "testSkipped" => Self::TestSkipped,
            "runEnded" => Self::RunEnded,
            "valueAttached" => Self::ValueAttached,
            "testCancelled" => Self::TestCancelled,
            "testCaseCancelled" => Self::TestCaseCancelled,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// The stream's schema version (the envelope's `version` field): `0` is
/// the ST-0002 schema, the rest are the ABI document's semver versions.
/// `"6.3.0"`-style patch spellings normalize onto their `6.3` schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StreamVersion {
    /// The Swift 6.0 schema (ST-0002).
    V0,
    /// The Swift 6.3 schema.
    V63,
    /// The Swift 6.4 schema.
    V64,
    /// The Swift 6.5 schema.
    V65,
}

impl StreamVersion {
    /// The version text the gate lists ([`SWIFT_TESTING_VERSIONS`]).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V0 => "0",
            Self::V63 => "6.3",
            Self::V64 => "6.4",
            Self::V65 => "6.5",
        }
    }

    /// Parses the envelope's `version` value: a JSON number (`0`) or a
    /// semver string (`"6.3"`, `"6.3.0"`). An unsupported version
    /// refuses [`TestError::StreamVersionUnknown`] — the version gate
    /// fires before any payload is read.
    ///
    /// # Errors
    ///
    /// [`TestError::StreamVersionUnknown`] when the value is not one of
    /// [`SWIFT_TESTING_VERSIONS`] (a future major, a malformed string or
    /// a non-version JSON value).
    pub fn parse(value: &Value) -> TestResult<Self> {
        let text = match value {
            Value::Number(number) => number.to_string(),
            Value::String(text) => text.clone(),
            _ => {
                return Err(TestError::StreamVersionUnknown {
                    detail: format!("the version field is {value}, not a number or string"),
                });
            }
        };
        // A patch spelling ("6.3.0") normalizes onto its minor schema.
        let normalized = match text.split_once('.') {
            Some((major, rest)) if major != "0" => match rest.split_once('.') {
                Some((minor, _patch)) => format!("{major}.{minor}"),
                None => text.clone(),
            },
            _ => text.clone(),
        };
        if !SWIFT_TESTING_VERSIONS.contains(&normalized.as_str()) {
            return Err(TestError::StreamVersionUnknown {
                detail: format!(
                    "the stream names version {text:?}; this reader accepts {}",
                    SWIFT_TESTING_VERSIONS.join(", ")
                ),
            });
        }
        Ok(match normalized.as_str() {
            "0" => Self::V0,
            "6.3" => Self::V63,
            "6.4" => Self::V64,
            _ => Self::V65,
        })
    }
}

/// One test-manifest record (`kind: "test"`): the runner announces every
/// test it collected before the run starts — this is the discovery-via-
/// list reading (`discover_tests`).
#[derive(Clone, Debug, PartialEq)]
pub struct DiscoveredTest {
    /// The opaque test id the events reference (`testID`).
    pub id: String,
    /// The author-supplied display name, when the test has one.
    pub display_name: Option<String>,
    /// The function name (`name`).
    pub name: String,
    /// Whether the test is parameterized (its cases ride the
    /// `testCaseStarted`/`testCaseEnded` events).
    pub is_parameterized: bool,
    /// The test kind (`"function"`, `"suite"`, …).
    pub test_kind: String,
    /// Where the test is declared, when the record names it.
    pub source_location: Option<SourceLocation>,
    /// The declared per-test time limit in seconds (version 6.4+ test
    /// records may carry `timeLimit`; the `limit` field is the seconds
    /// value, the rest of the object rides [`DiscoveredTest::raw`]).
    pub time_limit: Option<f64>,
    /// The raw payload (unmapped fields stay recoverable).
    pub raw: Value,
}

/// One event record (`kind: "event"`).
#[derive(Clone, Debug, PartialEq)]
pub struct SwiftTestingEvent {
    /// The event kind.
    pub kind: EventKind,
    /// When the event occurred.
    pub instant: Option<Instant>,
    /// The test the event is about, when it names one.
    pub test_id: Option<String>,
    /// The case-iteration number (`iteration`, version 6.4+).
    pub iteration: Option<u64>,
    /// The event's messages.
    pub messages: Vec<StreamMessage>,
    /// The recorded issue (`issueRecorded` only).
    pub issue: Option<Issue>,
    /// The attachment path (`valueAttached` only).
    pub attachment: Option<String>,
    /// The raw payload (unmapped fields stay recoverable).
    pub raw: Value,
}

/// One stream record: a test manifest or an event.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamRecord {
    /// A `kind: "test"` record (discovery via list).
    Test(DiscoveredTest),
    /// A `kind: "event"` record.
    Event(SwiftTestingEvent),
}

/// Parses one stream line into its record. Blank lines return `None`
/// (JSON Lines writers sometimes trail a newline); a line that does not
/// read as the documented envelope refuses [`TestError::StreamUnreadable`].
///
/// # Errors
///
/// [`TestError::StreamUnreadable`] when the line is not JSON, not an
/// object, missing one of the three envelope keys, or carries an
/// unknown/unsupported version (the version gate) or a malformed
/// payload.
pub fn parse_stream_line(line: &str) -> TestResult<Option<StreamRecord>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|error| TestError::StreamUnreadable {
            detail: format!("the line is not JSON: {error}"),
        })?;
    let map = value
        .as_object()
        .ok_or_else(|| TestError::StreamUnreadable {
            detail: "the line is not a JSON object".to_owned(),
        })?;
    // The version gate runs before the payload is read: an unsupported
    // version refuses here.
    let _version =
        StreamVersion::parse(
            map.get("version")
                .ok_or_else(|| TestError::StreamUnreadable {
                    detail: "the envelope carries no version".to_owned(),
                })?,
        )?;
    let envelope_kind =
        map.get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| TestError::StreamUnreadable {
                detail: "the envelope carries no kind (\"test\" or \"event\")".to_owned(),
            })?;
    let payload = map
        .get("payload")
        .ok_or_else(|| TestError::StreamUnreadable {
            detail: "the envelope carries no payload".to_owned(),
        })?;
    match envelope_kind {
        "test" => Ok(Some(StreamRecord::Test(parse_test_record(payload)?))),
        "event" => Ok(Some(StreamRecord::Event(parse_event_record(payload)?))),
        other => Err(TestError::StreamUnreadable {
            detail: format!("the envelope kind {other:?} is neither \"test\" nor \"event\""),
        }),
    }
}

/// Parses the whole stream (one JSON object per line).
///
/// # Errors
///
/// [`TestError::StreamUnreadable`] on the first unreadable line.
pub fn parse_stream(stream: &str) -> TestResult<Vec<StreamRecord>> {
    let mut records = Vec::new();
    for line in stream.lines() {
        if let Some(record) = parse_stream_line(line)? {
            records.push(record);
        }
    }
    Ok(records)
}

/// The `file:line:column` location object of a payload (`sourceLocation`
/// in test records and issues): `fileID` optional, `filePath` for 6.3+,
/// `_filePath` for the version-0 spelling, plus `line` and `column`.
fn parse_source_location(map: &serde_json::Map<String, Value>) -> TestResult<SourceLocation> {
    let line =
        map.get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| TestError::StreamUnreadable {
                detail: "a sourceLocation carries no line".to_owned(),
            })?;
    let column = map.get("column").and_then(Value::as_u64).unwrap_or(0);
    let file_id = map.get("fileID").and_then(Value::as_str).map(str::to_owned);
    let file_path = map
        .get("filePath")
        .or_else(|| map.get("_filePath"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(SourceLocation {
        file_id,
        file_path,
        line: u32::try_from(line).map_err(|_| TestError::StreamUnreadable {
            detail: format!("the sourceLocation line {line} does not fit u32"),
        })?,
        column: u32::try_from(column).map_err(|_| TestError::StreamUnreadable {
            detail: format!("the sourceLocation column {column} does not fit u32"),
        })?,
    })
}

/// Parses a `kind: "test"` payload (the discovery record).
fn parse_test_record(payload: &Value) -> TestResult<DiscoveredTest> {
    let map = payload
        .as_object()
        .ok_or_else(|| TestError::StreamUnreadable {
            detail: "the test record payload is not an object".to_owned(),
        })?;
    let id = map
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| TestError::StreamUnreadable {
            detail: "the test record carries no id".to_owned(),
        })?;
    let name = map.get("name").and_then(Value::as_str).unwrap_or(id);
    let source_location = match map.get("sourceLocation") {
        Some(Value::Object(location)) => Some(parse_source_location(location)?),
        Some(_) => {
            return Err(TestError::StreamUnreadable {
                detail: "the test record's sourceLocation is not an object".to_owned(),
            });
        }
        None => None,
    };
    // The 6.4+ timeLimit object: `limit` is the seconds value; anything
    // else (or a future shape) degrades to no limit rather than refusing
    // the record — the declared budget is advisory here, the runner owns
    // enforcement.
    let time_limit = map
        .get("timeLimit")
        .and_then(|limit| limit.get("limit"))
        .and_then(Value::as_f64);
    Ok(DiscoveredTest {
        id: id.to_owned(),
        display_name: map
            .get("displayName")
            .and_then(Value::as_str)
            .map(str::to_owned),
        name: name.to_owned(),
        is_parameterized: map
            .get("isParameterized")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        test_kind: map
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("function")
            .to_owned(),
        source_location,
        time_limit,
        raw: payload.clone(),
    })
}

/// Parses a `kind: "event"` payload.
fn parse_event_record(payload: &Value) -> TestResult<SwiftTestingEvent> {
    let map = payload
        .as_object()
        .ok_or_else(|| TestError::StreamUnreadable {
            detail: "the event payload is not an object".to_owned(),
        })?;
    let kind =
        map.get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| TestError::StreamUnreadable {
                detail: "the event payload carries no kind".to_owned(),
            })?;
    let instant = match map.get("instant") {
        Some(Value::Object(instant)) => {
            let absolute = instant.get("absolute").and_then(Value::as_f64);
            let since1970 = instant.get("since1970").and_then(Value::as_f64);
            match (absolute, since1970) {
                (Some(absolute), Some(since1970)) => Some(Instant {
                    absolute,
                    since1970,
                }),
                _ => {
                    return Err(TestError::StreamUnreadable {
                        detail: "the instant carries no absolute/since1970 pair".to_owned(),
                    });
                }
            }
        }
        Some(_) => {
            return Err(TestError::StreamUnreadable {
                detail: "the event's instant is not an object".to_owned(),
            });
        }
        None => None,
    };
    let messages = match map.get("messages") {
        Some(Value::Array(messages)) => {
            let mut parsed = Vec::with_capacity(messages.len());
            for message in messages {
                let Some(message_map) = message.as_object() else {
                    return Err(TestError::StreamUnreadable {
                        detail: "a message is not an object".to_owned(),
                    });
                };
                parsed.push(StreamMessage {
                    symbol: message_map
                        .get("symbol")
                        .and_then(Value::as_str)
                        .unwrap_or("default")
                        .to_owned(),
                    text: message_map
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                });
            }
            parsed
        }
        Some(_) => {
            return Err(TestError::StreamUnreadable {
                detail: "the event's messages are not an array".to_owned(),
            });
        }
        None => Vec::new(),
    };
    let issue = match map.get("issue") {
        Some(Value::Object(issue)) => Some(Issue {
            severity: issue
                .get("severity")
                .and_then(Value::as_str)
                .map(str::to_owned),
            is_failure: issue
                .get("isFailure")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            is_known: issue
                .get("isKnown")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            source_location: match issue.get("sourceLocation") {
                Some(Value::Object(location)) => Some(parse_source_location(location)?),
                _ => None,
            },
            raw: Value::Object(issue.clone()),
        }),
        Some(_) => {
            return Err(TestError::StreamUnreadable {
                detail: "the event's issue is not an object".to_owned(),
            });
        }
        None => None,
    };
    Ok(SwiftTestingEvent {
        kind: EventKind::parse(kind),
        instant,
        test_id: map.get("testID").and_then(Value::as_str).map(str::to_owned),
        iteration: map.get("iteration").and_then(Value::as_u64),
        messages,
        issue,
        attachment: map
            .get("attachment")
            .and_then(|attachment| attachment.get("path"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        raw: payload.clone(),
    })
}

/// The discovery reading (`discovery via list`): the `kind: "test"`
/// manifest records the runner writes before the run, in stream order.
#[must_use]
pub fn discover_tests(records: &[StreamRecord]) -> Vec<DiscoveredTest> {
    records
        .iter()
        .filter_map(|record| match record {
            StreamRecord::Test(test) => Some(test.clone()),
            StreamRecord::Event(_) => None,
        })
        .collect()
}

/// The content-derived action key of one swift-testing case
/// (`hbr:v1:swift-testing:<blake3-hex>` over the test id — the same
/// keying rule HM-91's `test_case_key` applies to the xctest domain).
#[must_use]
pub fn swift_test_key(test_id: &str) -> String {
    let mut hasher = Hasher::new();
    hasher.update(test_id.as_bytes());
    format!(
        "hbr:v1:{SWIFT_TESTING_DOMAIN}:{}",
        hasher.finalize().to_hex()
    )
}

/// The duration an event's messages carry (`Test … passed after 0.01
/// seconds.`): the documented "after `<seconds>` seconds" span, rendered
/// to whole milliseconds by the textual round-trip (no float casts, the
/// parse fails closed to `None`).
#[must_use]
pub fn duration_from_messages(messages: &[StreamMessage]) -> Option<u64> {
    let text = messages
        .iter()
        .map(|message| message.text.as_str())
        .find_map(|text| {
            let start = text.find("after ")? + "after ".len();
            let rest = &text[start..];
            let end = rest.find(" seconds")?;
            Some(&rest[..end])
        })?;
    format!("{:.0}", text.parse::<f64>().ok()? * 1000.0)
        .parse()
        .ok()
}

/// The events one ordered record stream reports through the events model
/// (HM-92 A1). The fold is stateful in exactly one way: a case's
/// `testEnded`/`testCaseEnded` duration is the `since1970` delta against
/// its started event, falling back to the "after N seconds" message text
/// when no start was seen (a crashed run's tail — the recorded crash
/// capture ends on `testStarted`, which is the documented behavior, not
/// a reader bug).
#[must_use]
pub fn events_from_stream(records: &[StreamRecord]) -> Vec<Event> {
    let mut player = StreamPlayer::default();
    player.play(records);
    player.events
}

/// The stateful stream player: feeds records in stream order, appends
/// the mapped events. Use it directly when the stream arrives live over
/// a pipe; [`events_from_stream`] is the whole-stream convenience.
#[derive(Debug, Default)]
pub struct StreamPlayer {
    /// The mapped events, in stream order.
    pub events: Vec<Event>,
    /// The `since1970` instant each started test carries (the duration
    /// pairing state; `BTreeMap` — never hash-map iteration order).
    started: BTreeMap<String, f64>,
    /// The failure issues recorded per test since its start (the
    /// diagnostic rides at issue time; this set only records that one
    /// fired so a suite-level repeat of the id does not double-report).
    failed: Vec<String>,
}

impl StreamPlayer {
    /// Feeds the records in order, appending mapped events.
    pub fn play(&mut self, records: &[StreamRecord]) {
        for record in records {
            let StreamRecord::Event(event) = record else {
                continue;
            };
            self.play_event(event);
        }
    }

    /// Feeds one event record.
    pub fn play_event(&mut self, event: &SwiftTestingEvent) {
        let Some(test_id) = event.test_id.clone() else {
            self.play_run_event(event);
            return;
        };
        match event.kind {
            EventKind::TestStarted | EventKind::TestCaseStarted => {
                if let Some(instant) = event.instant {
                    self.started.insert(test_id.clone(), instant.since1970);
                }
                self.push_action_start(&test_id);
            }
            EventKind::TestEnded | EventKind::TestCaseEnded => {
                let dur_ms = self.case_duration(&test_id, event);
                self.started.remove(&test_id);
                self.push_action_end(&test_id, dur_ms);
            }
            EventKind::IssueRecorded => {
                if event.issue.as_ref().is_some_and(|issue| issue.is_failure) {
                    self.failed.push(test_id.clone());
                    self.push_failure_diagnostic(&test_id, event);
                }
            }
            EventKind::TestSkipped => {
                self.push_extension(TEST_SKIPPED_KIND, &test_id, event);
            }
            EventKind::TestCancelled | EventKind::TestCaseCancelled => {
                self.push_extension(TEST_CANCELLED_KIND, &test_id, event);
            }
            EventKind::ValueAttached => {
                self.push_extension(TEST_ATTACHMENT_KIND, &test_id, event);
            }
            // runStarted/runEnded carry no testID and unrecognized kinds
            // drop per the ABI contract (handled in play_run_event /
            // here).
            _ => self.play_run_event(event),
        }
    }

    /// The run-level events (`runStarted`/`runEnded`, no `testID`) ride
    /// the extension mechanism with their message texts; unrecognized
    /// kinds drop per the ABI contract.
    fn play_run_event(&mut self, event: &SwiftTestingEvent) {
        match event.kind {
            EventKind::RunStarted => {
                self.push_run_extension(TEST_RUN_STARTED_KIND, event);
            }
            EventKind::RunEnded => {
                self.push_run_extension(TEST_RUN_ENDED_KIND, event);
            }
            _ => {}
        }
    }

    /// The case duration: the `since1970` delta against the started
    /// instant when one was seen, else the message text's documented
    /// "after N seconds" span, else `0` (the crashed-run tail).
    fn case_duration(&self, test_id: &str, event: &SwiftTestingEvent) -> u64 {
        if let (Some(started), Some(ended)) = (
            self.started.get(test_id).copied(),
            event.instant.map(|instant| instant.since1970),
        ) {
            let delta = (ended - started).max(0.0);
            return format!("{:.0}", delta * 1000.0).parse().unwrap_or(0);
        }
        duration_from_messages(&event.messages).unwrap_or(0)
    }

    fn push_action_start(&mut self, test_id: &str) {
        let key = swift_test_key(test_id);
        self.events.push(Event::ActionStart {
            action_id: test_id.to_owned(),
            domain: SWIFT_TESTING_DOMAIN.to_owned(),
            key,
            deps: Vec::new(),
        });
    }

    fn push_action_end(&mut self, test_id: &str, dur_ms: u64) {
        let key = swift_test_key(test_id);
        self.events.push(Event::ActionEnd {
            action_id: test_id.to_owned(),
            domain: SWIFT_TESTING_DOMAIN.to_owned(),
            key,
            dur_ms,
        });
    }

    /// The failing issue's `HBR-1704` diagnostic (the failure location is
    /// the issue's source location, the message the stream's fail text).
    fn push_failure_diagnostic(&mut self, test_id: &str, event: &SwiftTestingEvent) {
        let Some(issue) = &event.issue else {
            return;
        };
        let location = issue
            .source_location
            .as_ref()
            .map_or_else(|| "<unknown>".to_owned(), SourceLocation::position);
        let message = event.messages.first().map_or_else(
            || "the test case failed".to_owned(),
            |message| message.text.clone(),
        );
        self.events.push(Event::Diagnostic {
            action_id: test_id.to_owned(),
            code: TEST_CASE_FAILED_CODE.to_owned(),
            message: format!("the test case failed: {test_id} at {location}: {message}"),
        });
    }

    fn push_extension(&mut self, kind: &str, test_id: &str, event: &SwiftTestingEvent) {
        let mut fields = BTreeMap::new();
        fields.insert("action_id".to_owned(), Value::String(test_id.to_owned()));
        if let Some(iteration) = event.iteration {
            fields.insert("iteration".to_owned(), Value::from(iteration));
        }
        if let Some(attachment) = &event.attachment {
            fields.insert("path".to_owned(), Value::String(attachment.clone()));
        }
        if let Some(message) = event.messages.first() {
            fields.insert("message".to_owned(), Value::String(message.text.clone()));
        }
        self.events.push(Event::Extension {
            kind: kind.to_owned(),
            fields,
        });
    }

    fn push_run_extension(&mut self, kind: &str, event: &SwiftTestingEvent) {
        let mut fields = BTreeMap::new();
        if let Some(instant) = event.instant {
            fields.insert("since1970".to_owned(), Value::from(instant.since1970));
        }
        if let Some(message) = event.messages.first() {
            fields.insert("message".to_owned(), Value::String(message.text.clone()));
        }
        self.events.push(Event::Extension {
            kind: kind.to_owned(),
            fields,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded stream (see `fixtures/test/provenance.md`).
    const RECORDED: &str = include_str!("../../../fixtures/test/swift-testing-stream.jsonl");

    #[test]
    fn every_recorded_line_parses() {
        let records = parse_stream(RECORDED).expect("the recorded stream reads");
        assert_eq!(records.len(), 17, "the recorded line count");
        assert_eq!(discover_tests(&records).len(), 4, "the manifest records");
    }

    #[test]
    fn unknown_version_refuses_typed() {
        let line = r#"{"version": "7.0", "kind": "event", "payload": {"kind": "runStarted"}}"#;
        let error = parse_stream_line(line).expect_err("a future version refuses");
        assert!(
            matches!(error, TestError::StreamVersionUnknown { .. }),
            "the refusal is the version gate: {error}"
        );
        assert_eq!(error.diagnostic().code().raw(), 1710);
    }

    #[test]
    fn malformed_line_refuses_typed() {
        let error = parse_stream_line("not json").expect_err("a non-JSON line refuses");
        assert!(matches!(error, TestError::StreamUnreadable { .. }));
        assert_eq!(error.diagnostic().code().raw(), 1711);
    }

    #[test]
    fn duration_comes_from_the_message_text() {
        let records = parse_stream(RECORDED).expect("the recorded stream reads");
        let events = events_from_stream(&records);
        let passed = events
            .iter()
            .find(|event| matches!(event, Event::ActionEnd { action_id, .. } if action_id.contains("totalWithTax")))
            .expect("the passed case ends");
        let Event::ActionEnd { dur_ms, .. } = passed else {
            unreachable!("matched above");
        };
        assert_eq!(*dur_ms, 10, "the 0.01 seconds message renders 10 ms");
    }
}
