//! HM-11 T2 pins (milestones/HM-11.md): every acceptance pin is quoted
//! verbatim in the comment above the test that encodes it
//! (docs/ARCHITECTURE.md A.12 testing tiers). These tests run on Linux with
//! pure fakes — no Xcode, no real tools (§10 T2 contract).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hbr_events::{
    BuildId, CacheTier, Entry, Event, EventSink, Journal, JournalReader, RedactingSink, Redactor,
};
use serde_json::{Map, Value};

/// A scratch directory unique per test.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-events-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A capture sink recording every emitted event for assertions.
#[derive(Clone, Default)]
struct CaptureSink {
    events: Arc<Mutex<Vec<Event>>>,
}

impl CaptureSink {
    fn collected(&self) -> Vec<Event> {
        self.events.lock().expect("capture lock").clone()
    }
}

impl EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.events.lock().expect("capture lock").push(event);
    }
}

/// One of every native event kind, with deterministic payload data. The
/// `clang` action starts first and its output is then served from the
/// local CAS; `swiftc` misses, runs, and carries a dependency on `clang`
/// so the trace exporter has a flow to draw.
fn every_event() -> Vec<Event> {
    vec![
        Event::BuildStart,
        Event::ActionStart {
            action_id: "clang:App/main.o".to_owned(),
            domain: "clang".to_owned(),
            key: "hbr:v1:clang:bb".to_owned(),
            deps: Vec::new(),
        },
        Event::ActionStart {
            action_id: "swiftc:App/Foo.swift".to_owned(),
            domain: "swiftc".to_owned(),
            key: "hbr:v1:swiftc:aa".to_owned(),
            deps: vec!["clang:App/main.o".to_owned()],
        },
        Event::ToolExec {
            action_id: "swiftc:App/Foo.swift".to_owned(),
            argv_digest: "blake3:11".to_owned(),
            exit: 0,
            dur_ms: 120,
            maxrss_kb: Some(4096),
        },
        Event::CacheHit {
            action_id: "clang:App/main.o".to_owned(),
            key: "hbr:v1:clang:bb".to_owned(),
            tier: CacheTier::Local,
            cost_ms: None,
        },
        Event::CacheMiss {
            action_id: "swiftc:App/Foo.swift".to_owned(),
            key: "hbr:v1:swiftc:aa".to_owned(),
            tier: CacheTier::Local,
        },
        Event::ActionEnd {
            action_id: "swiftc:App/Foo.swift".to_owned(),
            domain: "swiftc".to_owned(),
            key: "hbr:v1:swiftc:aa".to_owned(),
            dur_ms: 121,
        },
        Event::Fallback {
            action_id: "ld:App/app".to_owned(),
            backend: "peregrine".to_owned(),
            reason: "unsupported flag -interposable".to_owned(),
        },
        Event::Diagnostic {
            action_id: "swiftc:App/Foo.swift".to_owned(),
            code: "HBR-0204".to_owned(),
            message: "action panicked".to_owned(),
        },
        Event::ActionReason {
            action_id: "swiftc:App/Foo.swift".to_owned(),
            reason: "input_changed".to_owned(),
            detail: "input @repo/src/foo.swift changed: aa -> bb".to_owned(),
            token: Some("@repo/src/foo.swift".to_owned()),
            old_digest: Some("aa".to_owned()),
            new_digest: Some("bb".to_owned()),
            dep_action: None,
        },
        Event::ActionReason {
            action_id: "ld:App/app".to_owned(),
            reason: "dep_output_changed".to_owned(),
            detail: "dependency output changed: swiftc:App/Foo.swift".to_owned(),
            token: None,
            old_digest: None,
            new_digest: None,
            dep_action: Some("swiftc:App/Foo.swift".to_owned()),
        },
        Event::Phase {
            phase: "plan".to_owned(),
        },
        Event::ResourceSample {
            cpu_pct: 87.5,
            mem_kb: 1_048_576,
        },
        Event::BuildEnd { ok: true },
    ]
}

/// HM-11 A1: "Every event round-trips through NDJSON losslessly."
#[test]
fn a1_every_event_round_trips_through_ndjson_losslessly() {
    let dir = scratch("a1");
    let journal = Journal::open(&dir, &BuildId::parse("a1-build").expect("valid build id"))
        .expect("journal opens");
    for event in every_event() {
        journal.emit(event.clone());
    }
    journal.close().expect("journal drains and closes");

    let entries = JournalReader::read_all(&journal_path(&dir, "a1-build")).expect("replay");
    assert_eq!(entries.len(), every_event().len(), "no event lost");
    for (entry, event) in entries.iter().zip(every_event()) {
        assert_eq!(
            entry.event, event,
            "event must survive the NDJSON round trip"
        );
        assert_eq!(entry.build_id.as_str(), "a1-build");
        assert_eq!(entry.schema, 1);
    }
}

/// HM-11 A1 (extension carrier): an unknown kind written by a future
/// producer round-trips too — the journal is append-only and tolerant.
#[test]
fn a1_extension_events_round_trip_losslessly() {
    let mut fields = std::collections::BTreeMap::new();
    fields.insert("custom_field".to_owned(), Value::from(42));
    fields.insert("nested".to_owned(), Value::from(Map::new()));
    let event = Event::Extension {
        kind: "phase_v2".to_owned(),
        fields,
    };
    let dir = scratch("a1x");
    let journal = Journal::open(&dir, &BuildId::parse("a1x-build").expect("valid build id"))
        .expect("journal opens");
    journal.emit(event.clone());
    journal.close().expect("journal drains and closes");

    let entries = JournalReader::read_all(&journal_path(&dir, "a1x-build")).expect("replay");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].event, event, "unknown kind preserved verbatim");
}

/// HM-11 A2: "Unknown event kinds and fields are preserved and ignored by
/// older readers."
#[test]
fn a2_unknown_kinds_and_fields_are_preserved_and_ignored_by_older_readers() {
    // A line a future producer wrote: unknown kind plus unknown fields.
    let future_line = concat!(
        r#"{"schema":1,"ts_ms":50,"build_id":"a2-build","kind":"module_graph_v2","#,
        r#""nodes":7,"extra":{"deep":true}}"#
    );
    let dir = scratch("a2");
    let path = journal_path(&dir, "a2-build");
    std::fs::create_dir_all(dir.join("journals")).expect("journals dir");
    std::fs::write(&path, format!("{future_line}\n")).expect("hand-written journal");

    // The current ("older") reader must not fail, and must preserve the
    // unknown kind and every field for a newer reader.
    let entries = JournalReader::read_all(&path).expect("tolerant replay");
    assert_eq!(entries.len(), 1);
    let Event::Extension { kind, fields } = &entries[0].event else {
        panic!("unknown kind must decode into the extension carrier");
    };
    assert_eq!(kind, "module_graph_v2");
    assert_eq!(fields.get("nodes"), Some(&Value::from(7)));
    assert_eq!(
        fields.get("extra"),
        Some(&serde_json::json!({"deep": true}))
    );
    assert!(
        fields.get("schema").is_none() && fields.get("ts_ms").is_none(),
        "envelope keys never leak into the extension payload"
    );

    // A known kind carrying an unknown extra field is also tolerated: the
    // reader ignores what it does not know instead of rejecting the line.
    let extra_field_line = concat!(
        r#"{"schema":1,"ts_ms":60,"build_id":"a2-build","kind":"phase","#,
        r#""phase":"plan","future_field":"kept-on-disk"}"#
    );
    let path = journal_path(&dir, "a2-build-extra");
    std::fs::create_dir_all(dir.join("journals")).expect("journals dir");
    std::fs::write(&path, format!("{extra_field_line}\n")).expect("hand-written journal");
    let entries = JournalReader::read_all(&path).expect("tolerant replay");
    assert_eq!(
        entries[0].event,
        Event::Phase {
            phase: "plan".to_owned()
        }
    );
}

/// HM-11 A3: "The Perfetto export is deterministic and validates against
/// the Trace Event Format schema (golden)."
#[test]
fn a3_perfetto_export_is_deterministic_and_validates_against_the_schema() {
    let entries: Vec<Entry> = every_event()
        .into_iter()
        .enumerate()
        .map(|(index, event)| {
            Entry::at(
                u64::try_from(index).expect("fits") * 10,
                BuildId::parse("a3-build").expect("valid"),
                event,
            )
        })
        .collect();

    let first = hbr_events::export_perfetto(&entries).expect("exports");
    let second = hbr_events::export_perfetto(&entries).expect("exports");
    assert_eq!(first, second, "the export must be deterministic");
    hbr_events::validate_trace(&first)
        .expect("the export validates against the Trace Event Format schema");

    // Worker lanes and dependency flows are present.
    let trace: Value = serde_json::from_str(&first).expect("trace document parses");
    let events = trace.as_array().expect("trace event array");
    assert!(
        events.iter().any(|e| e["ph"] == "s" && e["cat"] == "flow"),
        "dependency flow start missing"
    );
    assert!(
        events.iter().any(|e| e["ph"] == "f" && e["cat"] == "flow"),
        "dependency flow finish missing"
    );
    let lanes: std::collections::HashSet<Value> = events.iter().map(|e| e["tid"].clone()).collect();
    assert!(lanes.len() >= 3, "worker lanes must be more than one");

    let golden = manifest_dir().join("golden/perfetto.golden.json");
    hbr_fixtures::golden_check_str(&golden, &first).expect("golden trace matches");
}

/// HM-11 A4: "Secrets registered with the redactor never appear in any sink
/// output."
#[test]
fn a4_secrets_registered_with_the_redactor_never_appear_in_any_sink_output() {
    let secret = "hunter2-classified";

    // Sink-level: a capture sink behind the redacting decorator.
    let capture = CaptureSink::default();
    let redacting = RedactingSink::new(Arc::new(capture.clone()), Redactor::of([secret]));
    redacting.emit(Event::Diagnostic {
        action_id: "swiftc:App/Foo.swift".to_owned(),
        code: "HBR-0204".to_owned(),
        message: format!("panicked while loading {secret}"),
    });
    let collected = capture.collected();
    assert_eq!(collected.len(), 1);
    let rendered = serde_json::to_string(&collected[0]).expect("event renders");
    assert!(!rendered.contains(secret), "secret leaked into sink input");

    // Journal-level: the NDJSON file on disk carries no secret either.
    let dir = scratch("a4");
    let journal = Journal::open(&dir, &BuildId::parse("a4-build").expect("valid build id"))
        .expect("journal opens");
    let redacting_journal = RedactingSink::new(Arc::new(journal), Redactor::of([secret]));
    redacting_journal.emit(Event::Diagnostic {
        action_id: "swiftc:App/Foo.swift".to_owned(),
        code: "HBR-0204".to_owned(),
        message: format!("panicked while loading {secret}"),
    });
    drop(redacting_journal);
    let bytes = std::fs::read(journal_path(&dir, "a4-build")).expect("journal read");
    let text = String::from_utf8(bytes).expect("journal is utf-8");
    assert!(
        !text.contains(secret),
        "secret leaked into the journal file"
    );
    assert!(
        text.contains("[redacted]"),
        "the redaction marker is applied"
    );

    // Export-level: the Perfetto document built from redacted entries.
    let entries = JournalReader::read_all(&journal_path(&dir, "a4-build")).expect("replay");
    let trace = hbr_events::export_perfetto(&entries).expect("exports");
    assert!(
        !trace.contains(secret),
        "secret leaked into the trace export"
    );
}

/// The journal file path for one build id inside a scratch dir (the writer
/// owns the `<cache>/journals/<build-id>.ndjson` layout).
fn journal_path(dir: &std::path::Path, build_id: &str) -> PathBuf {
    dir.join("journals").join(format!("{build_id}.ndjson"))
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(std::env!("CARGO_MANIFEST_DIR")).join("tests")
}
