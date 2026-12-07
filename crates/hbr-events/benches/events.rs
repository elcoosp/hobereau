//! HM-11 event benchmarks (criterion, `sample_size(10)` per §10): the cheap
//! MPSC emit path through the journal, NDJSON serialization, and the
//! Perfetto export of a full build's journal.

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_events::{BuildId, Entry, Event, EventSink, Journal, RedactingSink, Redactor};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-events-bench-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// One plausible build event (the shape a scheduler emits per action).
fn event(action: usize) -> Event {
    Event::ActionStart {
        action_id: format!("swiftc:src/mod{action}.swift"),
        domain: "swiftc".to_owned(),
        key: format!("hbr:v1:swiftc:{action:02x}"),
        deps: vec![format!("clang:src/mod{}.o", action.wrapping_sub(1))],
    }
}

/// `count` entries with fixed timestamps (deterministic export input).
fn entries(count: usize) -> Vec<Entry> {
    (0..count)
        .map(|index| {
            Entry::at(
                u64::try_from(index).expect("fits") * 7,
                BuildId::parse("bench-build").expect("valid build id"),
                event(index),
            )
        })
        .collect()
}

fn bench_journal_emit(c: &mut Criterion) {
    let mut group = c.benchmark_group("events_journal");
    group.sample_size(10);
    group.bench_function("emit_1000_through_mpsc", |b| {
        b.iter_batched(
            || {
                let dir = scratch("emit");
                let journal = Journal::open(&dir, &BuildId::parse("bench-build").expect("valid"))
                    .expect("journal opens");
                (dir, Arc::new(journal) as Arc<dyn EventSink>)
            },
            |(_dir, sink)| {
                for action in 0..1000 {
                    sink.emit(black_box(event(action)));
                }
                // The sink is returned so the MPSC drain lands after the
                // measured span (the output drops post-timing).
                sink
            },
            criterion::BatchSize::SmallInput,
        );
    });
    group.finish();
}

fn bench_serialize(c: &mut Criterion) {
    let mut group = c.benchmark_group("events_serialize");
    group.sample_size(10);
    let fixtures = entries(1000);
    group.bench_function("ndjson_1000_entries", |b| {
        b.iter(|| {
            for entry in black_box(&fixtures) {
                let _line = serde_json::to_string(entry).expect("entry serializes");
            }
        });
    });
    group.finish();
}

fn bench_perfetto(c: &mut Criterion) {
    let mut group = c.benchmark_group("events_trace");
    group.sample_size(10);
    let fixtures = entries(1000);
    group.bench_function("export_1000_entries", |b| {
        b.iter(|| hbr_events::export_perfetto(black_box(&fixtures)).expect("exports"));
    });
    group.finish();
}

fn bench_redactor(c: &mut Criterion) {
    let mut group = c.benchmark_group("events_redactor");
    group.sample_size(10);
    let redactor = Redactor::of(["secret-token-one", "secret-token-two"]);
    let fixtures = entries(1000);
    group.bench_function("redact_1000_entries", |b| {
        b.iter(|| {
            let sink = RedactingSink::new(Arc::new(black_box(NoopSink)), redactor.clone());
            for entry in black_box(&fixtures) {
                sink.emit(entry.event.clone());
            }
        });
    });
    group.finish();
}

/// A sink that counts and drops — the cheapest possible downstream, so the
/// bench measures redaction + dispatch, not disk io.
struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: Event) {}
}

criterion_group!(
    benches,
    bench_journal_emit,
    bench_serialize,
    bench_perfetto,
    bench_redactor
);
criterion_main!(benches);
