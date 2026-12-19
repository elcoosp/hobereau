//! HM-57 performance bench: the watcher's debounce/coalesce throughput
//! (events → invalidation). A burst of events is ingested into a
//! [`Watcher`] over a scripted clock, then the settled invalidation is
//! drained. The bench measures the pure coalescing cost (no I/O) — the
//! production `NotifySource` adds the kernel event-delivery latency on
//! top, which is not the watcher's own budget.

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_daemon::watch::{FakeClock, RawEvent, RawEventKind, SourceEvent, Watcher, default_ignore};

/// Ingest a burst of `n` events for distinct files at one instant, advance
/// the clock past the debounce window, and drain the settled invalidation.
fn bench_coalesce_burst(c: &mut Criterion) {
    let n: usize = 1000;
    let events: Vec<SourceEvent> = (0..n)
        .map(|i| {
            SourceEvent::Event(RawEvent {
                relative: format!("src/file{i}.swift"),
                kind: RawEventKind::Modify,
            })
        })
        .collect();
    let mut group = c.benchmark_group("watch_coalesce");
    group.sample_size(20);
    group.bench_function(format!("burst_{n}"), |b| {
        b.iter(|| {
            let mut watcher = Watcher::new(Duration::from_millis(1), n + 1, default_ignore());
            let clock = FakeClock::pinned(Instant::now());
            let t0 = clock.current();
            for ev in black_box(&events) {
                watcher.ingest(ev.clone(), t0);
            }
            // Advance past the debounce; the burst settles into one
            // invalidation carrying every token.
            let mut after = clock;
            after.advance(Duration::from_millis(2));
            let inv = watcher.due(after.current()).expect("the burst settled");
            assert_eq!(inv.tokens.len(), n, "every token is coalesced");
            assert!(!inv.full_rescan, "a normal burst is not a flood rescan");
        });
    });
    group.finish();
}

/// The overflow path (A1) must settle immediately — never hold a full
/// rescan behind the debounce window. The bench pins that the overflow
/// emits on the first `due` without waiting.
fn bench_overflow_emits_immediately(c: &mut Criterion) {
    let mut group = c.benchmark_group("watch_coalesce");
    group.sample_size(20);
    group.bench_function("overflow_immediate", |b| {
        b.iter(|| {
            let mut watcher = Watcher::new(Duration::from_millis(50), 64, default_ignore());
            let clock = FakeClock::pinned(Instant::now());
            watcher.ingest(SourceEvent::Overflow, clock.current());
            let inv = watcher
                .due(clock.current())
                .expect("overflow emits immediately");
            assert!(inv.full_rescan, "the overflow forces a full rescan");
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_coalesce_burst,
    bench_overflow_emits_immediately
);
criterion_main!(benches);
