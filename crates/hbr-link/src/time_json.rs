//! The peregrine machine-readable output parsers (HM-27): the
//! `--time-json` per-pass wall report parsed into [`LinkPhase`] rows and
//! notes, and the `--trace` Chrome-timeline parsed into [`TraceSpan`]s.
//!
//! Contract of record (peregrine README, M58/M61): `--time-json` is the
//! compact single-line JSON interchange — fixed key order, walls in
//! whole microseconds, rows carrying a phase token, a detail kind, the
//! wall time and the permille share, fallback rungs appearing as notes;
//! `--trace` is the Chrome-trace timeline. The exact key vocabulary is
//! not published at peregrine v0.22, so this parser pins hobereau's
//! declared reading of that documented shape (`rows[].phase/detail/
//! wall_us/permille`, `notes[]`, `traceEvents[]` complete events) and
//! the conformance ratchet against real recorded output is the first
//! entry of [`crate::upstream_gaps`] — never a peregrine patch.

use serde_json::Value;

use crate::error::LinkError;

/// One `--time-json` phase row: the phase token, its detail kind, the
/// wall time in whole microseconds and the integer permille share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPhase {
    /// The phase token (peregrine M54 link order: `parse`,
    /// `archive_pull`, `intern`, `resolve`, `liveness`, `fold`,
    /// `layout`, `emit`, `flush`).
    pub phase: String,
    /// The phase's own detail kind.
    pub detail: String,
    /// The wall time in whole microseconds.
    pub wall_us: u64,
    /// The integer permille share (no float rounding, peregrine M58).
    pub permille: u32,
}

/// One `--trace` complete event: the span name, its start and duration
/// in microseconds and its thread id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceSpan {
    /// The span name.
    pub name: String,
    /// The start timestamp in microseconds.
    pub ts_us: u64,
    /// The duration in microseconds.
    pub dur_us: u64,
    /// The thread id the span ran on.
    pub tid: i64,
}

/// The parsed `--time-json` report: the phase rows and the recorded
/// notes (fallback rungs name themselves on the report, peregrine M58).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TimeReport {
    /// The phase rows in link order.
    pub rows: Vec<LinkPhase>,
    /// The recorded notes (e.g. a resolve-reuse fallback rung).
    pub notes: Vec<String>,
}

/// Parses the `--time-json` bytes into a [`TimeReport`].
///
/// # Errors
///
/// [`LinkError::TimeJsonInvalid`] (`HBR-0710`) when the bytes are not
/// the documented interchange: non-object, missing or mistyped `rows`/
/// `notes`, or a row missing one of the four documented fields.
pub fn parse_time_json(bytes: &[u8]) -> Result<TimeReport, LinkError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| LinkError::TimeJsonInvalid {
            detail: format!("not valid JSON: {error}"),
        })?;
    let object = value
        .as_object()
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "the payload is not a JSON object".to_owned(),
        })?;
    let mut report = TimeReport::default();
    let rows = object
        .get("rows")
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "the payload carries no rows".to_owned(),
        })?
        .as_array()
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "rows is not an array".to_owned(),
        })?;
    for (index, row) in rows.iter().enumerate() {
        report.rows.push(
            parse_phase_row(row).ok_or_else(|| LinkError::TimeJsonInvalid {
                detail: format!(
                    "row {index} does not carry phase/detail/wall_us/permille in the \
                     documented types"
                ),
            })?,
        );
    }
    let notes = object
        .get("notes")
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "the payload carries no notes".to_owned(),
        })?
        .as_array()
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "notes is not an array".to_owned(),
        })?;
    for (index, note) in notes.iter().enumerate() {
        let text = note.as_str().ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: format!("note {index} is not a string"),
        })?;
        report.notes.push(text.to_owned());
    }
    Ok(report)
}

/// Reads one row's four documented fields; unknown fields are tolerated
/// and dropped (the interchange is append-only by contract).
fn parse_phase_row(row: &Value) -> Option<LinkPhase> {
    let object = row.as_object()?;
    let phase = object.get("phase")?.as_str()?.to_owned();
    let detail = object.get("detail")?.as_str()?.to_owned();
    let wall_us = object.get("wall_us")?.as_u64()?;
    let permille = object.get("permille")?.as_u64()?;
    let permille = u32::try_from(permille).ok()?;
    Some(LinkPhase {
        phase,
        detail,
        wall_us,
        permille,
    })
}

/// Parses the `--trace` bytes into the complete-event spans.
///
/// # Errors
///
/// [`LinkError::TraceInvalid`] (`HBR-0713`) when the bytes are not a
/// Chrome-trace timeline: non-object payload, a missing or non-array
/// `traceEvents`, or a complete event (`ph: "X"`) missing name/ts/dur.
pub fn parse_trace_json(bytes: &[u8]) -> Result<Vec<TraceSpan>, LinkError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|error| LinkError::TraceInvalid {
        detail: format!("not valid JSON: {error}"),
    })?;
    let events = value
        .as_object()
        .ok_or_else(|| LinkError::TraceInvalid {
            detail: "the payload is not a JSON object".to_owned(),
        })?
        .get("traceEvents")
        .ok_or_else(|| LinkError::TraceInvalid {
            detail: "the payload carries no traceEvents".to_owned(),
        })?
        .as_array()
        .ok_or_else(|| LinkError::TraceInvalid {
            detail: "traceEvents is not an array".to_owned(),
        })?;
    let mut spans = Vec::new();
    for (index, event) in events.iter().enumerate() {
        // Non-object entries (metadata faces) are tolerated: the
        // timeline is the linker's own recording, and unknown faces
        // are skipped rather than refused.
        let Some(object) = event.as_object() else {
            continue;
        };
        // Only complete (X) events become spans; other faces are skipped.
        if object.get("ph").and_then(Value::as_str) != Some("X") {
            continue;
        }
        let Some(name) = object.get("name").and_then(Value::as_str) else {
            return Err(LinkError::TraceInvalid {
                detail: format!("complete event {index} carries no name"),
            });
        };
        let Some(ts_us) = object.get("ts").and_then(Value::as_u64) else {
            return Err(LinkError::TraceInvalid {
                detail: format!("complete event {index} carries no ts"),
            });
        };
        let Some(dur_us) = object.get("dur").and_then(Value::as_u64) else {
            return Err(LinkError::TraceInvalid {
                detail: format!("complete event {index} carries no dur"),
            });
        };
        let tid = object.get("tid").and_then(Value::as_i64).unwrap_or(0);
        spans.push(TraceSpan {
            name: name.to_owned(),
            ts_us,
            dur_us,
            tid,
        });
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_json_rows_and_notes_parse() {
        let report = parse_time_json(
            br#"{"rows":[{"phase":"parse","detail":"objects","wall_us":1200,"permille":250},
                {"phase":"resolve","detail":"symbols","wall_us":2400,"permille":500}],
                "notes":["resolve-reuse fallback"]}"#,
        )
        .expect("the recorded shape parses");
        assert_eq!(
            report.rows,
            vec![
                LinkPhase {
                    phase: "parse".to_owned(),
                    detail: "objects".to_owned(),
                    wall_us: 1200,
                    permille: 250,
                },
                LinkPhase {
                    phase: "resolve".to_owned(),
                    detail: "symbols".to_owned(),
                    wall_us: 2400,
                    permille: 500,
                },
            ]
        );
        assert_eq!(report.notes, vec!["resolve-reuse fallback"]);
    }

    #[test]
    fn time_json_failures_are_typed() {
        for payload in [
            &b"not json"[..],
            b"[]",
            br#"{"notes":[]}"#,
            br#"{"rows":[{"phase":"parse"}],"notes":[]}"#,
            br#"{"rows":[{"phase":"p","detail":"d","wall_us":"x","permille":1}],"notes":[]}"#,
            br#"{"rows":[],"notes":[1]}"#,
        ] {
            let error = parse_time_json(payload).expect_err("refused");
            assert_eq!(
                error.diagnostic().code().to_string(),
                "HBR-0710",
                "{:?}",
                String::from_utf8_lossy(payload)
            );
        }
        // An empty report (no rows yet, no notes) is a valid payload.
        let report = parse_time_json(br#"{"rows":[],"notes":[]}"#).expect("the empty report");
        assert!(report.rows.is_empty() && report.notes.is_empty());
    }

    #[test]
    fn trace_complete_events_parse_and_other_faces_are_skipped() {
        let spans = parse_trace_json(
            br#"{"traceEvents":[
                {"ph":"M","name":"process_name","pid":1},
                {"ph":"X","name":"Resolve","ts":100,"dur":900,"tid":1},
                {"ph":"X","name":"Layout","ts":1000,"dur":400}]}"#,
        )
        .expect("the timeline parses");
        assert_eq!(spans.len(), 2, "metadata faces are skipped");
        assert_eq!(spans[0].name, "Resolve");
        assert_eq!(spans[1].tid, 0, "a missing tid defaults to 0");
    }

    #[test]
    fn trace_failures_are_typed() {
        for payload in [
            &b"not json"[..],
            b"[]",
            br#"{"nope":[]}"#,
            br#"{"traceEvents":{}}"#,
            br#"{"traceEvents":[{"ph":"X","dur":1}]}"#,
        ] {
            let error = parse_trace_json(payload).expect_err("refused");
            assert_eq!(
                error.diagnostic().code().to_string(),
                "HBR-0713",
                "{:?}",
                String::from_utf8_lossy(payload)
            );
        }
    }
}
