//! The `os_log` stream reader (HM-88 A2): the JSON lines the
//! `log stream --style json` tool emits (the console output the
//! `simctl launch --console-pty` capture carries) parse into typed
//! [`LogEvent`]s — timestamp, process, pid, the typed level
//! (`messageType`), category, trace id and the message — and render
//! deterministically back to the golden NDJSON.
//!
//! Plan pin, quoted verbatim from `milestones/HM-88.md`:
//!
//! > **A2** "run installs, launches and streams logs; log lines parse
//! > into structured events (golden from recorded os_log JSON)."

use serde_json::Value;

use crate::error::{DeviceError, DeviceResult};

/// The typed log level (the documented `messageType` values of the
/// `os_log` JSON style).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    /// `default`: the default log level.
    Default,
    /// `debug`: debug output.
    Debug,
    /// `info`: informational output.
    Info,
    /// `error`: error output.
    Error,
    /// `fault`: fault output (the level the tool treats as highest).
    Fault,
}

impl LogLevel {
    /// Maps a documented wire level to its typed outcome; `None` for
    /// undocumented strings (the parse layer refuses them with the
    /// typed diagnostic).
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "default" => Some(Self::Default),
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            "error" => Some(Self::Error),
            "fault" => Some(Self::Fault),
            _ => None,
        }
    }

    /// The wire text of the level.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Error => "error",
            Self::Fault => "fault",
        }
    }
}

/// One structured log event (the parsed `log stream --style json`
/// line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEvent {
    /// The event timestamp (`timestamp`, the tool's formatted instant).
    pub timestamp: String,
    /// The emitting process (`sender`; the short name the log carries).
    pub process: String,
    /// The emitting process id (`pid`).
    pub pid: u32,
    /// The typed level (`messageType`).
    pub level: LogLevel,
    /// The log category (`category`, `default` when the tool omits it).
    pub category: String,
    /// The trace id (`traceID`).
    pub trace_id: u64,
    /// The message text (`eventMessage` — the already-formatted line).
    pub message: String,
}

/// Parses one JSON log line into the typed event.
///
/// # Errors
///
/// [`DeviceError::StreamUnreadable`] when the line is unparseable JSON
/// or misses the timestamp, pid, sender or message the event carries.
pub fn parse_log_line(line: &str) -> DeviceResult<LogEvent> {
    crate::check_json_size(line.len())
        .map_err(|detail| DeviceError::StreamUnreadable { detail })?;
    let object: Value =
        serde_json::from_str(line).map_err(|detail| DeviceError::StreamUnreadable {
            detail: detail.to_string(),
        })?;
    if !object.is_object() {
        return Err(DeviceError::StreamUnreadable {
            detail: "the line is not a JSON object".to_owned(),
        });
    }
    let field = |key: &str| -> DeviceResult<String> {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| DeviceError::StreamUnreadable {
                detail: format!("the log line carries no {key} string"),
            })
    };
    let level_wire = field("messageType")?;
    let level = LogLevel::from_wire(&level_wire).ok_or_else(|| DeviceError::StreamUnreadable {
        detail: format!(
            "the log level {level_wire:?} is not a documented os_log messageType \
                 (default, debug, info, error, fault)"
        ),
    })?;
    Ok(LogEvent {
        timestamp: field("timestamp")?,
        process: field("sender")?,
        pid: u32::try_from(object.get("pid").and_then(Value::as_u64).ok_or_else(|| {
            DeviceError::StreamUnreadable {
                detail: "the log line carries no numeric pid".to_owned(),
            }
        })?)
        .map_err(|_| DeviceError::StreamUnreadable {
            detail: "the log line's pid does not fit a process id".to_owned(),
        })?,
        level,
        category: object
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned(),
        trace_id: object
            .get("traceID")
            .and_then(Value::as_u64)
            .ok_or_else(|| DeviceError::StreamUnreadable {
                detail: "the log line carries no numeric traceID".to_owned(),
            })?,
        message: field("eventMessage")?,
    })
}

/// Parses a whole captured console body: one JSON object per line,
/// empty lines skipped (the stream's separators), in document order.
///
/// # Errors
///
/// [`DeviceError::StreamUnreadable`] when any non-empty line does not
/// parse (see [`parse_log_line`]).
pub fn parse_log_stream(body: &str) -> DeviceResult<Vec<LogEvent>> {
    body.lines()
        .filter(|line| !line.trim().is_empty())
        .map(parse_log_line)
        .collect()
}

/// Renders the events to the deterministic golden NDJSON: one object
/// per line, keys sorted (the `serde_json` `BTreeMap` object), the
/// documented field set in the same order every time.
#[must_use]
pub fn events_ndjson(events: &[LogEvent]) -> String {
    let mut out = String::new();
    for event in events {
        let line = serde_json::json!({
            "category": event.category,
            "level": event.level.as_str(),
            "message": event.message,
            "pid": event.pid,
            "process": event.process,
            "timestamp": event.timestamp,
            "traceID": event.trace_id,
        });
        out.push_str(&line.to_string());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{LogLevel, events_ndjson, parse_log_line, parse_log_stream};
    use crate::error::DeviceError;

    const STREAM: &str = include_str!("../../../fixtures/device/oslog-stream.jsonl");

    #[test]
    fn the_level_wire_round_trips_the_documented_strings() {
        for wire in ["default", "debug", "info", "error", "fault"] {
            let level = LogLevel::from_wire(wire).expect("documented");
            assert_eq!(level.as_str(), wire);
        }
        assert_eq!(LogLevel::from_wire("verbose"), None);
    }

    #[test]
    fn the_recorded_lines_parse_into_structured_events() {
        let events = parse_log_stream(STREAM).expect("the fixture parses");
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].process, "OvernightTextEditor");
        assert_eq!(events[0].pid, 4_321);
        assert_eq!(events[0].level, LogLevel::Default);
        assert_eq!(events[0].message, "App finished launching");
        assert_eq!(events[1].level, LogLevel::Info);
        assert_eq!(events[1].category, "store");
        assert_eq!(events[2].level, LogLevel::Error);
        assert_eq!(
            events[2].message,
            "document 7 failed to open: the file does not read"
        );
    }

    #[test]
    fn malformed_lines_refuse_with_the_stream_diagnostic() {
        for line in [
            "not json",
            "[]",
            "{}",
            r#"{"timestamp": "t", "sender": "s"}"#,
            r#"{"timestamp": "t", "sender": "s", "pid": 1, "eventMessage": "m", "messageType": "verbose"}"#,
            r#"{"timestamp": "t", "sender": "s", "pid": "x", "eventMessage": "m", "messageType": "info"}"#,
        ] {
            match parse_log_line(line) {
                Err(DeviceError::StreamUnreadable { .. }) => {}
                other => panic!("a malformed line refuses typed, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_events_render_to_a_deterministic_golden_ndjson() {
        let events = parse_log_stream(STREAM).expect("the fixture parses");
        let rendered = events_ndjson(&events);
        assert_eq!(rendered, events_ndjson(&events));
        assert_eq!(rendered.lines().count(), 3);
        let first =
            serde_json::from_str::<serde_json::Value>(rendered.lines().next().expect("one"))
                .expect("the golden line parses");
        assert_eq!(first["level"], "default");
        assert_eq!(first["traceID"], 123_456);
        assert_eq!(first["pid"], 4321);
    }
}
