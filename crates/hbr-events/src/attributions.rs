//! Compiler timing ingestion (HM-64 A3): clang `-ftime-trace` and
//! swiftc `-stats-output-dir` outputs into per-file attributions.
//!
//! Two real readers over the two documented artifact formats:
//!
//! - **clang** (`ingest_clang_time_trace`): the Chrome Trace Event JSON
//!   the `-ftime-trace` flag writes (`{"traceEvents":[...]}`). Per-file
//!   attribution comes from the `X`-phase `Source` events whose
//!   `args.detail` names a path — the events clang derives its own
//!   per-file flame-graph slices from; every other event is skipped and
//!   counted (tolerant, per the milestone's risk table). Durations are
//!   microseconds; the report is milliseconds.
//! - **swiftc** (`ingest_swiftc_stats`): the `-stats-output-dir` JSON
//!   envelope (a top-level object mapping metric names to records).
//!   Timing metrics (names ending `_us`/`_ms` or containing `time`)
//!   contribute when their records name a file (`Filename`/`File`/
//!   `Source`); every metric without a usable record shape is skipped
//!   and counted.
//!
//! Tolerance contract (the risk row: "Compiler stat formats shift |
//! tolerant readers, fixtures per version"): unknown metric names,
//! unknown event names and records without a filename are counted and
//! skipped, never fatal; only structurally broken JSON is a typed
//! error.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::{EventsError, EventsResult};

/// The per-file attribution of one compiler timing artifact.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileAttribution {
    /// The file the timing records name (as the compiler wrote it).
    pub path: String,
    /// The file's attributed time in milliseconds.
    pub ms: u64,
}

/// The ingestion result: per-file attributions plus the tolerance
/// ledger (what was skipped, and why the shape was unknown).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttributionReport {
    /// The artifact format the reader ingested
    /// (`clang-time-trace-v1` / `swiftc-stats-v1`).
    pub source: String,
    /// The total attributed time in milliseconds.
    pub total_ms: u64,
    /// The per-file attributions, sorted by path.
    pub files: Vec<FileAttribution>,
    /// How many records/metrics were skipped (unknown shapes).
    pub skipped: u64,
}

/// Ingests a clang `-ftime-trace` JSON document (HM-64 A3).
///
/// # Errors
///
/// [`EventsError::AttributionInvalid`] when the bytes are not JSON or
/// not a Trace Event document (`traceEvents` missing or not an array).
pub fn ingest_clang_time_trace(bytes: &[u8]) -> EventsResult<AttributionReport> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| EventsError::AttributionInvalid {
            detail: error.to_string(),
        })?;
    let events = value
        .get("traceEvents")
        .and_then(Value::as_array)
        .ok_or_else(|| EventsError::AttributionInvalid {
            detail: "not a Trace Event document: traceEvents is missing or not an array".to_owned(),
        })?;
    let mut per_file: BTreeMap<String, u128> = BTreeMap::new();
    let mut skipped = 0u64;
    for event in events {
        let attributed = event
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name == "Source")
            && event
                .get("ph")
                .and_then(Value::as_str)
                .is_some_and(|ph| ph == "X");
        if !attributed {
            skipped += 1;
            continue;
        }
        let Some(path) = event
            .get("args")
            .and_then(|args| args.get("detail"))
            .and_then(Value::as_str)
            .filter(|detail| !detail.is_empty())
        else {
            skipped += 1;
            continue;
        };
        let dur_us = event.get("dur").and_then(Value::as_u64).unwrap_or(0);
        *per_file.entry(path.to_owned()).or_insert(0) += u128::from(dur_us);
    }
    Ok(finish_report("clang-time-trace-v1", per_file, skipped))
}

/// Ingests a swiftc `-stats-output-dir` JSON envelope (HM-64 A3).
///
/// # Errors
///
/// [`EventsError::AttributionInvalid`] when the bytes are not JSON or
/// the envelope is not an object.
pub fn ingest_swiftc_stats(bytes: &[u8]) -> EventsResult<AttributionReport> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| EventsError::AttributionInvalid {
            detail: error.to_string(),
        })?;
    let metrics = value
        .as_object()
        .ok_or_else(|| EventsError::AttributionInvalid {
            detail: "not a stats envelope: the top level is not an object".to_owned(),
        })?;
    let mut per_file: BTreeMap<String, u128> = BTreeMap::new();
    let mut skipped = 0u64;
    for (name, records) in metrics {
        if !is_timing_metric(name) {
            skipped += 1;
            continue;
        }
        let Some(record_list) = records.as_array() else {
            skipped += 1;
            continue;
        };
        // Every accumulator is MICROSECONDS (the report rounds to ms
        // once, in `finish_report`): `_ms` values scale up so the two
        // unit suffixes share one accumulation path.
        let unit_scale = if name.ends_with("_ms") { 1000u128 } else { 1 };
        let mut attributed_any = false;
        for record in record_list {
            let Some(record) = record.as_object() else {
                skipped += 1;
                continue;
            };
            let path = ["Filename", "File", "Source"]
                .iter()
                .find_map(|key| record.get(*key).and_then(Value::as_str))
                .filter(|path| !path.is_empty());
            let duration = ["Value", "Time", "Duration"]
                .iter()
                .find_map(|key| record.get(*key).and_then(Value::as_u64));
            match (path, duration) {
                (Some(path), Some(duration)) => {
                    *per_file.entry(path.to_owned()).or_insert(0) +=
                        u128::from(duration) * unit_scale;
                    attributed_any = true;
                }
                _ => {
                    skipped += 1;
                }
            }
        }
        if !attributed_any {
            // A timing metric that carried no file records contributes
            // nothing but is itself part of the tolerance ledger.
            skipped += 1;
        }
    }
    Ok(finish_report("swiftc-stats-v1", per_file, skipped))
}

/// `true` when the metric name carries a timing value the reader can
/// attribute (`_us`/`_ms` unit suffix or a `time` substring).
fn is_timing_metric(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with("_us") || lower.ends_with("_ms") || lower.contains("time")
}

/// Builds the report: sorted files, rounded totals.
fn finish_report(
    source: &str,
    per_file: BTreeMap<String, u128>,
    skipped: u64,
) -> AttributionReport {
    let files: Vec<FileAttribution> = per_file
        .into_iter()
        .map(|(path, us)| FileAttribution {
            path,
            ms: u64::try_from(us / 1000).unwrap_or(u64::MAX),
        })
        .collect();
    let total_ms = files.iter().map(|file| u128::from(file.ms)).sum::<u128>();
    AttributionReport {
        source: source.to_owned(),
        total_ms: u64::try_from(total_ms).unwrap_or(u64::MAX),
        files,
        skipped,
    }
}
