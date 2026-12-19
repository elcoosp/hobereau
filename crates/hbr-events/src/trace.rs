//! The Perfetto / Chrome Trace Event exporter (HM-11 A3): a journal
//! becomes a deterministic, schema-valid Trace Event Format document with
//! worker lanes per action and dependency flow events.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::error::EventsError;
use crate::event::Event;
use crate::journal::Entry;

/// The process id every exported trace event carries: one build is one
/// trace process.
const TRACE_PID: u64 = 1;

/// The lane id of events that carry no action (build-level events).
const BUILD_LANE: u64 = 0;

/// The phase letters the exporter emits (Trace Event Format).
const TRACE_PHASES: [&str; 5] = ["B", "E", "i", "s", "f"];

/// Exports journal entries as a Trace Event Format document (the JSON
/// array form, Chrome/Perfetto compatible).
///
/// Determinism (A3): the document is a pure function of the entry list.
/// Worker lanes — one trace thread per action — are assigned by sorted
/// unique action id, so the same journal always yields the same lanes;
/// build-level events share lane 0. Each `action_start`'s sorted `deps`
/// become dependency flow events (`ph: "s"` on the dependency's lane,
/// `ph: "f"` on the dependent's lane) bound by a stable flow id assigned
/// in sorted `(dependency, action)` order. The output validates against
/// the Trace Event Format schema before it is returned (A3's second half).
///
/// Timestamps are the observational `ts_ms` stamps scaled to trace
/// microseconds; nothing else is host-derived, so exports are stable
/// across runs and checkout roots.
///
/// # Errors
///
/// [`EventsError::TraceInvalid`] when the generated document fails
/// [`validate_trace`] — a bug in the exporter itself, never in the input
/// journal (unknown kinds export as `cat: "extension"` instants).
pub fn export_perfetto(entries: &[Entry]) -> Result<String, EventsError> {
    let lanes = lanes(entries);
    let starts = start_stamps(entries);
    let flows = flow_edges(entries, &starts);

    let mut trace = Vec::with_capacity(entries.len() + flows.len() * 2);
    for entry in entries {
        trace.push(trace_event(entry, &lanes));
    }
    for (index, (dependency, action)) in flows.iter().enumerate() {
        let flow_id = index_u64(index) + 1;
        if let (Some(dep_stamp), Some(dep_lane)) = (starts.get(dependency), lanes.get(dependency)) {
            trace.push(flow_event(
                "s",
                dep_stamp * 1000,
                *dep_lane,
                flow_id,
                dependency,
                action,
            ));
        }
        if let (Some(action_stamp), Some(action_lane)) = (starts.get(action), lanes.get(action)) {
            trace.push(flow_event(
                "f",
                action_stamp * 1000,
                *action_lane,
                flow_id,
                dependency,
                action,
            ));
        }
    }

    let document = Value::Array(trace).to_string();
    validate_trace(&document)?;
    Ok(document)
}

/// Validates a Trace Event Format document (the JSON array form): every
/// trace event must be an object carrying `name`, `cat`, `ph`, `ts`, `pid`
/// and `tid` with the right types, and `ph` must be one of the phases this
/// exporter uses; flow events (`s`/`f`) must carry a binding `id`.
///
/// # Errors
///
/// [`EventsError::TraceInvalid`] (`HBR-1107`) naming the first offending
/// trace event.
pub fn validate_trace(document: &str) -> Result<(), EventsError> {
    let value: Value =
        serde_json::from_str(document).map_err(|error| EventsError::TraceInvalid {
            detail: format!("the document is not valid JSON: {error}"),
        })?;
    let Value::Array(events) = value else {
        return Err(EventsError::TraceInvalid {
            detail: "the document must be a JSON array of trace events".to_owned(),
        });
    };
    for (index, event) in events.iter().enumerate() {
        let Some(object) = event.as_object() else {
            return Err(EventsError::TraceInvalid {
                detail: format!("trace event {index} is not an object"),
            });
        };
        for key in ["name", "cat", "ph"] {
            if !object.get(key).is_some_and(Value::is_string) {
                return Err(EventsError::TraceInvalid {
                    detail: format!("trace event {index} is missing string field {key:?}"),
                });
            }
        }
        let Some(phase) = object.get("ph").and_then(Value::as_str) else {
            return Err(EventsError::TraceInvalid {
                detail: format!("trace event {index} is missing string field \"ph\""),
            });
        };
        if !TRACE_PHASES.contains(&phase) {
            return Err(EventsError::TraceInvalid {
                detail: format!("trace event {index} carries unsupported ph {phase:?}"),
            });
        }
        for key in ["ts", "pid", "tid"] {
            if !object.get(key).is_some_and(Value::is_u64) {
                return Err(EventsError::TraceInvalid {
                    detail: format!("trace event {index} is missing unsigned field {key:?}"),
                });
            }
        }
        if (phase == "s" || phase == "f") && !object.contains_key("id") {
            return Err(EventsError::TraceInvalid {
                detail: format!("flow trace event {index} is missing the binding id"),
            });
        }
    }
    Ok(())
}

/// Sorted unique action ids mapped to lane numbers: lane 0 is the build
/// lane, actions follow in sorted order. Deterministic by construction.
fn lanes(entries: &[Entry]) -> BTreeMap<String, u64> {
    let mut ids: Vec<&str> = entries
        .iter()
        .filter_map(|entry| action_id_of(&entry.event))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    BTreeMap::from_iter(
        ids.into_iter()
            .enumerate()
            .map(|(index, id)| (id.to_owned(), index_u64(index) + 1)),
    )
}

/// `usize` to `u64`: cannot overflow on any supported target (u64 covers
/// every pointer width), and the unreachable overflow saturates to
/// `u64::MAX` instead of panicking inside an exporter.
fn index_u64(index: usize) -> u64 {
    u64::try_from(index).unwrap_or(u64::MAX)
}

fn action_id_of(event: &Event) -> Option<&str> {
    match event {
        Event::ActionStart { action_id, .. }
        | Event::ActionEnd { action_id, .. }
        | Event::CacheHit { action_id, .. }
        | Event::CacheMiss { action_id, .. }
        | Event::Fallback { action_id, .. }
        | Event::Diagnostic { action_id, .. }
        | Event::ActionReason { action_id, .. }
        | Event::ActionExpanded { action_id, .. }
        | Event::ToolExec { action_id, .. } => Some(action_id),
        // KeyPreimage (HM-109) is key metadata beside its action_start;
        // it rides no trace span of its own, so the Perfetto document of
        // an existing journal is unchanged by the new kind.
        Event::KeyPreimage { .. }
        | Event::BuildStart
        | Event::BuildEnd { .. }
        | Event::Phase { .. }
        | Event::ResourceSample { .. }
        | Event::Extension { .. } => None,
    }
}

/// First `action_start` stamp per action id — the anchor for flow events.
fn start_stamps(entries: &[Entry]) -> BTreeMap<String, u64> {
    let mut starts = BTreeMap::new();
    for entry in entries {
        if let Event::ActionStart { action_id, .. } = &entry.event {
            starts.entry(action_id.clone()).or_insert(entry.ts_ms);
        }
    }
    starts
}

/// Sorted `(dependency, action)` pairs, deduplicated, in journal order of
/// first appearance.
fn flow_edges(entries: &[Entry], starts: &BTreeMap<String, u64>) -> Vec<(String, String)> {
    let mut edges: Vec<(String, String)> = Vec::new();
    for entry in entries {
        if let Event::ActionStart {
            action_id, deps, ..
        } = &entry.event
        {
            for dep in deps {
                // A flow needs both endpoints to have a lane and a stamp;
                // a journal that never started the dependency has nothing
                // to draw, so the edge is skipped deterministically.
                if starts.contains_key(dep) && starts.contains_key(action_id) {
                    let edge = (dep.clone(), action_id.clone());
                    if !edges.contains(&edge) {
                        edges.push(edge);
                    }
                }
            }
        }
    }
    edges.sort();
    edges
}

fn trace_event(entry: &Entry, lanes: &BTreeMap<String, u64>) -> Value {
    let tid = action_id_of(&entry.event)
        .and_then(|id| lanes.get(id))
        .copied()
        .unwrap_or(BUILD_LANE);
    let mut object = Map::new();
    object.insert("args".to_owned(), Value::Object(args_for(&entry.event)));
    object.insert("cat".to_owned(), Value::from(cat_for(&entry.event)));
    object.insert("name".to_owned(), Value::from(entry.event.kind()));
    // `i` is the compact instant spelling of the Trace Event Format.
    object.insert("ph".to_owned(), Value::from("i"));
    object.insert("pid".to_owned(), Value::from(TRACE_PID));
    object.insert("tid".to_owned(), Value::from(tid));
    object.insert("ts".to_owned(), Value::from(entry.ts_ms * 1000));
    Value::Object(object)
}

/// The per-event `args` payload of a trace event, keyed by the event kind.
fn args_for(event: &Event) -> Map<String, Value> {
    let mut args = Map::new();
    match event {
        // KeyPreimage (HM-109) never becomes a trace event (see
        // action_id_of); the arm rides the empty BuildStart body.
        Event::BuildStart | Event::KeyPreimage { .. } => {}
        Event::BuildEnd { ok } => {
            args.insert("ok".to_owned(), Value::from(*ok));
        }
        Event::ActionStart {
            action_id,
            domain,
            key,
            deps,
        } => action_start_args(&mut args, action_id, domain, key, deps),
        Event::ActionEnd {
            action_id,
            domain,
            key,
            dur_ms,
        } => {
            args.insert("action_id".to_owned(), Value::from(action_id.clone()));
            args.insert("domain".to_owned(), Value::from(domain.clone()));
            args.insert("dur_ms".to_owned(), Value::from(*dur_ms));
            args.insert("key".to_owned(), Value::from(key.clone()));
        }
        Event::CacheHit {
            action_id,
            key,
            tier,
            cost_ms: _,
        }
        | Event::CacheMiss {
            action_id,
            key,
            tier,
        } => {
            args.insert("action_id".to_owned(), Value::from(action_id.clone()));
            args.insert("key".to_owned(), Value::from(key.clone()));
            args.insert("tier".to_owned(), Value::from(tier.as_str()));
        }
        Event::Fallback {
            action_id,
            backend,
            reason,
        } => {
            args.insert("action_id".to_owned(), Value::from(action_id.clone()));
            args.insert("backend".to_owned(), Value::from(backend.clone()));
            args.insert("reason".to_owned(), Value::from(reason.clone()));
        }
        Event::Diagnostic {
            action_id,
            code,
            message,
        } => {
            args.insert("action_id".to_owned(), Value::from(action_id.clone()));
            args.insert("code".to_owned(), Value::from(code.clone()));
            args.insert("message".to_owned(), Value::from(message.clone()));
        }
        Event::ActionReason {
            action_id,
            reason,
            detail,
            ..
        } => {
            args.insert("action_id".to_owned(), Value::from(action_id.clone()));
            args.insert("reason".to_owned(), Value::from(reason.clone()));
            args.insert("detail".to_owned(), Value::from(detail.clone()));
        }
        Event::ActionExpanded {
            action_id,
            expanded,
        } => action_expanded_args(&mut args, action_id, expanded),
        Event::ToolExec {
            action_id,
            argv_digest,
            exit,
            dur_ms,
            maxrss_kb,
        } => tool_exec_args(
            &mut args,
            action_id,
            argv_digest,
            *exit,
            *dur_ms,
            *maxrss_kb,
        ),
        Event::Phase { phase } => {
            args.insert("phase".to_owned(), Value::from(phase.clone()));
        }
        Event::ResourceSample { cpu_pct, mem_kb } => {
            args.insert("cpu_pct".to_owned(), Value::from(*cpu_pct));
            args.insert("mem_kb".to_owned(), Value::from(*mem_kb));
        }
        Event::Extension { fields, .. } => {
            args = Map::from_iter(fields.clone());
            args.remove("kind");
        }
    }
    args
}

/// The trace args of [`Event::ActionExpanded`] (extracted from `args_for`
/// to keep the match readable).
fn action_expanded_args(args: &mut Map<String, Value>, action_id: &str, expanded: &[String]) {
    args.insert("action_id".to_owned(), Value::from(action_id));
    args.insert("expanded".to_owned(), Value::from(expanded.to_vec()));
}

/// The trace args of [`Event::ActionStart`] (extracted from `args_for` to
/// keep the match readable).
fn action_start_args(
    args: &mut Map<String, Value>,
    action_id: &str,
    domain: &str,
    key: &str,
    deps: &[String],
) {
    args.insert("action_id".to_owned(), Value::from(action_id));
    args.insert("deps".to_owned(), Value::from(deps.to_vec()));
    args.insert("domain".to_owned(), Value::from(domain));
    args.insert("key".to_owned(), Value::from(key));
}

/// The trace args of [`Event::ToolExec`] (extracted from `args_for` to
/// keep the match readable).
fn tool_exec_args(
    args: &mut Map<String, Value>,
    action_id: &str,
    argv_digest: &str,
    exit: i32,
    dur_ms: u64,
    maxrss_kb: Option<u64>,
) {
    args.insert("action_id".to_owned(), Value::from(action_id));
    args.insert("argv_digest".to_owned(), Value::from(argv_digest));
    args.insert("dur_ms".to_owned(), Value::from(dur_ms));
    args.insert("exit".to_owned(), Value::from(exit));
    args.insert(
        "maxrss_kb".to_owned(),
        maxrss_kb.map_or(Value::Null, Value::from),
    );
}

/// The trace category an event kind lands in.
fn cat_for(event: &Event) -> &'static str {
    match event {
        Event::BuildStart | Event::BuildEnd { .. } => "build",
        // KeyPreimage (HM-109) never becomes a trace event (see
        // action_id_of); the category rides the action group.
        Event::ActionStart { .. }
        | Event::ActionEnd { .. }
        | Event::ActionReason { .. }
        | Event::ActionExpanded { .. }
        | Event::KeyPreimage { .. } => "action",
        Event::CacheHit { .. } | Event::CacheMiss { .. } => "cache",
        Event::Fallback { .. } => "policy",
        Event::Diagnostic { .. } => "diagnostic",
        Event::ToolExec { .. } => "tool",
        Event::Phase { .. } => "phase",
        Event::ResourceSample { .. } => "resource",
        Event::Extension { .. } => "extension",
    }
}

fn flow_event(
    phase: &str,
    ts: u64,
    tid: u64,
    flow_id: u64,
    dependency: &str,
    action: &str,
) -> Value {
    let mut args = Map::new();
    args.insert("dependency".to_owned(), Value::from(dependency));
    args.insert("action".to_owned(), Value::from(action));
    let mut object = Map::new();
    object.insert("args".to_owned(), Value::Object(args));
    object.insert("cat".to_owned(), Value::from("flow"));
    object.insert("id".to_owned(), Value::from(flow_id));
    object.insert("name".to_owned(), Value::from("depends_on"));
    object.insert("ph".to_owned(), Value::from(phase));
    object.insert("pid".to_owned(), Value::from(TRACE_PID));
    object.insert("tid".to_owned(), Value::from(tid));
    object.insert("ts".to_owned(), Value::from(ts));
    Value::Object(object)
}
