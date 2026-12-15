//! The local history lane (HM-94 A2): the run lane appends one JSONL
//! record per case (`hbr-test.history-v1`: `suite`, `name`, `dur_ms`)
//! and the timing-based sharding balances the next run's shards over
//! the recorded durations — longest-first greedy assignment (LPT) onto
//! the currently-lightest shard, ties broken by the lowest shard index
//! after a deterministic case order (duration descending, then the
//! identifier ascending). Deterministic on every host: no wall-clock,
//! no RNG (§C.3), the same history and shard count always produce the
//! same assignment.
//!
//! The documented balance bound (provable for LPT): when the last case
//! `c` lands on the lightest shard, every other shard already carries
//! at least that shard's pre-placement load, so the finishing shard's
//! total is at most `(total - c)/of + c` — no shard exceeds
//! `total/of + longest_case` (the mean plus the heaviest single case).
//! That bound is the pin's "documented tolerance".

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;

use crate::error::{TestError, TestResult};

/// One history record: the case's identity and its recorded duration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRecord {
    /// The suite the case belongs to.
    pub suite: String,
    /// The case name.
    pub name: String,
    /// The recorded duration, milliseconds.
    pub dur_ms: u64,
}

impl HistoryRecord {
    /// The case's identifier (`suite/name` — the form the sharding
    /// selection spells).
    #[must_use]
    pub fn identifier(&self) -> String {
        format!("{}/{}", self.suite, self.name)
    }
}

/// Appends the run's records to the history file (JSONL, one
/// `hbr-test.history-v1` record per line; the file is local data the
/// next run's sharding reads).
///
/// # Errors
///
/// [`TestError::HistoryUnreadable`] when the file does not open or a
/// record does not serialize (never in practice — the schema is
/// total).
pub fn append_history(path: &Path, records: &[HistoryRecord]) -> TestResult<()> {
    use std::fs::OpenOptions;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| TestError::HistoryUnreadable {
            detail: format!("the history file does not open: {error}"),
        })?;
    for record in records {
        let line = serde_json::json!({
            "type": "hbr-test.history-v1",
            "suite": record.suite,
            "name": record.name,
            "dur_ms": record.dur_ms,
        });
        writeln!(file, "{line}").map_err(|error| TestError::HistoryUnreadable {
            detail: format!("the history record does not write: {error}"),
        })?;
    }
    Ok(())
}

/// Reads the history file back (JSONL; blank lines skipped).
///
/// # Errors
///
/// [`TestError::HistoryUnreadable`] when a line does not parse as the
/// record shape.
pub fn read_history(path: &Path) -> TestResult<Vec<HistoryRecord>> {
    let text = std::fs::read_to_string(path).map_err(|error| TestError::HistoryUnreadable {
        detail: format!("the history file does not read: {error}"),
    })?;
    read_history_str(&text)
}

/// The string-level reader (the seam the fixture pins replay).
///
/// # Errors
///
/// [`TestError::HistoryUnreadable`] when a line does not parse.
pub fn read_history_str(text: &str) -> TestResult<Vec<HistoryRecord>> {
    let mut records = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_str(line).map_err(|error| TestError::HistoryUnreadable {
                detail: format!("line {} is not JSON: {error}", index + 1),
            })?;
        if value.get("type").and_then(serde_json::Value::as_str) != Some("hbr-test.history-v1") {
            return Err(TestError::HistoryUnreadable {
                detail: format!("line {} does not name hbr-test.history-v1", index + 1),
            });
        }
        records.push(HistoryRecord {
            suite: value
                .get("suite")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| TestError::HistoryUnreadable {
                    detail: format!("line {} carries no suite", index + 1),
                })?
                .to_owned(),
            name: value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| TestError::HistoryUnreadable {
                    detail: format!("line {} carries no name", index + 1),
                })?
                .to_owned(),
            dur_ms: value
                .get("dur_ms")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| TestError::HistoryUnreadable {
                    detail: format!("line {} carries no dur_ms", index + 1),
                })?,
        });
    }
    Ok(records)
}

/// One shard's timing assignment: the cases and their total.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimingShard {
    /// The shard index (0-based).
    pub index: u32,
    /// The case identifiers assigned here, in assignment order.
    pub cases: Vec<String>,
    /// The recorded total duration, milliseconds.
    pub total_ms: u64,
}

/// The timing-based shard assignment over recorded history: longest-
/// first greedy (LPT) onto the currently-lightest shard, ties to the
/// lowest index; the case order is duration descending then identifier
/// ascending (deterministic; the same history always plans the same
/// shards).
///
/// # Errors
///
/// [`TestError::HistoryUnreadable`] when the history is empty (a
/// zero-case run has nothing to balance) or the shard count is zero.
pub fn balance_shards(records: &[HistoryRecord], of: u32) -> TestResult<Vec<TimingShard>> {
    if of == 0 {
        return Err(TestError::HistoryUnreadable {
            detail: "zero shards is not a plan (of must be >= 1)".to_owned(),
        });
    }
    if records.is_empty() {
        return Err(TestError::HistoryUnreadable {
            detail: "the history carries no records (a zero-case run balances nothing)".to_owned(),
        });
    }
    let mut ordered: Vec<&HistoryRecord> = records.iter().collect();
    ordered.sort_by(|a, b| {
        b.dur_ms
            .cmp(&a.dur_ms)
            .then_with(|| a.identifier().cmp(&b.identifier()))
    });
    let mut shards: Vec<TimingShard> = (0..of)
        .map(|index| TimingShard {
            index,
            cases: Vec::new(),
            total_ms: 0,
        })
        .collect();
    for record in ordered {
        // The vec is non-empty (the shard count refuses zero above), so
        // the minimum always exists; the assignment pushes through the
        // same iterator the minimum was found on.
        let lightest = shards
            .iter_mut()
            .enumerate()
            .min_by_key(|(index, shard)| (shard.total_ms, *index))
            .map_or(0, |(index, _)| index);
        if let Some(shard) = shards.get_mut(lightest) {
            shard.cases.push(record.identifier());
            shard.total_ms += record.dur_ms;
        }
    }
    Ok(shards)
}

/// The documented balance bound (the pin's tolerance): no shard
/// exceeds the mean plus the heaviest single case (the LPT guarantee
/// proven in the module docs).
#[must_use]
pub fn balance_bound_ms(records: &[HistoryRecord], of: u32) -> u64 {
    let total: u64 = records.iter().map(|record| record.dur_ms).sum();
    let longest = records
        .iter()
        .map(|record| record.dur_ms)
        .max()
        .unwrap_or(0);
    total / u64::from(of) + longest
}

/// The spread the assignment achieved (heaviest minus lightest).
#[must_use]
pub fn balance_spread_ms(shards: &[TimingShard]) -> u64 {
    let max = shards.iter().map(|shard| shard.total_ms).max().unwrap_or(0);
    let min = shards.iter().map(|shard| shard.total_ms).min().unwrap_or(0);
    max.saturating_sub(min)
}

/// The property the assignment must hold: the union of the shards is
/// the full recorded set with no overlap (the pin's balance property's
/// other half — the same one HM-92's hash sharding holds).
#[must_use]
pub fn shard_union(records: &[HistoryRecord], shards: &[TimingShard]) -> bool {
    let expected: BTreeSet<String> = records.iter().map(HistoryRecord::identifier).collect();
    let actual: BTreeSet<String> = shards
        .iter()
        .flat_map(|shard| shard.cases.iter().cloned())
        .collect();
    expected == actual
}
