//! The `hobereau why` command (HM-31; ROADMAP A.6/A.11): the reason chain
//! for a target, file or action, assembled from the two evidence stores
//! the build system already writes — the per-repo action-record state
//! (`.hobereau/state`, HM-15: declared keys, input digests, output
//! digests) and the build journals (`<cache>/journals/*.ndjson`, ADR-0007:
//! `action_start` dependency edges, `action_reason` rebuild reasons,
//! `cache_hit` short-circuits). Journals are read in ascending build-id
//! order (time-sortable, ADR-0007), so the LAST evidence seen per action
//! is the latest build's verdict: the latest reason, the latest cached
//! flag, the latest dependency edges.
//!
//! Query forms (HM-31 scope `why <target|file|action>`):
//! - an exact action id (`swiftc:HelloApp`) matches that action;
//! - a target name (`HelloApp`) matches every action whose id ends in
//!   `:<name>` (`swiftc:HelloApp`, `scan:HelloApp`, `link:HelloApp`,
//!   `bundle:HelloApp`);
//! - a repo-relative file (`Sources/HelloApp/Hello.swift`) matches every
//!   state record whose input tokens carry it (`@repo/...`).
//!
//! The chain adds each match's dependency closure (the `action_start`
//! edges), so the answer names the producers too. An unmatched query is
//! `HBR-0907`.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_events::JournalReader;
use hbr_fs::walk_sorted;
use hbr_graph::{ActionId, StateStore};

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;

/// One evidence item the journals carry per action.
#[derive(Default)]
struct ActionEvidence {
    /// The latest action key seen (`action_start`/`action_end`/`cache_hit`).
    key: Option<String>,
    /// The latest dependency ids (sorted `action_start` edges).
    deps: Vec<String>,
    /// The latest rebuild reason, as JSON (`{kind, note, token, ...}`),
    /// from the latest `action_reason` event.
    reason: Option<serde_json::Value>,
    /// Whether the action's LATEST build verdict was a cache hit (a
    /// `cache_hit` in the newest journal that mentions the action).
    cached: bool,
}

impl ActionEvidence {
    /// Applies one journal event (its fields as a JSON map) to the
    /// evidence.
    fn apply(&mut self, kind: &str, map: &serde_json::Map<String, serde_json::Value>) {
        match kind {
            "action_start" | "action_end" => {
                self.key = Some(
                    map.get("key")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                );
                if kind == "action_start" {
                    let mut deps: Vec<String> = map
                        .get("deps")
                        .and_then(serde_json::Value::as_array)
                        .map(|deps| {
                            deps.iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(ToOwned::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    deps.sort();
                    self.deps = deps;
                }
                self.cached = false;
            }
            "cache_hit" => {
                self.key = Some(
                    map.get("key")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                );
                self.cached = true;
            }
            "action_reason" => {
                self.reason = Some(reason_json(map));
            }
            _ => {}
        }
    }
}

/// The JSON reason object one `action_reason` event carries (`kind`, the
/// human note, and the detail fields the reason kind fills).
fn reason_json(map: &serde_json::Map<String, serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "kind": map.get("reason").and_then(serde_json::Value::as_str).unwrap_or_default(),
        "note": map.get("detail").and_then(serde_json::Value::as_str).unwrap_or_default(),
        "token": map.get("token").and_then(serde_json::Value::as_str),
        "old_digest": map.get("old_digest").and_then(serde_json::Value::as_str),
        "new_digest": map.get("new_digest").and_then(serde_json::Value::as_str),
        "dep": map.get("dep_action").and_then(serde_json::Value::as_str),
    })
}

/// Reads every journal under `<cache>/journals` in ascending file-name
/// order (build ids are time-sortable, so the last evidence wins) and
/// folds the per-action evidence.
fn read_evidence(cache_dir: &Path) -> BTreeMap<String, ActionEvidence> {
    let mut evidence: BTreeMap<String, ActionEvidence> = BTreeMap::new();
    let journals = cache_dir.join("journals");
    let Ok(tokens) = walk_sorted(&journals) else {
        return evidence;
    };
    for token in tokens {
        let path = journals.join(token.as_path());
        if !path.is_file() {
            continue;
        }
        let Ok(entries) = JournalReader::read_all(&path) else {
            // An unreadable journal is skipped: why answers from the
            // evidence that exists (the build readers degrade the same
            // way — corrupt evidence is never trusted).
            continue;
        };
        for entry in entries {
            let map = entry.to_map();
            let Some(kind) = map.get("kind").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let Some(action_id) = map.get("action_id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            evidence
                .entry(action_id.to_owned())
                .or_default()
                .apply(kind, &map);
        }
    }
    evidence
}

/// The action ids matching `query` (HM-31's three query forms), over the
/// union of the state records and the journal evidence.
fn matching_actions(
    query: &str,
    records: &BTreeMap<ActionId, hbr_graph::ActionRecord>,
    evidence: &BTreeMap<String, ActionEvidence>,
) -> Vec<String> {
    // The file form: every record whose input tokens carry the queried
    // path (`@repo/<query>` or deeper under it).
    let mut matched: Vec<String> = records
        .iter()
        .filter(|(_, record)| {
            record.inputs.keys().any(|token| {
                token.as_str() == format!("@repo/{query}") || token.ends_with(&format!("/{query}"))
            })
        })
        .map(|(id, _)| id.to_string())
        .collect();
    // The action and target forms: an exact id match, or an id ending in
    // `:<query>` (the target name after the domain).
    for id in records
        .keys()
        .map(ToString::to_string)
        .chain(evidence.keys().cloned())
    {
        if id == query || id.rsplit(':').next() == Some(query) {
            matched.push(id);
        }
    }
    matched.sort();
    matched.dedup();
    matched
}

/// `hobereau why <target|file|action>` (HM-31 A2): the reason chain from
/// the per-repo state and the journals. The JSON carries
/// `{command, query, actions: [...]}` with one node per chain action —
/// id, domain, key, recorded output digest, dependency ids, the cached
/// verdict and the rebuild reason (`input_changed` names the changed
/// input token and BOTH digests). The CLI maps an unmatched query to
/// `HBR-0907` (exit 1).
///
/// # Errors
///
/// [`CliError::WhyUnmatched`] when nothing matches the query;
/// [`CliError::Failure`] rides the state-store diagnostics.
pub fn why(pipeline: &Pipeline, query: &str) -> CliResult<serde_json::Value> {
    let state = StateStore::open(&pipeline.root.join(".hobereau").join("state"))
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let loaded = state.load();
    let evidence = read_evidence(&pipeline.cache_dir);
    let matched = matching_actions(query, &loaded.records, &evidence);
    if matched.is_empty() {
        return Err(CliError::WhyUnmatched {
            query: query.to_owned(),
        });
    }

    // The chain: the matched actions plus their dependency closure (the
    // journal's action_start edges), so the answer names the producers.
    let mut chain: Vec<String> = Vec::new();
    let mut queue = matched.clone();
    while let Some(id) = queue.pop() {
        if chain.contains(&id) {
            continue;
        }
        chain.push(id.clone());
        if let Some(deps) = evidence.get(&id).map(|evidence| evidence.deps.clone()) {
            queue.extend(deps);
        }
    }
    chain.sort();

    let actions: Vec<serde_json::Value> = chain
        .iter()
        .map(|id| {
            let evidence = evidence.get(id);
            let domain = id.split(':').next().unwrap_or_default().to_owned();
            let record =
                ActionId::new(id.clone()).ok().and_then(|action_id| loaded.records.get(&action_id));
            let reason = evidence.and_then(|evidence| evidence.reason.clone());
            serde_json::json!({
                "action": id,
                "domain": domain,
                "key": evidence
                    .and_then(|evidence| evidence.key.clone())
                    .or_else(|| record.map(|record| record.declared_key.clone())),
                "output_digest": record.map_or(String::new(), |record| record.output_digest.clone()),
                "deps": evidence.map_or(Vec::new(), |evidence| evidence.deps.clone()),
                "cached": evidence.is_some_and(|evidence| evidence.cached),
                "reason": reason,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "command": "why",
        "query": query,
        "actions": actions,
    }))
}
