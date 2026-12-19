//! The versioned [`Event`] model (ADR-0007): one enum for everything
//! observable, serialized as an internally tagged JSON object with unknown
//! kinds and fields preserved (HM-11 A2).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::error::EventsError;

/// The JSON object key carrying the event kind tag. Reserved: producers
/// cannot put it into [`Event::Extension`] fields (the reader strips it
/// before building the extension payload).
pub(crate) const KIND_KEY: &str = "kind";

/// Where a cached action's output came from. The string form is the
/// journal wire value; the set is additive (append-only schema), so newer
/// producers may introduce tiers an older reader rejects with
/// [`EventsError::EventInvalid`] — the line itself stays on disk untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheTier {
    /// The local on-disk CAS (`<cache>/cas/v1`).
    Local,
    /// A remote cache backend (lands with hbr-remote, HM-97+).
    Remote,
}

impl CacheTier {
    /// The wire string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            CacheTier::Local => "local",
            CacheTier::Remote => "remote",
        }
    }
}

impl fmt::Display for CacheTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl CacheTier {
    /// Parses the wire string.
    ///
    /// # Errors
    ///
    /// [`EventsError::EventInvalid`] when the text is not a known tier.
    pub fn parse(text: &str) -> Result<Self, EventsError> {
        match text {
            "local" => Ok(CacheTier::Local),
            "remote" => Ok(CacheTier::Remote),
            other => Err(EventsError::EventInvalid {
                detail: format!("unknown cache tier {other:?}"),
            }),
        }
    }
}

/// One observable build occurrence. The set of native kinds is the HM-11
/// superset of the v1 journal schema (docs/archive/ARCHITECTURE-v1.md §9):
/// `build_start`/`build_end`, `action_start`/`action_end`,
/// `cache_hit`/`cache_miss` with tier, `fallback`, `diagnostic`,
/// `tool_exec` (argv digest, exit, duration, max rss), `phase` and
/// `resource_sample`. Every kind serializes under its `snake_case` name in
/// the `kind` field.
///
/// Foreign kinds — written by future producers, or forwarded from other
/// observability systems — ride in [`Event::Extension`], whose fields are
/// preserved verbatim in both directions (A2). Wall-clock time never lives
/// inside an event: it is stamped once per entry by the journal envelope
/// (`ts_ms`), and build ids carry it only in the time-sortable form (see
/// [`crate::BuildId::now`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A build started.
    BuildStart,
    /// A build ended; `ok` summarizes the verdict.
    BuildEnd {
        /// `true` when every action was cached, ran or was skipped
        /// cleanly.
        ok: bool,
    },
    /// An action is about to run (or was just decided to run). Carries the
    /// sorted dependency ids so traces can draw dependency flows.
    ActionStart {
        /// The action this event is about.
        action_id: String,
        /// The producer domain (e.g. `swiftc`).
        domain: String,
        /// The action key, `hbr:v1:<domain>:<blake3-hex>`.
        key: String,
        /// Sorted ids of the actions this one depends on (may be empty).
        deps: Vec<String>,
    },
    /// An action finished successfully.
    ActionEnd {
        /// The action this event is about.
        action_id: String,
        /// The producer domain (e.g. `swiftc`).
        domain: String,
        /// The action key.
        key: String,
        /// Observed duration of the action, milliseconds.
        dur_ms: u64,
    },
    /// The action's output came from a cache; `run` was never called.
    CacheHit {
        /// The action this event is about.
        action_id: String,
        /// The action key that hit.
        key: String,
        /// Which cache tier served the output.
        tier: CacheTier,
        /// The recorded cost of this action's last real run (HM-64 A2:
        /// "Time saved by cache equals the sum of recorded `cost_ms`
        /// of hit actions"), stamped by the producer when it knows the
        /// history. `None` when the producer has no recorded cost — the
        /// schema change is additive (HM-11's journal schema evolves
        /// additively only); readers of older journals see `None`.
        cost_ms: Option<u64>,
    },
    /// The action's key is not in the cache; it will run.
    CacheMiss {
        /// The action this event is about.
        action_id: String,
        /// The action key that missed.
        key: String,
        /// Which cache tier was consulted.
        tier: CacheTier,
    },
    /// A tool fell back from its preferred backend; the reason names why
    /// (journaled fallback reasons, A.6 Linkers contract).
    Fallback {
        /// The action this event is about.
        action_id: String,
        /// The backend that was chosen (e.g. `ld64`).
        backend: String,
        /// The reason the preferred backend was refused.
        reason: String,
    },
    /// A diagnostic surfaced during the build; `code` is the HBR code.
    Diagnostic {
        /// The action this event is about (may be empty for build-wide
        /// diagnostics).
        action_id: String,
        /// The registered HBR code, e.g. `HBR-0204`.
        code: String,
        /// The rendered diagnostic message.
        message: String,
    },
    /// Why an executed action ran (HM-15 A3: "Every executed action carries
    /// a Reason; `InputChanged` names the token and both digests."). Emitted
    /// for every action the scheduler executes, never for cached ones.
    /// The `reason` field carries the [`crate`] kind tag (`first_build`,
    /// `input_changed`, `argv_changed`, `toolchain_changed`,
    /// `dep_output_changed`, `manifest_miss`, `cache_miss`, `forced`); the
    /// detail fields are filled per reason and absent otherwise.
    ActionReason {
        /// The action this event is about.
        action_id: String,
        /// The reason kind tag (see above).
        reason: String,
        /// The human-readable rendering of the reason.
        detail: String,
        /// For `input_changed`: the changed input token.
        token: Option<String>,
        /// For `input_changed`: the digest the previous record held.
        old_digest: Option<String>,
        /// For `input_changed`: the digest the current build computed.
        new_digest: Option<String>,
        /// For `dep_output_changed`: the producer whose output digest
        /// changed.
        dep_action: Option<String>,
    },
    /// An expansion point settled and expanded into new actions (HM-41):
    /// the dynamic graph grew. Emitted once per expansion point whose
    /// batch validated; the `expanded` ids are sorted.
    ActionExpanded {
        /// The expansion point that settled.
        action_id: String,
        /// The sorted ids of the actions the graph gained.
        expanded: Vec<String>,
    },
    /// The typed key preimage behind one executed action's key (HM-109):
    /// the `KeyPreimage` `explain` rendering, journaled on the
    /// run path right after its `action_start`. The cache-miss doctor
    /// folds these into a bounded ring per action id and names the
    /// differing preimage field between consecutive keys (HM-109 A2) and
    /// any absolute-path leakage with the argv index (HM-109 A4).
    KeyPreimage {
        /// The action this event is about.
        action_id: String,
        /// The action key the preimage hashes to
        /// (`hbr:v1:<domain>:<blake3-hex>`).
        key: String,
        /// The preimage rendering — a JSON object with the schema
        /// version, domain, toolchain/SDK fingerprints, typed argv, sorted
        /// inputs, settings and dependency output digests, exactly as the
        /// hbr-cas `explain` rendering lays them out. A non-object payload
        /// fails the read side with [`EventsError::PreimageInvalid`].
        preimage: serde_json::Value,
    },
    /// One tool invocation observed through the driver seam.
    ToolExec {
        /// The action that invoked the tool.
        action_id: String,
        /// The BLAKE3 digest of the tool argv (the argv itself never
        /// enters the event; P1 hermeticity).
        argv_digest: String,
        /// The tool's exit status (`-1` marks "no exit observed").
        exit: i32,
        /// Observed duration, milliseconds.
        dur_ms: u64,
        /// Peak resident set size in KiB, when the platform reports it.
        maxrss_kb: Option<u64>,
    },
    /// A pipeline phase boundary (`plan`, `compile`, `link`, …).
    Phase {
        /// The phase name.
        phase: String,
    },
    /// A resource sample taken during the build (observational only).
    ///
    /// JSON cannot represent NaN or infinities: producers must pass finite
    /// values, and a non-finite sample fails the read side with
    /// [`EventsError::EventInvalid`].
    ResourceSample {
        /// CPU utilization percent, 0.0-100.0.
        cpu_pct: f64,
        /// Resident memory, KiB.
        mem_kb: u64,
    },
    /// An event whose kind this schema version does not know. The fields
    /// map preserves everything the producer wrote except the `kind` tag
    /// itself, so a newer reader can recover the full payload (A2). The
    /// journal round-trips extensions losslessly (A1).
    Extension {
        /// The unknown kind string.
        kind: String,
        /// The preserved payload fields (never contains `kind`).
        fields: BTreeMap<String, Value>,
    },
}

/// The shared `action_id`/`key`/`tier` map the cache events serialize
/// under (extracted to keep each match arm within the line budget).
fn cache_map(action_id: &str, key: &str, tier: CacheTier) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("action_id".to_owned(), Value::from(action_id.to_owned()));
    map.insert("key".to_owned(), Value::from(key.to_owned()));
    map.insert("tier".to_owned(), Value::from(tier.as_str()));
    map
}

impl Event {
    /// The kind tag this event serializes under.
    #[must_use]
    pub fn kind(&self) -> &str {
        match self {
            Event::BuildStart => "build_start",
            Event::BuildEnd { .. } => "build_end",
            Event::ActionStart { .. } => "action_start",
            Event::ActionEnd { .. } => "action_end",
            Event::CacheHit { .. } => "cache_hit",
            Event::CacheMiss { .. } => "cache_miss",
            Event::Fallback { .. } => "fallback",
            Event::Diagnostic { .. } => "diagnostic",
            Event::ActionReason { .. } => "action_reason",
            Event::ActionExpanded { .. } => "action_expanded",
            Event::KeyPreimage { .. } => "key_preimage",
            Event::ToolExec { .. } => "tool_exec",
            Event::Phase { .. } => "phase",
            Event::ResourceSample { .. } => "resource_sample",
            Event::Extension { kind, .. } => kind,
        }
    }

    /// Every kind tag this schema version knows, in variant order
    /// (HM-117: the events reference page is generated from this list, so
    /// a new variant's kind cannot escape the docs). Each tag is derived
    /// from a constructed event through [`Event::kind`] — the same match
    /// arm the serializer uses — so the list cannot drift from the wire
    /// form. `Extension` is the unknown-kind bucket by definition and is
    /// never listed.
    #[must_use]
    pub fn known_kinds() -> Vec<String> {
        let events = [
            Event::BuildStart,
            Event::BuildEnd { ok: true },
            Event::ActionStart {
                action_id: String::new(),
                domain: String::new(),
                key: String::new(),
                deps: Vec::new(),
            },
            Event::ActionEnd {
                action_id: String::new(),
                domain: String::new(),
                key: String::new(),
                dur_ms: 0,
            },
            Event::CacheHit {
                action_id: String::new(),
                key: String::new(),
                tier: CacheTier::Local,
                cost_ms: None,
            },
            Event::CacheMiss {
                action_id: String::new(),
                key: String::new(),
                tier: CacheTier::Local,
            },
            Event::Fallback {
                action_id: String::new(),
                backend: String::new(),
                reason: String::new(),
            },
            Event::Diagnostic {
                action_id: String::new(),
                code: String::new(),
                message: String::new(),
            },
            Event::ActionReason {
                action_id: String::new(),
                reason: String::new(),
                detail: String::new(),
                token: None,
                old_digest: None,
                new_digest: None,
                dep_action: None,
            },
            Event::ActionExpanded {
                action_id: String::new(),
                expanded: Vec::new(),
            },
            Event::KeyPreimage {
                action_id: String::new(),
                key: String::new(),
                preimage: Value::Null,
            },
            Event::ToolExec {
                action_id: String::new(),
                argv_digest: String::new(),
                exit: 0,
                dur_ms: 0,
                maxrss_kb: None,
            },
            Event::Phase {
                phase: String::new(),
            },
            Event::ResourceSample {
                cpu_pct: 0.0,
                mem_kb: 0,
            },
        ];
        events.iter().map(Event::kind).map(str::to_owned).collect()
    }

    /// Renders the event as the tagged JSON object (`kind` plus fields).
    /// The map is a `serde_json::Map`, which serializes keys in sorted
    /// order — the wire form is golden-stable.
    #[must_use]
    pub fn to_map(&self) -> Map<String, Value> {
        let mut map = match self {
            Event::BuildStart => Map::new(),
            Event::BuildEnd { ok } => single("ok", Value::from(*ok)),
            Event::ActionStart {
                action_id,
                domain,
                key,
                deps,
            } => action_start_map(action_id, domain, key, deps),
            Event::ActionEnd {
                action_id,
                domain,
                key,
                dur_ms,
            } => {
                let mut map = identity(action_id, domain, key);
                map.insert("dur_ms".to_owned(), Value::from(*dur_ms));
                map
            }
            Event::CacheHit {
                action_id,
                key,
                tier,
                cost_ms,
            } => {
                let mut map = cache_map(action_id, key, *tier);
                // Additive field (HM-64 A2): the recorded cost of the
                // hit's last real run, when the producer knows it.
                if let Some(cost_ms) = cost_ms {
                    map.insert("cost_ms".to_owned(), Value::from(*cost_ms));
                }
                map
            }
            Event::CacheMiss {
                action_id,
                key,
                tier,
            } => cache_map(action_id, key, *tier),
            Event::Fallback {
                action_id,
                backend,
                reason,
            } => fallback_map(action_id, backend, reason),
            Event::Diagnostic {
                action_id,
                code,
                message,
            } => diagnostic_map(action_id, code, message),
            Event::ActionReason {
                action_id,
                reason,
                detail,
                token,
                old_digest,
                new_digest,
                dep_action,
            } => action_reason_map(
                action_id,
                reason,
                detail,
                token.as_deref(),
                old_digest.as_deref(),
                new_digest.as_deref(),
                dep_action.as_deref(),
            ),
            Event::ActionExpanded {
                action_id,
                expanded,
            } => action_expanded_map(action_id, expanded),
            Event::KeyPreimage {
                action_id,
                key,
                preimage,
            } => {
                let mut map = Map::new();
                map.insert("action_id".to_owned(), Value::from(action_id.clone()));
                map.insert("key".to_owned(), Value::from(key.clone()));
                map.insert("preimage".to_owned(), preimage.clone());
                map
            }
            Event::ToolExec {
                action_id,
                argv_digest,
                exit,
                dur_ms,
                maxrss_kb,
            } => {
                let mut map = Map::new();
                map.insert("action_id".to_owned(), Value::from(action_id.clone()));
                map.insert("argv_digest".to_owned(), Value::from(argv_digest.clone()));
                map.insert("dur_ms".to_owned(), Value::from(*dur_ms));
                map.insert("exit".to_owned(), Value::from(*exit));
                map.insert(
                    "maxrss_kb".to_owned(),
                    maxrss_kb.map_or(Value::Null, Value::from),
                );
                map
            }
            Event::Phase { phase } => single("phase", Value::from(phase.clone())),
            Event::ResourceSample { cpu_pct, mem_kb } => {
                let mut map = Map::new();
                map.insert("cpu_pct".to_owned(), Value::from(*cpu_pct));
                map.insert("mem_kb".to_owned(), Value::from(*mem_kb));
                map
            }
            Event::Extension { fields, .. } => Map::from_iter(fields.clone()),
        };
        // Fields never carry the reserved kind tag (the reader strips it;
        // producers cannot rebuild it through this enum). Sorted-map
        // serialization keeps the wire form stable.
        map.insert(KIND_KEY.to_owned(), Value::from(self.kind()));
        map
    }

    /// Builds an event from the tagged JSON object (the `kind` field names
    /// the variant). Unknown kinds decode into [`Event::Extension`] with
    /// every field preserved (A2); known kinds ignore unknown extra fields
    /// instead of rejecting the line.
    ///
    /// # Errors
    ///
    /// [`EventsError::EventInvalid`] when the map has no `kind` tag, or a
    /// known kind's required field is missing or has the wrong JSON type.
    pub fn try_from_map(map: &Map<String, Value>) -> Result<Self, EventsError> {
        let Some(kind) = map.get(KIND_KEY).and_then(Value::as_str) else {
            return Err(EventsError::EventInvalid {
                detail: "missing kind tag".to_owned(),
            });
        };
        match kind {
            "build_start" => Ok(Event::BuildStart),
            "build_end" => Ok(Event::BuildEnd {
                ok: get_bool(map, "ok")?,
            }),
            "action_start" => Ok(Event::ActionStart {
                action_id: get_str(map, "action_id")?,
                domain: get_str(map, "domain")?,
                key: get_str(map, "key")?,
                deps: map.get("deps").map_or(Ok(Vec::new()), deps_from_value)?,
            }),
            "action_end" => Ok(Event::ActionEnd {
                action_id: get_str(map, "action_id")?,
                domain: get_str(map, "domain")?,
                key: get_str(map, "key")?,
                dur_ms: get_u64(map, "dur_ms")?,
            }),
            "cache_hit" => Ok(Event::CacheHit {
                action_id: get_str(map, "action_id")?,
                key: get_str(map, "key")?,
                tier: get_tier(map)?,
                // Additive field (HM-64 A2): absent in older journals.
                cost_ms: map.get("cost_ms").and_then(serde_json::Value::as_u64),
            }),
            "cache_miss" => Ok(Event::CacheMiss {
                action_id: get_str(map, "action_id")?,
                key: get_str(map, "key")?,
                tier: get_tier(map)?,
            }),
            "fallback" => Ok(Event::Fallback {
                action_id: get_str(map, "action_id")?,
                backend: get_str(map, "backend")?,
                reason: get_str(map, "reason")?,
            }),
            "diagnostic" => Ok(Event::Diagnostic {
                action_id: get_str(map, "action_id")?,
                code: get_str(map, "code")?,
                message: get_str(map, "message")?,
            }),
            "action_reason" => Ok(Event::ActionReason {
                action_id: get_str(map, "action_id")?,
                reason: get_str(map, "reason")?,
                detail: get_str(map, "detail")?,
                token: opt_str(map, "token")?,
                old_digest: opt_str(map, "old_digest")?,
                new_digest: opt_str(map, "new_digest")?,
                dep_action: opt_str(map, "dep_action")?,
            }),
            "action_expanded" => Ok(Event::ActionExpanded {
                action_id: get_str(map, "action_id")?,
                expanded: map
                    .get("expanded")
                    .map_or(Ok(Vec::new()), deps_from_value)?,
            }),
            "key_preimage" => Ok(Event::KeyPreimage {
                action_id: get_str(map, "action_id")?,
                key: get_str(map, "key")?,
                preimage: get_preimage(map)?,
            }),
            "tool_exec" => Ok(Event::ToolExec {
                action_id: get_str(map, "action_id")?,
                argv_digest: get_str(map, "argv_digest")?,
                exit: get_i32(map, "exit")?,
                dur_ms: get_u64(map, "dur_ms")?,
                maxrss_kb: opt_u64(map, "maxrss_kb")?,
            }),
            "phase" => Ok(Event::Phase {
                phase: get_str(map, "phase")?,
            }),
            "resource_sample" => Ok(Event::ResourceSample {
                cpu_pct: get_f64(map, "cpu_pct")?,
                mem_kb: get_u64(map, "mem_kb")?,
            }),
            unknown => {
                let mut fields: Map<String, Value> = map.clone();
                fields.remove(KIND_KEY);
                Ok(Event::Extension {
                    kind: unknown.to_owned(),
                    fields: BTreeMap::from_iter(fields),
                })
            }
        }
    }
}

/// A map with one entry — the single-field variant payloads.
fn single(key: &str, value: Value) -> Map<String, Value> {
    Map::from_iter([(key.to_owned(), value)])
}

/// The wire map of [`Event::Fallback`] (extracted from
/// `Event::to_map` to keep the match readable).
fn fallback_map(action_id: &str, backend: &str, reason: &str) -> Map<String, Value> {
    Map::from_iter([
        ("action_id".to_owned(), Value::from(action_id)),
        ("backend".to_owned(), Value::from(backend)),
        ("reason".to_owned(), Value::from(reason)),
    ])
}

/// The wire map of [`Event::ActionStart`] (extracted from
/// `Event::to_map` to keep the match readable).
fn action_start_map(
    action_id: &str,
    domain: &str,
    key: &str,
    deps: &[String],
) -> Map<String, Value> {
    let mut map = identity(action_id, domain, key);
    map.insert("deps".to_owned(), Value::from(deps.to_vec()));
    map
}

/// The wire map of [`Event::ActionReason`] (extracted from
/// `Event::to_map` to keep the match readable): the three required fields
/// plus every present optional detail field.
fn action_reason_map(
    action_id: &str,
    reason: &str,
    detail: &str,
    token: Option<&str>,
    old_digest: Option<&str>,
    new_digest: Option<&str>,
    dep_action: Option<&str>,
) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("action_id".to_owned(), Value::from(action_id));
    map.insert("reason".to_owned(), Value::from(reason));
    map.insert("detail".to_owned(), Value::from(detail));
    for (key, value) in [
        ("token", token),
        ("old_digest", old_digest),
        ("new_digest", new_digest),
        ("dep_action", dep_action),
    ] {
        if let Some(value) = value {
            map.insert(key.to_owned(), Value::from(value));
        }
    }
    map
}

/// The wire map of [`Event::ActionExpanded`] (extracted from
/// `Event::to_map` to keep the match readable): the expansion point and
/// the sorted ids the graph gained.
fn action_expanded_map(action_id: &str, expanded: &[String]) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("action_id".to_owned(), Value::from(action_id));
    map.insert("expanded".to_owned(), Value::from(expanded.to_vec()));
    map
}

/// The wire map of [`Event::Diagnostic`] (extracted from `Event::to_map`
/// to keep the match readable).
fn diagnostic_map(action_id: &str, code: &str, message: &str) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("action_id".to_owned(), Value::from(action_id));
    map.insert("code".to_owned(), Value::from(code));
    map.insert("message".to_owned(), Value::from(message));
    map
}

/// The action identity every action-scoped variant carries.
fn identity(action_id: &str, domain: &str, key: &str) -> Map<String, Value> {
    Map::from_iter([
        ("action_id".to_owned(), Value::from(action_id)),
        ("domain".to_owned(), Value::from(domain)),
        ("key".to_owned(), Value::from(key)),
    ])
}

fn field_missing(key: &str) -> EventsError {
    EventsError::EventInvalid {
        detail: format!("required field {key:?} is missing"),
    }
}

fn get_str(map: &Map<String, Value>, key: &str) -> Result<String, EventsError> {
    match map.get(key) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Err(EventsError::EventInvalid {
            detail: format!("field {key:?} must be a string, got {other}"),
        }),
        None => Err(field_missing(key)),
    }
}

fn get_bool(map: &Map<String, Value>, key: &str) -> Result<bool, EventsError> {
    match map.get(key) {
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(other) => Err(EventsError::EventInvalid {
            detail: format!("field {key:?} must be a bool, got {other}"),
        }),
        None => Err(field_missing(key)),
    }
}

fn get_u64(map: &Map<String, Value>, key: &str) -> Result<u64, EventsError> {
    match map.get(key) {
        Some(value) => u64::try_from(as_i128(value, key)?).map_err(|_| EventsError::EventInvalid {
            detail: format!("field {key:?} must be a non-negative integer"),
        }),
        None => Err(field_missing(key)),
    }
}

fn get_i32(map: &Map<String, Value>, key: &str) -> Result<i32, EventsError> {
    match map.get(key) {
        Some(value) => i32::try_from(as_i128(value, key)?).map_err(|_| EventsError::EventInvalid {
            detail: format!("field {key:?} must fit a 32-bit integer"),
        }),
        None => Err(field_missing(key)),
    }
}

fn get_f64(map: &Map<String, Value>, key: &str) -> Result<f64, EventsError> {
    match map.get(key) {
        Some(Value::Number(number)) => number.as_f64().map_or_else(
            || {
                Err(EventsError::EventInvalid {
                    detail: format!("field {key:?} must be a finite number"),
                })
            },
            Ok,
        ),
        Some(other) => Err(EventsError::EventInvalid {
            detail: format!("field {key:?} must be a number, got {other}"),
        }),
        None => Err(field_missing(key)),
    }
}

fn opt_u64(map: &Map<String, Value>, key: &str) -> Result<Option<u64>, EventsError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => get_u64(map, key).map(Some),
    }
}

/// An optional string field: absent or null decodes to `None`.
fn opt_str(map: &Map<String, Value>, key: &str) -> Result<Option<String>, EventsError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => get_str(map, key).map(Some),
    }
}

fn get_tier(map: &Map<String, Value>) -> Result<CacheTier, EventsError> {
    let key = "tier";
    match map.get(key) {
        Some(Value::String(text)) => CacheTier::parse(text),
        Some(other) => Err(EventsError::EventInvalid {
            detail: format!("field {key:?} must be a string, got {other}"),
        }),
        None => Err(field_missing(key)),
    }
}

/// The `preimage` field of a `key_preimage` event (HM-109): the payload
/// must be a JSON object — the hbr-cas `explain` rendering. Anything else
/// fails closed with [`EventsError::PreimageInvalid`] (HBR-1110), the
/// code the cache-miss doctor's honesty rests on: a malformed rendering
/// is never diffed.
fn get_preimage(map: &Map<String, Value>) -> Result<Value, EventsError> {
    let key = "preimage";
    match map.get(key) {
        Some(value @ Value::Object(_)) => Ok(value.clone()),
        Some(other) => Err(EventsError::PreimageInvalid {
            detail: format!("field {key:?} must be an object, got {other}"),
        }),
        None => Err(EventsError::PreimageInvalid {
            detail: format!("field {key:?} is missing"),
        }),
    }
}

fn as_i128(value: &Value, key: &str) -> Result<i128, EventsError> {
    value.as_i64().map_or_else(
        || {
            Err(EventsError::EventInvalid {
                detail: format!("field {key:?} must be an integer, got {value}"),
            })
        },
        |number| Ok(i128::from(number)),
    )
}

fn deps_from_value(value: &Value) -> Result<Vec<String>, EventsError> {
    let Some(deps) = value.as_array() else {
        return Err(EventsError::EventInvalid {
            detail: format!("field \"deps\" must be an array, got {value}"),
        });
    };
    deps.iter()
        .map(|dep| {
            dep.as_str().map_or_else(
                || {
                    Err(EventsError::EventInvalid {
                        detail: format!("\"deps\" entries must be strings, got {dep}"),
                    })
                },
                |text| Ok(text.to_owned()),
            )
        })
        .collect()
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Value::Object(self.to_map()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(deserializer)?;
        Event::try_from_map(&map).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_render_as_snake_case_tags() {
        assert_eq!(Event::BuildStart.kind(), "build_start");
        assert_eq!(Event::BuildEnd { ok: true }.kind(), "build_end");
        assert_eq!(
            Event::Extension {
                kind: "future".to_owned(),
                fields: BTreeMap::new(),
            }
            .kind(),
            "future"
        );
    }

    #[test]
    fn serialization_is_sorted_and_tagged() {
        let map = Event::BuildEnd { ok: false }.to_map();
        let keys: Vec<&str> = map.keys().map(String::as_str).collect();
        assert_eq!(keys, ["kind", "ok"]);
        let rendered = serde_json::to_string(&Event::BuildEnd { ok: false }).expect("serializes");
        assert_eq!(rendered, r#"{"kind":"build_end","ok":false}"#);
    }

    #[test]
    fn missing_kind_is_rejected() {
        let error = Event::try_from_map(&Map::new()).expect_err("no kind");
        assert!(error.diagnostic().message().contains("missing kind tag"));
    }
}
