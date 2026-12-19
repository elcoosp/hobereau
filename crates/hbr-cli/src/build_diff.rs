//! The `hobereau diff-builds A B` command (HM-109 A3): the build-to-build
//! differ over the evidence the builds already journaled. Each build's
//! journal (`<cache>/journals/<build-id>.ndjson`, ADR-0007) folds into
//! one record per action id — the latest key, the latest rebuild reason,
//! the latest executed duration (`action_end`) and the latest verdict
//! (`cached` when a `cache_hit` was the last word) — and the two folds
//! compare by sorted action id: an action in B only was **added**, in A
//! only was **removed**, in both with a moved key, a flipped verdict or a
//! different reason was **changed**. Every listed action carries its
//! reason (the changed action carries the newer build's reason) and the
//! recorded duration(s). Like the artifact `diff` (HM-31), a difference
//! exits 1 (diff(1) semantics) while the one final JSON object still
//! prints.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_events::JournalReader;

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;

/// One action's folded evidence from ONE journal: the last word each
/// event kind had, in journal order.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ActionFold {
    /// The latest action key seen (`action_start`/`action_end`/`cache_hit`).
    key: String,
    /// The latest rebuild reason, as JSON (`{kind, note, ...}`), from the
    /// latest `action_reason` event.
    reason: Option<serde_json::Value>,
    /// The latest executed duration (the latest `action_end`'s
    /// `dur_ms`); absent when the action never executed in this build.
    dur_ms: Option<u64>,
    /// Whether the action's LATEST verdict in this build was a cache hit.
    cached: bool,
}

impl ActionFold {
    /// Applies one journal event (its fields as a JSON map).
    fn apply(&mut self, kind: &str, map: &serde_json::Map<String, serde_json::Value>) {
        match kind {
            "action_start" | "action_end" | "cache_hit" => {
                self.key = map
                    .get("key")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .into();
                self.cached = kind == "cache_hit";
                if kind == "action_end" {
                    self.dur_ms = map.get("dur_ms").and_then(serde_json::Value::as_u64);
                }
            }
            "action_reason" => {
                self.reason = Some(serde_json::json!({
                    "kind": map.get("reason").and_then(serde_json::Value::as_str).unwrap_or_default(),
                    "note": map.get("detail").and_then(serde_json::Value::as_str).unwrap_or_default(),
                    "token": map.get("token").and_then(serde_json::Value::as_str),
                    "old_digest": map.get("old_digest").and_then(serde_json::Value::as_str),
                    "new_digest": map.get("new_digest").and_then(serde_json::Value::as_str),
                    "dep": map.get("dep_action").and_then(serde_json::Value::as_str),
                }));
            }
            _ => {}
        }
    }

    /// The report node for one added or removed action: the verdict, the
    /// reason and the recorded duration from the journal that carries it.
    fn presence_node(&self) -> serde_json::Value {
        serde_json::json!({
            "verdict": if self.cached { "cached" } else { "ran" },
            "key": self.key,
            "reason": self.reason,
            "dur_ms": self.dur_ms,
        })
    }
}

/// Folds one build's journal into the per-action records. Refuses typed
/// when the build's journal is missing or unreadable: diff-builds never
/// diffs partial evidence.
fn fold_build(cache_dir: &Path, build: &str) -> CliResult<BTreeMap<String, ActionFold>> {
    let path = cache_dir.join("journals").join(format!("{build}.ndjson"));
    if !path.is_file() {
        return Err(CliError::BuildUnrecorded {
            build: build.to_owned(),
        });
    }
    let entries = JournalReader::read_all(&path).map_err(|error| CliError::BuildUnrecorded {
        build: format!("{build} (its journal does not read: {error})"),
    })?;
    let mut folds: BTreeMap<String, ActionFold> = BTreeMap::new();
    for entry in entries {
        let map = entry.to_map();
        let Some(kind) = map.get("kind").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(action_id) = map.get("action_id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        folds
            .entry(action_id.to_owned())
            .or_insert(ActionFold {
                key: String::new(),
                reason: None,
                dur_ms: None,
                cached: false,
            })
            .apply(kind, &map);
    }
    Ok(folds)
}

/// `hobereau diff-builds A B` (HM-109 A3): the two recorded builds'
/// journals fold and compare; the JSON carries `{command, a, b,
/// identical, added, removed, changed}`. `A`/`B` are build ids (journal
/// file stems under the configured cache directory). A difference exits 1
/// (diff(1) semantics, like the artifact diff).
///
/// # Errors
///
/// [`CliError::BuildUnrecorded`] when a named build has no journal.
pub fn diff_builds(pipeline: &Pipeline, a: &str, b: &str) -> CliResult<serde_json::Value> {
    let base_folds = fold_build(&pipeline.cache_dir, a)?;
    let head_folds = fold_build(&pipeline.cache_dir, b)?;

    let mut added: Vec<serde_json::Value> = Vec::new();
    let mut removed: Vec<serde_json::Value> = Vec::new();
    let mut changed: Vec<serde_json::Value> = Vec::new();
    // The sorted union of both folds keeps every list in action-id order
    // (deterministic output, A.11).
    let actions: BTreeSet<&String> = base_folds.keys().chain(head_folds.keys()).collect();
    for action in actions {
        let (base, head) = (base_folds.get(action), head_folds.get(action));
        match (base, head) {
            (None, Some(head)) => {
                let mut node = head.presence_node();
                node["action"] = serde_json::Value::from(action.as_str());
                added.push(node);
            }
            (Some(base), None) => {
                let mut node = base.presence_node();
                node["action"] = serde_json::Value::from(action.as_str());
                removed.push(node);
            }
            (Some(base), Some(head)) => {
                // Changed: the identity (key), the verdict or the reason
                // moved. Recorded durations ride the report but never
                // trigger the verdict on their own — re-running the same
                // work a millisecond slower is not a different build
                // step; a moved key or a new reason is.
                let same_reason = base.reason == head.reason;
                if base.key == head.key && base.cached == head.cached && same_reason {
                    continue;
                }
                changed.push(serde_json::json!({
                    "action": action,
                    "key_a": base.key,
                    "key_b": head.key,
                    "verdict_a": if base.cached { "cached" } else { "ran" },
                    "verdict_b": if head.cached { "cached" } else { "ran" },
                    "reason": head.reason.clone().or_else(|| base.reason.clone()),
                    "dur_ms_a": base.dur_ms,
                    "dur_ms_b": head.dur_ms,
                }));
            }
            (None, None) => unreachable!("the union only yields present actions"),
        }
    }
    let identical = added.is_empty() && removed.is_empty() && changed.is_empty();
    Ok(serde_json::json!({
        "command": "diff-builds",
        "a": a,
        "b": b,
        "identical": identical,
        "added": added,
        "removed": removed,
        "changed": changed,
    }))
}
