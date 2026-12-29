//! HM-63 performance bench (criterion, `sample_size(10)` per §10): the
//! pack store versus the v1 loose store for 100k small blobs — the
//! milestone's Performance section ("Compare against loose objects for
//! 100k small blobs; record").
//!
//! Each iteration uses a fresh scratch cache (removed afterwards); the
//! payloads and their digests are precomputed once. The pack path appends
//! in batches of 1,000 (the segment append is batched by design;
//! per-record appends would measure a pathological caller).
//!
//! The full 100k workload backs the published numbers (`cargo bench` and
//! the `bench/ledger.jsonl` rows). The G3 gate sets
//! `HBR_BENCH_PROFILE=gate`, which scales the workload to a bounded smoke
//! run — a debug build doing 100k fsynced loose puts cannot finish inside
//! the gate. Debug builds default to the bounded profile; an explicit
//! `HBR_BENCH_PROFILE=full` forces the 100k workload.

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::{CasStore, Digest, PackStore};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-cas-pack-bench-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The bench's blob count and payload size (100k small blobs).
const BLOB_COUNT: usize = 100_000;
/// The bounded gate-profile blob count.
const GATE_BLOB_COUNT: usize = 100;
const BLOB_SIZE: usize = 64;

/// Whether the bounded gate profile applies: `HBR_BENCH_PROFILE=gate`
/// when set, otherwise debug builds (the gate's test profile) default to
/// the bounded run while release/bench builds keep the full workload.
fn gate_profile() -> bool {
    match std::env::var("HBR_BENCH_PROFILE") {
        Ok(value) => value == "gate",
        Err(_) => cfg!(debug_assertions),
    }
}

/// The workload size for this profile.
fn blob_count() -> usize {
    if gate_profile() {
        GATE_BLOB_COUNT
    } else {
        BLOB_COUNT
    }
}

/// The label suffix distinguishing the full 100k scenario ids from the
/// bounded gate smoke run (the ledger rows cite the exact 100k ids).
fn suffix(count: usize) -> &'static str {
    if count == BLOB_COUNT { "100k" } else { "gate" }
}

/// One bench payload: deterministic bytes (never the wall clock, C.3).
fn payload(i: usize) -> Vec<u8> {
    let mut out = vec![0u8; BLOB_SIZE];
    out[..8].copy_from_slice(&(u64::try_from(i).unwrap_or(0)).to_be_bytes());
    for (k, byte) in out.iter_mut().enumerate().skip(8) {
        *byte = u8::try_from((i.wrapping_mul(31).wrapping_add(k)) % 251).unwrap_or(0);
    }
    out
}

/// The precomputed payloads.
fn payloads(count: usize) -> Vec<Vec<u8>> {
    (0..count).map(payload).collect()
}

/// The precomputed digests of [`payloads`].
fn digests(payloads: &[Vec<u8>]) -> Vec<Digest> {
    payloads.iter().map(|p| Digest::of_bytes(p)).collect()
}

/// The 100k small blobs against the v1 loose store: `put_content` per
/// blob (temp write + atomic rename per blob).
fn bench_loose_put(c: &mut Criterion) {
    let count = blob_count();
    let label = suffix(count);
    let payloads = payloads(count);
    let mut group = c.benchmark_group(format!("cas_pack_vs_loose_{label}"));
    group.sample_size(10);
    group.bench_function(format!("loose_put_{label}_small"), |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let cache = scratch("loose-put");
                let store = CasStore::open(&cache).expect("loose store opens");
                let start = Instant::now();
                for p in &payloads {
                    black_box(store.put_content(p).expect("put"));
                }
                total += start.elapsed();
                let _ = std::fs::remove_dir_all(&cache);
            }
            total
        });
    });
    group.finish();
}

/// The 100k small blobs against the pack store: `append` in batches of
/// 1,000 through the segment writer.
fn bench_pack_append(c: &mut Criterion) {
    let count = blob_count();
    let label = suffix(count);
    let payloads = payloads(count);
    let digests = digests(&payloads);
    let mut group = c.benchmark_group(format!("cas_pack_vs_loose_{label}"));
    group.sample_size(10);
    group.bench_function(format!("pack_append_{label}_small"), |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let cache = scratch("pack-append");
                let mut store = PackStore::open(&cache).expect("pack store opens");
                let start = Instant::now();
                for batch in digests.chunks(1000) {
                    let refs: Vec<(&Digest, &[u8])> = batch
                        .iter()
                        .zip(payloads.chunks(1000).flatten())
                        .map(|(d, p)| (d, p.as_slice()))
                        .collect();
                    store.append(&refs).expect("append");
                }
                total += start.elapsed();
                let _ = std::fs::remove_dir_all(&cache);
            }
            total
        });
    });
    group.finish();
}

/// Reading the 100k small blobs back: the pack's random-access `get`
/// against the loose store's per-blob file read.
fn bench_get(c: &mut Criterion) {
    let count = blob_count();
    let label = suffix(count);
    let payloads = payloads(count);
    let digests = digests(&payloads);
    let mut group = c.benchmark_group(format!("cas_pack_vs_loose_{label}"));
    group.sample_size(10);
    // Setup (untimed): both stores hold the same 100k blobs.
    let pack_cache = scratch("pack-get");
    let mut pack = PackStore::open(&pack_cache).expect("pack store opens");
    for batch in digests.chunks(1000) {
        let refs: Vec<(&Digest, &[u8])> = batch
            .iter()
            .zip(payloads.chunks(1000).flatten())
            .map(|(d, p)| (d, p.as_slice()))
            .collect();
        pack.append(&refs).expect("append");
    }
    let loose_cache = scratch("loose-get");
    let loose = CasStore::open(&loose_cache).expect("loose store opens");
    for p in &payloads {
        loose.put_content(p).expect("put");
    }
    group.bench_function(format!("pack_get_{label}_small"), |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                for d in &digests {
                    black_box(pack.get(d).expect("get"));
                }
                total += start.elapsed();
            }
            total
        });
    });
    group.bench_function(format!("loose_get_{label}_small"), |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                for d in &digests {
                    black_box(loose.get_content(d).expect("get"));
                }
                total += start.elapsed();
            }
            total
        });
    });
    group.finish();
    let _ = std::fs::remove_dir_all(&pack_cache);
    let _ = std::fs::remove_dir_all(&loose_cache);
}

criterion_group!(benches, bench_loose_put, bench_pack_append, bench_get);
criterion_main!(benches);
