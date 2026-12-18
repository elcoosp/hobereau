//! The cache-miss doctor (`hobereau cache doctor`, HM-109 A2/A4): the
//! hermeticity debugger over the evidence the build already journals. The
//! HM-109 scheduler journals each executed two-level action's typed key
//! preimage (the hbr-cas `explain` rendering) right after its
//! `action_start`, so the recorded journals carry, per action id, the
//! preimage every recent build hashed. The doctor folds those events into
//! a bounded ring per action id (the row's risk mitigation: "bounded ring
//! per action id") and answers two questions:
//!
//! - **A2 — why did this key miss?** For every action id whose
//!   consecutive recorded keys differ, the doctor reconstructs BOTH
//!   renderings into typed `KeyPreimage`s — verifying each reconstructs
//!   to exactly the key the event carries, refusing `HBR-0921` otherwise
//!   (a rendering the doctor cannot reconstruct is never diffed, never
//!   guessed) — and names the first differing preimage field through the
//!   REAL `KeyPreimage::explain_diff` (hbr-cas), the canonical field
//!   order of the A.6 key contract.
//! - **A4 — is anything leaking?** Every recorded rendering is scanned
//!   for absolute-path leakage: an argv literal or a setting value that
//!   renders as an absolute path is `HBR-0920`, reported with the argv
//!   index (or the setting key). The typed tokens (paths, CAS digests,
//!   dep-output digests) cannot carry one by construction — the leak
//!   shape this scan exists for is the free-text one a producer can
//!   still smuggle through a `Lit` element or a setting.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::str::FromStr;

use hbr_cas::{ActionKey, ArgToken, DepOutput, Digest, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::{Code, Diagnostic};
use hbr_events::JournalReader;
use hbr_fs::PathToken;
use hbr_fs::walk_sorted;

use crate::error::{CliError, CliResult, codes};
use crate::pipeline::Pipeline;

/// The ring capacity per action id (HM-109 risk mitigation: "bounded
/// ring per action id" — the doctor's memory of one action's recent
/// preimages never grows with the journal history).
const RING_CAPACITY: usize = 8;

/// One recorded preimage: the key text and the `explain` rendering the
/// journal carried for it.
struct PreimageRecord {
    key: String,
    preimage: serde_json::Value,
}

/// The bounded ring of one action id's recent preimages, in journal
/// order (oldest first).
#[derive(Default)]
struct PreimageRing {
    records: VecDeque<PreimageRecord>,
}

impl PreimageRing {
    /// Appends one record, dropping the oldest beyond the ring capacity.
    fn push(&mut self, record: PreimageRecord) {
        if self.records.len() >= RING_CAPACITY {
            self.records.pop_front();
        }
        self.records.push_back(record);
    }

    /// The consecutive pairs whose keys differ — the cache-miss
    /// diagnoses (A2).
    fn differing_pairs(&self) -> Vec<(&PreimageRecord, &PreimageRecord)> {
        self.records
            .iter()
            .zip(self.records.iter().skip(1))
            .filter(|(older, newer)| older.key != newer.key)
            .collect()
    }
}

/// Folds every `key_preimage` event under `<cache>/journals` (ascending
/// build-id order, so the ring order is chronological) into the per-action
/// rings. Returns the journal count and the fold.
fn read_rings(cache_dir: &Path) -> (usize, BTreeMap<String, PreimageRing>) {
    let mut rings: BTreeMap<String, PreimageRing> = BTreeMap::new();
    let mut journals = 0usize;
    let journals_dir = cache_dir.join("journals");
    let Ok(tokens) = walk_sorted(&journals_dir) else {
        return (journals, rings);
    };
    for token in tokens {
        let path = journals_dir.join(token.as_path());
        if !path.is_file() {
            continue;
        }
        let Ok(entries) = JournalReader::read_all(&path) else {
            // An unreadable journal is skipped: the doctor answers from
            // the evidence that exists (corrupt evidence is never
            // trusted, the same discipline the build readers keep).
            continue;
        };
        journals += 1;
        for entry in entries {
            if let hbr_events::Event::KeyPreimage {
                action_id,
                key,
                preimage,
            } = entry.event
            {
                rings
                    .entry(action_id)
                    .or_default()
                    .push(PreimageRecord { key, preimage });
            }
        }
    }
    (journals, rings)
}

/// Reconstructs one recorded rendering into the typed preimage and
/// verifies it hashes to exactly the key the event carries — the doctor
/// diffs only renderings that provably round-trip (A2's fail-closed
/// discipline: anything else refuses `HBR-0921` rather than diffing a
/// guessed field).
fn reconstruct(action: &str, record: &PreimageRecord) -> CliResult<KeyPreimage> {
    let rendering = &record.preimage;
    let object = rendering
        .as_object()
        .ok_or_else(|| CliError::PreimageUnparsable {
            action: action.to_owned(),
            detail: "the rendering is not a JSON object".to_owned(),
        })?;
    let domain = object
        .get("domain")
        .and_then(serde_json::Value::as_str)
        .and_then(|text| Domain::from_str(text).ok())
        .ok_or_else(|| CliError::PreimageUnparsable {
            action: action.to_owned(),
            detail: "the domain does not parse".to_owned(),
        })?;
    let mut builder = KeyBuilder::new(domain);
    if let Some(fingerprint) = object
        .get("toolchain_fingerprint")
        .and_then(serde_json::Value::as_str)
    {
        builder = builder.toolchain_fingerprint(fingerprint);
    }
    if let Some(fingerprint) = object
        .get("sdk_fingerprint")
        .and_then(serde_json::Value::as_str)
    {
        builder = builder.sdk_fingerprint(fingerprint);
    }
    if let Some(argv) = object.get("argv").and_then(serde_json::Value::as_array) {
        for (index, element) in argv.iter().enumerate() {
            let kind = element.get("kind").and_then(serde_json::Value::as_str);
            let token = match kind {
                Some("lit") => element
                    .get("value")
                    .and_then(serde_json::Value::as_str)
                    .map(ArgToken::lit),
                Some("path") => element
                    .get("token")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|text| PathToken::from_str(text).ok())
                    .map(ArgToken::Path),
                Some("cas") => element
                    .get("digest")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|text| Digest::from_str(text).ok())
                    .map(ArgToken::Cas),
                Some("output_slot") => element
                    .get("slot")
                    .and_then(serde_json::Value::as_u64)
                    .map(|slot| ArgToken::OutputSlot(u32::try_from(slot).unwrap_or(u32::MAX))),
                _ => None,
            };
            let Some(token) = token else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: format!("argv[{index}] is not a typed element"),
                });
            };
            builder = builder.arg(token);
        }
    }
    if let Some(inputs) = object.get("inputs").and_then(serde_json::Value::as_array) {
        for input in inputs {
            let token = input.get("token").and_then(serde_json::Value::as_str);
            let digest = input.get("digest").and_then(serde_json::Value::as_str);
            let (Some(token), Some(digest)) = (token, digest) else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: "an input is not a (token, digest) pair".to_owned(),
                });
            };
            let Ok(token) = PathToken::from_str(token) else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: format!("the input token {token} does not parse"),
                });
            };
            let Ok(digest) = Digest::from_str(digest) else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: "an input digest does not parse".to_owned(),
                });
            };
            builder = builder.input(token, digest);
        }
    }
    if let Some(settings) = object
        .get("settings")
        .and_then(serde_json::Value::as_object)
    {
        for (key, value) in settings {
            let Some(value) = value.as_str() else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: format!("the setting {key} is not a string"),
                });
            };
            builder = builder.setting(key.clone(), value);
        }
    }
    let mut preimage = builder.build();
    if let Some(dep_outputs) = object
        .get("dep_outputs")
        .and_then(serde_json::Value::as_array)
    {
        let mut outputs = Vec::new();
        for output in dep_outputs {
            let producer = output.get("action").and_then(serde_json::Value::as_str);
            let slot = output.get("slot").and_then(serde_json::Value::as_u64);
            let digest = output.get("digest").and_then(serde_json::Value::as_str);
            let (Some(producer), Some(slot), Some(digest)) = (producer, slot, digest) else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: "a dep output is not an (action, slot, digest) triple".to_owned(),
                });
            };
            let Ok(digest) = Digest::from_str(digest) else {
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: "a dep output digest does not parse".to_owned(),
                });
            };
            outputs.push(DepOutput::new(
                producer,
                u32::try_from(slot).unwrap_or(u32::MAX),
                digest,
            ));
        }
        preimage = preimage.with_dep_outputs(outputs);
    }
    // The reconstruction integrity check: the rendering must hash to the
    // recorded key. A rendering that moved under its key is damaged
    // evidence; the doctor refuses it (never a guessed field).
    let rebuilt = preimage.key().to_string();
    let recorded = ActionKey::from_str(&record.key)
        .map_err(|_| CliError::PreimageUnparsable {
            action: action.to_owned(),
            detail: "the recorded key text does not parse".to_owned(),
        })?
        .to_string();
    if rebuilt != recorded {
        return Err(CliError::PreimageUnparsable {
            action: action.to_owned(),
            detail: "the rendering hashes to a different key than the event carries".to_owned(),
        });
    }
    Ok(preimage)
}

/// The first differing field between two reconstructed preimages, as the
/// report's `field`/`detail` pair (A2). Identical renderings produce
/// `None` — but the caller only diffs pairs whose KEYS differ, so the
/// field is always named.
fn differing_field(older: &KeyPreimage, newer: &KeyPreimage) -> Option<(String, String)> {
    older
        .explain_diff(newer)
        .map(|diff| (diff.field.to_string(), diff.detail))
}

/// True when the text renders as an absolute path (the A.6 exclusion
/// shape). `~` is host-relative by convention and also refuses; the
/// hermetic tokens are `@`-anchored and never match.
fn is_absolute_leak(text: &str) -> bool {
    text.starts_with('/') || text.starts_with('~')
}

/// Scans one recorded rendering for absolute-path leakage (A4) and
/// returns one typed `HBR-0920` diagnostic per finding, naming the argv
/// index or the setting key.
fn scan_leaks(action: &str, rendering: &serde_json::Value) -> Vec<(Diagnostic, serde_json::Value)> {
    let mut findings = Vec::new();
    let Some(object) = rendering.as_object() else {
        return findings;
    };
    if let Some(argv) = object.get("argv").and_then(serde_json::Value::as_array) {
        for (index, element) in argv.iter().enumerate() {
            let value = element.get("value").and_then(serde_json::Value::as_str);
            let Some(value) = value else {
                continue;
            };
            if is_absolute_leak(value) {
                let diagnostic = Diagnostic::new(
                    Code::new(codes::PREIMAGE_LEAK),
                    format!(
                        "key preimage for {action} leaks an absolute path at argv[{index}]: {value}"
                    ),
                    "rewrite the producer's argv against the worktree root through the \
                     sanctioned KeyRewriter seam (hbr-cas) so only @repo/@cas/@sdk/\
                     @toolchain-anchored tokens enter a key; the preimage contract (A.6) \
                     admits no absolute paths",
                )
                .with_context("action", action)
                .with_context("field", format!("argv[{index}]"))
                .with_context("path", value);
                findings.push((
                    diagnostic.clone(),
                    serde_json::json!({
                        "action": action,
                        "code": format!("HBR-{:04}", codes::PREIMAGE_LEAK),
                        "field": format!("argv[{index}]"),
                        "path": value,
                        "message": diagnostic.message(),
                        "remediation": diagnostic.remediation(),
                    }),
                ));
            }
        }
    }
    if let Some(settings) = object
        .get("settings")
        .and_then(serde_json::Value::as_object)
    {
        for (key, value) in settings {
            let Some(value) = value.as_str() else {
                continue;
            };
            if is_absolute_leak(value) {
                let diagnostic = Diagnostic::new(
                    Code::new(codes::PREIMAGE_LEAK),
                    format!("key preimage for {action} leaks an absolute path at settings[{key}]: {value}"),
                    "move the absolute path out of the key-affecting setting: settings are \
                     sorted key-affecting facts (A.6), a worktree-rooted location belongs in \
                     a rewritten argv token, not in a setting value",
                )
                .with_context("action", action)
                .with_context("field", format!("settings[{key}]"))
                .with_context("path", value);
                findings.push((
                    diagnostic.clone(),
                    serde_json::json!({
                        "action": action,
                        "code": format!("HBR-{:04}", codes::PREIMAGE_LEAK),
                        "field": format!("settings[{key}]"),
                        "path": value,
                        "message": diagnostic.message(),
                        "remediation": diagnostic.remediation(),
                    }),
                ));
            }
        }
    }
    findings
}

/// `hobereau cache doctor` (HM-109 A2/A4): the cache-miss diagnosis over
/// the recorded journals. The JSON carries `{command, subcommand,
/// journals, preimages, actions, ring_capacity, diffs, leaks, clean}`;
/// the exit maps to 1 when a leak was found (the hermeticity defect) and
/// stays 0 for a clean scan — a differing preimage field between
/// consecutive keys is the NORMAL miss shape, the diagnosis exists to
/// name it, not to fail it.
///
/// # Errors
///
/// [`CliError::PreimageUnparsable`] when a recorded rendering does not
/// reconstruct to its key.
pub fn cache_doctor(pipeline: &Pipeline) -> CliResult<serde_json::Value> {
    let (journals, rings) = read_rings(&pipeline.cache_dir);
    let mut diffs: Vec<serde_json::Value> = Vec::new();
    let mut leaks: Vec<serde_json::Value> = Vec::new();
    let mut preimage_count = 0usize;
    for (action, ring) in &rings {
        preimage_count += ring.records.len();
        // A4 first: every recorded rendering is scanned, leak or not.
        for record in &ring.records {
            for (_diagnostic, finding) in scan_leaks(action, &record.preimage) {
                leaks.push(finding);
            }
        }
        // A2: consecutive differing keys, diagnosed through the real
        // `explain_diff`.
        for (older, newer) in ring.differing_pairs() {
            let older_preimage = reconstruct(action, older)?;
            let newer_preimage = reconstruct(action, newer)?;
            let Some((field, detail)) = differing_field(&older_preimage, &newer_preimage) else {
                // The keys differ but the renderings do not: impossible
                // for intact evidence (the key hashes the rendering) —
                // refuse rather than emit an empty diagnosis.
                return Err(CliError::PreimageUnparsable {
                    action: action.to_owned(),
                    detail: "the keys differ but the renderings reconstruct identically".to_owned(),
                });
            };
            diffs.push(serde_json::json!({
                "action": action,
                "from_key": older.key,
                "to_key": newer.key,
                "field": field,
                "detail": detail,
            }));
        }
    }
    let clean = leaks.is_empty();
    Ok(serde_json::json!({
        "command": "cache",
        "subcommand": "doctor",
        "journals": journals,
        "preimages": preimage_count,
        "actions": rings.len(),
        "ring_capacity": RING_CAPACITY,
        "diffs": diffs,
        "leaks": leaks,
        "clean": clean,
    }))
}
