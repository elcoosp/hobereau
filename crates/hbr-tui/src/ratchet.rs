//! The warnings baseline ratchet (HM-105 A4): a checked-in baseline of
//! warning keys (`warnings-baseline-v1` NDJSON) ratchets down only —
//! a run fails on NEW warnings alone; the carried ones stay silent and
//! every ratchet output can become the next baseline.

use std::collections::BTreeSet;

use crate::error::TuiError;
use hbr_diag::Diagnostic;

/// The baseline document schema tag.
pub const BASELINE_SCHEMA: &str = "warnings-baseline-v1";

/// One baseline line: the schema-tagged NDJSON key record.
#[derive(serde::Serialize, serde::Deserialize)]
struct BaselineLine {
    schema: String,
    key: String,
}

/// The parsed baseline: the set of carried warning keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Baseline {
    keys: BTreeSet<String>,
}

impl Baseline {
    /// The carried keys, sorted.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.keys.iter().cloned().collect()
    }
}

/// Parses the baseline document (one `warnings-baseline-v1` record per
/// line, keys unique and sorted on render).
///
/// # Errors
///
/// [`TuiError::BaselineUnreadable`] when a line is not a schema-valid
/// record (`HBR-2307`) — a stale or hand-edited baseline refuses typed.
pub fn parse_baseline(text: &str) -> Result<Baseline, TuiError> {
    let mut keys = BTreeSet::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parsed: BaselineLine =
            serde_json::from_str(line).map_err(|error| TuiError::BaselineUnreadable {
                detail: format!("line {}: {error}", index + 1),
            })?;
        if parsed.schema != BASELINE_SCHEMA {
            return Err(TuiError::BaselineUnreadable {
                detail: format!("line {}: schema is {}", index + 1, parsed.schema),
            });
        }
        keys.insert(parsed.key);
    }
    Ok(Baseline { keys })
}

/// Renders the next baseline from the current keys (sorted NDJSON) —
/// the ratchet's only allowed direction is down, and this is how a green
/// run re-arms it.
#[must_use]
pub fn render_baseline(keys: &[String]) -> String {
    let mut lines: Vec<String> = keys
        .iter()
        .map(|key| {
            serde_json::to_string(&BaselineLine {
                schema: BASELINE_SCHEMA.to_owned(),
                key: key.clone(),
            })
            .unwrap_or_default()
        })
        .collect();
    lines.sort();
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// The ratchet verdict: the warnings the baseline does not carry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RatchetOutcome {
    /// The NEW warnings — the only ones the run fails on (A4).
    pub new_warnings: Vec<String>,
    /// How many current warnings the baseline carried.
    pub carried: usize,
    /// How many warnings the run recorded in total.
    pub total: usize,
}

impl RatchetOutcome {
    /// `true` when the run may proceed: every warning is carried.
    #[must_use]
    pub fn passes(&self) -> bool {
        self.new_warnings.is_empty()
    }
}

/// Checks the current warning keys against the baseline (A4: "The
/// warnings baseline ratchet fails only on new warnings (fixture).").
#[must_use]
pub fn check_ratchet(current_keys: &[String], baseline: &Baseline) -> RatchetOutcome {
    let total = current_keys.len();
    let mut new_warnings = Vec::new();
    let mut carried = 0_usize;
    for key in current_keys {
        if baseline.keys.contains(key) {
            carried += 1;
        } else {
            new_warnings.push(key.clone());
        }
    }
    new_warnings.sort();
    RatchetOutcome {
        new_warnings,
        carried,
        total,
    }
}

/// The keys of a warning stream (the dedupe key per diagnostic) — the
/// ratchet consumes the same keys the dedupe emits.
#[must_use]
pub fn warning_keys(stream: &[Diagnostic]) -> Vec<String> {
    stream
        .iter()
        .filter(|diagnostic| diagnostic.severity() == hbr_diag::Severity::Warning)
        .map(crate::dedupe::dedupe_key)
        .map(|(location, message)| format!("{location}: {message}"))
        .collect()
}
