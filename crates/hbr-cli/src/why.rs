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
//! `HBR-0907` for the forward form; the `--not` form answers `matched:
//! false` honestly (the absence of evidence IS the why-not answer).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_events::JournalReader;
use hbr_fs::walk_sorted;
use hbr_graph::{ActionId, StateStore};

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;

/// The causal walk's depth bound (HM-109 A1): a cycle-safe cap on the
/// `dep_output_changed` edges the chain follows. The action graph is
/// acyclic by construction, but the evidence fold is read from journals,
/// so the walk must stay finite even over damaged or adversarial
/// evidence.
const CHAIN_DEPTH: usize = 64;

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
    /// The wire tier tag of the latest cache hit (`local`/`remote`),
    /// the why-not evidence (HM-109).
    tier: Option<String>,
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
                self.tier = Some(
                    map.get("tier")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                );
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

/// The transitive causal chain the forward form reports (HM-109 A1):
/// walking from the queried action's latest reason THROUGH the cutoff
/// boundaries (`dep_output_changed` edges) to the first changed input —
/// the token with BOTH digests, the root cause of the rebuild.
fn causal_chain(start: &str, evidence: &BTreeMap<String, ActionEvidence>) -> serde_json::Value {
    let mut path: Vec<String> = vec![start.to_owned()];
    let mut visited: BTreeSet<String> = BTreeSet::from([start.to_owned()]);
    let mut current = start.to_owned();
    let mut root_reason: Option<String> = None;
    let mut first_change: Option<serde_json::Value> = None;
    for _ in 0..CHAIN_DEPTH {
        let Some(item) = evidence.get(&current) else {
            root_reason = None;
            break;
        };
        let Some(reason) = &item.reason else {
            root_reason = None;
            break;
        };
        let kind = reason["kind"].as_str().unwrap_or_default().to_owned();
        match kind.as_str() {
            // The root cause: the first changed input, with both digests.
            "input_changed" => {
                root_reason = Some(kind);
                first_change = Some(serde_json::json!({
                    "token": reason["token"],
                    "old_digest": reason["old_digest"],
                    "new_digest": reason["new_digest"],
                }));
                break;
            }
            // The cutoff boundary: this action's own inputs are
            // unchanged — it re-ran because the producer's output moved.
            // Follow the edge to the producer's own reason.
            "dep_output_changed" => {
                let dep = reason["dep"].as_str().unwrap_or_default().to_owned();
                if dep.is_empty() || !visited.insert(dep.clone()) {
                    // A damaged evidence fold (a boundary edge with no
                    // producer, or a cycle): stop at what is known, never
                    // fabricate the rest.
                    root_reason = Some(kind);
                    break;
                }
                path.push(dep.clone());
                current = dep;
            }
            // A terminal reason that names no input (first build, forced,
            // cache miss, argv/toolchain change): the honest root.
            _ => {
                root_reason = Some(kind);
                break;
            }
        }
    }
    let explanation = match (&first_change, root_reason.as_deref()) {
        (Some(change), _) => {
            let producers: Vec<&str> = path.iter().map(String::as_str).collect();
            format!(
                "{} re-ran through the cutoff boundaries {}; the root cause is its input {} changed ({} -> {})",
                path[0],
                producers.join(" -> "),
                change["token"].as_str().unwrap_or_default(),
                change["old_digest"].as_str().unwrap_or_default(),
                change["new_digest"].as_str().unwrap_or_default(),
            )
        }
        (None, Some(kind)) => format!(
            "{}'s latest recorded reason is {kind}; it names no changed input",
            path[0]
        ),
        (None, None) => {
            format!("{} has no recorded rebuild reason", path[0])
        }
    };
    serde_json::json!({
        "start": start,
        "boundary_path": path,
        "root_reason": root_reason,
        "first_changed_input": first_change,
        "explanation": explanation,
    })
}

/// `hobereau why <target|file|action>` (HM-31 A2) and its HM-109
/// extensions: the reason chain from the per-repo state and the journals.
/// The forward form's JSON carries `{command, query, actions: [...],
/// chain}` with one node per chain action — id, domain, key, recorded
/// output digest, dependency ids, the cached verdict and the rebuild
/// reason (`input_changed` names the changed input token and BOTH
/// digests) — plus the transitive `chain` (A1): the causal walk from the
/// queried action through the cutoff boundaries to the first changed
/// input. The `--not` form inverts the question (HM-109 scope "why-not"):
/// each matched action's latest verdict — `cached` with the serving tier,
/// or `ran` with its recorded reason; an unmatched query answers
/// `matched: false` honestly, never a fabricated reason. The CLI maps an
/// unmatched forward query to `HBR-0907` (exit 1).
///
/// # Errors
///
/// [`CliError::WhyUnmatched`] when the forward form matches nothing;
/// [`CliError::Failure`] rides the state-store diagnostics.
pub fn why(pipeline: &Pipeline, query: &str, not: bool) -> CliResult<serde_json::Value> {
    let state = StateStore::open(&pipeline.root.join(".hobereau").join("state"))
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let loaded = state.load();
    let evidence = read_evidence(&pipeline.cache_dir);
    let matched = matching_actions(query, &loaded.records, &evidence);
    if not {
        return Ok(why_not(query, &matched, &evidence));
    }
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
        "chain": causal_chain(&matched[0], &evidence),
    }))
}

/// The `why --not` answer (HM-109 scope "why-not"): why did this NOT
/// rebuild. Each matched action's LATEST verdict, from the same evidence
/// fold the forward form reads — `cached` (the latest build served it
/// from the named tier under the matched key) or `ran` (it executed; the
/// recorded reason rides the answer). An unmatched query is the honest
/// why-not answer: no recorded build ever ran anything matching it.
fn why_not(
    query: &str,
    matched: &[String],
    evidence: &BTreeMap<String, ActionEvidence>,
) -> serde_json::Value {
    let actions: Vec<serde_json::Value> = matched
        .iter()
        .map(|id| {
            let item = evidence.get(id);
            let cached = item.is_some_and(|item| item.cached);
            serde_json::json!({
                "action": id,
                "verdict": if cached { "cached" } else { "ran" },
                "tier": item.and_then(|item| item.tier.clone()),
                "key": item.and_then(|item| item.key.clone()),
                "reason": item.and_then(|item| item.reason.clone()),
            })
        })
        .collect();
    let explanation = if matched.is_empty() {
        "no recorded build evidence matches the query: nothing ran because nothing matched"
            .to_owned()
    } else {
        "the latest recorded verdict per matched action; a cached verdict means nothing the key covers changed".to_owned()
    };
    serde_json::json!({
        "command": "why",
        "not": true,
        "query": query,
        "matched": !matched.is_empty(),
        "actions": actions,
        "explanation": explanation,
    })
}
