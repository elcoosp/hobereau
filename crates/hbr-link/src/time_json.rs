//! The peregrine machine-readable output parsers (HM-27): the
//! `--time-json` per-pass wall report parsed into [`LinkPhase`] rows and
//! notes, and the `--trace` Chrome-timeline parsed into [`TraceSpan`]s.
//!
//! Contract of record = RECORDED TRUTH (the recorded-truth stamp:
//! peregrine `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, `pgr
//! (Peregrine) 0.22.0`, binary sha256
//! `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`;
//! the fixture link with `--time-json` on Linux): the flag is bare and
//! the report rides STDOUT as one compact single-line JSON object —
//! `phases[]` rows carrying a phase token, a detail object whose `kind`
//! names the phase's own detail (the counts ride the detail object and
//! are tolerated, never required), the wall time in whole microseconds
//! as `elapsed_us`, then the `emit_us`/`total_us` bands (`null` when
//! absent) and `notes[]` (fallback rungs name themselves on the report).
//! The exact vocabulary is pinned by the recorded golden
//! `tests/goldens/pgr_time_json_v1.json` — never a peregrine patch.

use serde_json::Value;

use crate::error::LinkError;

/// The byte cap for the machine-output JSON readers (16 MiB).
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;

/// Refuses inputs past [`MAX_JSON_BYTES`], naming the parse limit.
fn check_json_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > MAX_JSON_BYTES {
        return Err(format!(
            "the input is {} bytes over the {MAX_JSON_BYTES}-byte parse limit",
            bytes.len() - MAX_JSON_BYTES
        ));
    }
    Ok(())
}

/// One `--time-json` phase row: the phase token, its detail kind and the
/// wall time in whole microseconds (the recorded interchange: `detail`
/// is an object whose `kind` names the phase's own detail — the counts
/// ride the object and are not read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPhase {
    /// The phase token (the recorded report: `parse`, `archive_pull`,
    /// `intern`, `resolve`, `liveness`, `fold`, `layout`, `emit`,
    /// `flush`).
    pub phase: String,
    /// The phase's own detail kind (`detail.kind`: `objects`, `members`,
    /// `names`, `winners`, `live`, `folded`, `planned`, `emitted`,
    /// `flushed`, …).
    pub detail: String,
    /// The wall time in whole microseconds.
    pub elapsed_us: u64,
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

/// The parsed `--time-json` report: the phase rows, the emit/total bands
/// and the recorded notes (fallback rungs name themselves on the report,
/// peregrine M58).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TimeReport {
    /// The phase rows in link order.
    pub phases: Vec<LinkPhase>,
    /// The caller-measured emit band in whole microseconds (`null` when
    /// the run recorded none).
    pub emit_us: Option<u64>,
    /// The whole-link wall band in whole microseconds (`null` when the
    /// run recorded none).
    pub total_us: Option<u64>,
    /// The recorded notes (e.g. a resolve-reuse fallback rung).
    pub notes: Vec<String>,
}

/// Extracts the time-report JSON line off the REAL `pgr` stdout (the
/// recorded shape: the JSON line prints before the human summary line
/// the driver writes). Returns `None` when stdout carries no report
/// line.
#[must_use]
pub fn time_json_line(stdout: &[u8]) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(stdout);
    text.lines()
        .map(str::trim)
        .find(|line| line.starts_with("{\"phases\":"))
        .map(str::to_owned)
        .map(String::into_bytes)
}

/// Parses the `--time-json` bytes into a [`TimeReport`].
///
/// # Errors
///
/// [`LinkError::TimeJsonInvalid`] (`HBR-0710`) when the bytes are not
/// the recorded interchange: non-object, missing or mistyped
/// `phases`/`notes`, or a row missing `phase`/`detail.kind`/
/// `elapsed_us` in the recorded types.
pub fn parse_time_json(bytes: &[u8]) -> Result<TimeReport, LinkError> {
    check_json_size(bytes).map_err(|detail| LinkError::TimeJsonInvalid { detail })?;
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
        .get("phases")
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "the payload carries no phases".to_owned(),
        })?
        .as_array()
        .ok_or_else(|| LinkError::TimeJsonInvalid {
            detail: "phases is not an array".to_owned(),
        })?;
    for (index, row) in rows.iter().enumerate() {
        report.phases.push(
            parse_phase_row(row).ok_or_else(|| LinkError::TimeJsonInvalid {
                detail: format!(
                    "phase {index} does not carry phase/detail.kind/elapsed_us in the \
                     recorded types"
                ),
            })?,
        );
    }
    for (key, field) in [
        ("emit_us", &mut report.emit_us),
        ("total_us", &mut report.total_us),
    ] {
        *field = match object.get(key) {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_u64().ok_or_else(|| LinkError::TimeJsonInvalid {
                detail: format!("{key} is not a whole-microsecond number or null"),
            })?),
        };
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

/// Reads one row's three recorded fields; the detail's counts and any
/// unknown fields are tolerated and dropped (the interchange is
/// append-only by contract).
fn parse_phase_row(row: &Value) -> Option<LinkPhase> {
    let object = row.as_object()?;
    let phase = object.get("phase")?.as_str()?.to_owned();
    let detail = object.get("detail")?.get("kind")?.as_str()?.to_owned();
    let elapsed_us = object.get("elapsed_us")?.as_u64()?;
    Some(LinkPhase {
        phase,
        detail,
        elapsed_us,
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
    check_json_size(bytes).map_err(|detail| LinkError::TraceInvalid { detail })?;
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
    use std::path::PathBuf;

    use super::*;

    /// The recorded REAL `--time-json` bytes (the recorded-truth stamp:
    /// peregrine 60f1138bced2a1e8a5e8719f1513ced013d85cc5, `pgr
    /// (Peregrine) 0.22.0`, binary sha256
    /// 9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06;
    /// the fixture link with `--time-json` on Linux).
    fn recorded_bytes() -> Vec<u8> {
        let mut bytes = std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_time_json_v1.json"),
        )
        .expect("the recorded time-json golden exists");
        // The recorded golden carries the trailing newline the real
        // stdout line ended with; the extractor returns the line body.
        while bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        bytes
    }

    /// HM-27 A4: "pgr --time-json output parses into link phase events
    /// (golden from recorded real output)." The recorded real payload
    /// parses into nine phase rows with the recorded vocabulary.
    #[test]
    fn time_json_parses_the_recorded_real_bytes() {
        let report = parse_time_json(&recorded_bytes()).expect("the recorded bytes parse");
        let phases = [
            "parse",
            "archive_pull",
            "intern",
            "resolve",
            "liveness",
            "fold",
            "layout",
            "emit",
            "flush",
        ];
        assert_eq!(report.phases.len(), phases.len(), "the recorded rows ride");
        for (row, phase) in report.phases.iter().zip(phases) {
            assert_eq!(row.phase, phase, "the recorded order rides");
        }
        assert_eq!(report.phases[0].detail, "objects", "the detail kind rides");
        assert_eq!(report.phases[7].detail, "emitted");
        assert!(report.phases.iter().all(|row| row.elapsed_us <= 1_000_000));
        assert_eq!(
            report.emit_us, None,
            "the recorded run recorded no emit band"
        );
        assert!(report.total_us.is_some(), "the total band rides");
        assert!(report.notes.is_empty(), "the recorded run carried no notes");
    }

    /// The time-report line rides STDOUT beside the human summary line
    /// (the recorded stdout shape): the line extractor picks the JSON
    /// line out of the mix.
    #[test]
    fn the_time_json_line_is_extracted_from_real_stdout() {
        let mut stdout = recorded_bytes();
        stdout.extend_from_slice(
            b"\npgr: wrote out (49792 bytes, entryoff 0x318, 0 fixup slot(s))\n",
        );
        let line = time_json_line(&stdout).expect("the report line is found");
        assert_eq!(
            line,
            recorded_bytes(),
            "the recorded JSON line rides verbatim"
        );
        assert!(
            time_json_line(b"no report here\n").is_none(),
            "no line, no report"
        );
    }

    #[test]
    fn time_json_rows_and_notes_parse() {
        let report = parse_time_json(
            br#"{"phases":[{"phase":"parse","detail":{"kind":"objects","inputs":2},"elapsed_us":1200},
                {"phase":"resolve","detail":{"kind":"winners","reused":false},"elapsed_us":2400}],
                "emit_us":null,"total_us":3600,"notes":["resolve-reuse fallback"]}"#,
        )
        .expect("the recorded shape parses");
        assert_eq!(
            report.phases,
            vec![
                LinkPhase {
                    phase: "parse".to_owned(),
                    detail: "objects".to_owned(),
                    elapsed_us: 1200,
                },
                LinkPhase {
                    phase: "resolve".to_owned(),
                    detail: "winners".to_owned(),
                    elapsed_us: 2400,
                },
            ]
        );
        assert_eq!(report.emit_us, None, "the absent band rides null");
        assert_eq!(report.total_us, Some(3600));
        assert_eq!(report.notes, vec!["resolve-reuse fallback"]);
    }

    #[test]
    fn time_json_failures_are_typed() {
        for payload in [
            &b"not json"[..],
            b"[]",
            br#"{"notes":[]}"#,
            br#"{"phases":[],"notes":[1]}"#,
            br#"{"phases":[{"phase":"parse"}],"notes":[]}"#,
            br#"{"phases":[{"phase":"p","detail":"objects","elapsed_us":"x"}],"notes":[]}"#,
            br#"{"phases":[{"phase":"p","detail":{},"elapsed_us":1}],"notes":[]}"#,
            br#"{"phases":[{"phase":"p","detail":{"kind":"objects"},"elapsed_us":1}],"emit_us":"x","notes":[]}"#,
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
        let report = parse_time_json(br#"{"phases":[],"emit_us":null,"total_us":null,"notes":[]}"#)
            .expect("the empty report");
        assert!(
            report.phases.is_empty() && report.notes.is_empty(),
            "the empty report carries nothing"
        );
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
