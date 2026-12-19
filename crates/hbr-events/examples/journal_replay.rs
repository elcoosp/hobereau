//! HM-11 demo (milestones/HM-11.md deliverable): the single observability
//! seam exercised end-to-end on Linux with pure fakes — a scripted fake
//! build writes its journal, secrets are scrubbed on the way in, the
//! journal is replayed and exported as a Perfetto trace.
//!
//! Run with: `cargo run -p hbr-events --example journal_replay`

use std::path::PathBuf;
use std::sync::Arc;

use hbr_events::{
    BuildId, CacheTier, Event, EventSink, Journal, JournalReader, RedactingSink, Redactor,
};

fn main() {
    let cache = std::env::temp_dir().join(format!("hbr-events-example-{}", std::process::id()));
    let build_id = BuildId::now();
    let journal = Arc::new(Journal::open(&cache, &build_id).expect("journal opens"));
    println!("journal: {}", journal.path().display());

    // The redactor wraps the journal: registered secrets never reach any
    // sink output (HM-11 A4; the seam HM-79's credential types will use).
    let secret = "classical-token-1234";
    let journal_sink: Arc<dyn EventSink> = journal.clone();
    let sink: Arc<dyn EventSink> =
        Arc::new(RedactingSink::new(journal_sink, Redactor::of([secret])));

    // A scripted fake build (no real tools, §10): plan → two compiles
    // (clang cached, swiftc run) → link with a fallback → done.
    sink.emit(Event::BuildStart);
    sink.emit(Event::Phase {
        phase: "plan".to_owned(),
    });
    sink.emit(Event::ActionStart {
        action_id: "clang:src/main.o".to_owned(),
        domain: "clang".to_owned(),
        key: "hbr:v1:clang:aa".to_owned(),
        deps: Vec::new(),
    });
    sink.emit(Event::CacheHit {
        action_id: "clang:src/main.o".to_owned(),
        key: "hbr:v1:clang:aa".to_owned(),
        tier: CacheTier::Local,
        cost_ms: None,
    });
    sink.emit(Event::ActionStart {
        action_id: "swiftc:src/App.swift".to_owned(),
        domain: "swiftc".to_owned(),
        key: "hbr:v1:swiftc:bb".to_owned(),
        deps: vec!["clang:src/main.o".to_owned()],
    });
    sink.emit(Event::CacheMiss {
        action_id: "swiftc:src/App.swift".to_owned(),
        key: "hbr:v1:swiftc:bb".to_owned(),
        tier: CacheTier::Local,
    });
    sink.emit(Event::ToolExec {
        action_id: "swiftc:src/App.swift".to_owned(),
        argv_digest: "blake3:cc".to_owned(),
        exit: 0,
        dur_ms: 210,
        maxrss_kb: Some(65_536),
    });
    sink.emit(Event::ActionEnd {
        action_id: "swiftc:src/App.swift".to_owned(),
        domain: "swiftc".to_owned(),
        key: "hbr:v1:swiftc:bb".to_owned(),
        dur_ms: 212,
    });
    sink.emit(Event::Fallback {
        action_id: "ld:build/app".to_owned(),
        backend: "ld64".to_owned(),
        reason: "the peregrine probe refused the unsupported -interposable flag".to_owned(),
    });
    sink.emit(Event::Diagnostic {
        action_id: "swiftc:src/App.swift".to_owned(),
        code: "HBR-1102".to_owned(),
        message: format!("warning: env token {secret} seen outside the whitelist"),
    });
    sink.emit(Event::ResourceSample {
        cpu_pct: 62.5,
        mem_kb: 1_572_864,
    });
    sink.emit(Event::BuildEnd { ok: true });

    // Drop the redacting wrapper (it holds an Arc of the journal), then
    // close the journal: the MPSC drains and the file is complete.
    drop(sink);
    Arc::try_unwrap(journal)
        .expect("the redacting wrapper was the last other clone")
        .close()
        .expect("journal drains and closes");

    // Replay: every event round-trips losslessly (HM-11 A1), and the
    // diagnostic above comes back redacted.
    let entries =
        JournalReader::read_all(&journal_file(&cache, build_id.as_str())).expect("replay");
    println!("\nreplayed {} entries:", entries.len());
    for entry in &entries {
        println!(
            "  {:>6} ms  {}",
            entry.ts_ms % 100_000,
            summarize(&entry.event)
        );
    }

    // Export the build as a Perfetto trace and validate the document.
    let trace = hbr_events::export_perfetto(&entries).expect("trace exports");
    hbr_events::validate_trace(&trace).expect("the export validates against the schema");
    let trace_path = cache.join("trace.json");
    std::fs::write(&trace_path, &trace).expect("trace writes");
    println!(
        "\nperfetto trace: {} ({} trace events, schema-valid)",
        trace_path.display(),
        trace.matches("\"ph\"").count()
    );
}

/// One-line human summary of a replayed event (the demo's rendering, not
/// the machine schema).
fn summarize(event: &Event) -> String {
    match event {
        Event::BuildStart => "build begins".to_owned(),
        Event::BuildEnd { ok } => format!("build ends (ok={ok})"),
        Event::Phase { phase } => format!("phase {phase}"),
        Event::ActionStart {
            action_id, deps, ..
        } => {
            format!("action {action_id} starts ({} deps)", deps.len())
        }
        Event::ActionEnd {
            action_id, dur_ms, ..
        } => {
            format!("action {action_id} ends after {dur_ms} ms")
        }
        Event::CacheHit {
            action_id, tier, ..
        } => {
            format!("action {action_id} served from the {tier} cache")
        }
        Event::CacheMiss {
            action_id, tier, ..
        } => {
            format!("action {action_id} misses the {tier} cache")
        }
        Event::Fallback {
            action_id,
            backend,
            reason,
        } => format!("action {action_id} falls back to {backend}: {reason}"),
        Event::Diagnostic { code, message, .. } => format!("diagnostic {code}: {message}"),
        Event::ActionReason {
            action_id, detail, ..
        } => format!("action {action_id} runs because: {detail}"),
        Event::ActionExpanded {
            action_id,
            expanded,
        } => format!("action {action_id} expands into {} actions", expanded.len()),
        Event::KeyPreimage { action_id, key, .. } => {
            format!("action {action_id} journals its key preimage for {key}")
        }
        Event::ToolExec {
            action_id,
            argv_digest,
            exit,
            dur_ms,
            maxrss_kb,
        } => format!(
            "tool for {action_id} exited {exit} after {dur_ms} ms (argv {argv_digest}, maxrss {maxrss_kb:?} KiB)"
        ),
        Event::ResourceSample { cpu_pct, mem_kb } => {
            format!("resource sample: cpu {cpu_pct}% mem {mem_kb} KiB")
        }
        Event::Extension { kind, fields } => {
            format!("extension {kind} with {} fields", fields.len())
        }
    }
}

fn journal_file(cache: &std::path::Path, build_id: &str) -> PathBuf {
    cache.join("journals").join(format!("{build_id}.ndjson"))
}
