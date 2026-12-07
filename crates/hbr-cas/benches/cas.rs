//! HM-09 CAS benchmarks (criterion, `sample_size(10)` per §10): the TLV
//! preimage build/hash path, the hot store `get`, `contains`, and
//! clone-out.

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, KeyBuilder, KeyPreimage};
use hbr_fs::{Digest, PathToken};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-cas-bench-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Builds the deterministic swiftc-shaped preimage: typed argv tokens and
/// two typed input digests (the shape a real compile action produces).
fn fixture(label: &str) -> KeyPreimage {
    let _guard = scratch(label);
    let main = PathToken::new("src/main.swift").expect("valid token");
    let util = PathToken::new("src/util.swift").expect("valid token");
    KeyBuilder::new(Domain::Swiftc)
        .toolchain_fingerprint("bench-toolchain")
        .sdk_fingerprint("bench-sdk")
        .arg(ArgToken::lit("swiftc"))
        .arg(ArgToken::Path(main.clone()))
        .arg(ArgToken::Path(util.clone()))
        .arg(ArgToken::lit("-o"))
        .arg(ArgToken::OutputSlot(0))
        .input(main, Digest::of_bytes(b"print(\"bench\")"))
        .input(util, Digest::of_bytes(b"func f() -> Int { 1 }"))
        .setting("SWIFT_VERSION", "5")
        .build()
}

fn bench_key(c: &mut Criterion) {
    let preimage = fixture("key");
    let mut group = c.benchmark_group("cas_key");
    group.sample_size(10);
    group.bench_function("preimage_build_and_hash", |b| {
        b.iter(|| ActionKey::of(black_box(&preimage)));
    });
    group.bench_function("tlv_encode", |b| {
        b.iter(|| black_box(&preimage).encode());
    });
    group.finish();
}

fn bench_store(c: &mut Criterion) {
    let cache = scratch("store");
    let store = CasStore::open(&cache).expect("store opens");
    let preimage = fixture("store");
    let key = ActionKey::of(&preimage);
    store
        .put(&key, b"bench payload bytes for the hot get path", 1)
        .expect("put");

    let mut group = c.benchmark_group("cas_store");
    group.sample_size(10);
    group.bench_function("get_hot", |b| {
        b.iter(|| store.get(black_box(&key)).expect("get"));
    });
    group.bench_function("contains", |b| b.iter(|| store.contains(black_box(&key))));
    group.finish();
}

fn bench_clone_out(c: &mut Criterion) {
    let cache = scratch("clone");
    let store = CasStore::open(&cache).expect("store opens");
    let preimage = fixture("clone");
    let key = ActionKey::of(&preimage);
    store.put(&key, b"clone payload bytes", 1).expect("put");
    let dst = cache.join("clone-dst.bin");
    let file_copy = hbr_fs::FileCopy::new();

    let mut group = c.benchmark_group("cas_clone_out");
    group.sample_size(10);
    group.bench_function("materialize", |b| {
        b.iter(|| {
            store
                .clone_out(black_box(&key), black_box(&dst), &file_copy)
                .expect("clone out");
        });
    });
    group.finish();
}

/// HM-10 Performance: "Record put/get baselines for 1 KiB to 64 MiB
/// blobs" — the content-blob put (hot idempotent path) and get at each
/// size point, `sample_size(10)` per §10.
fn bench_store_io(c: &mut Criterion) {
    let cache = scratch("store-io");
    let store = CasStore::open(&cache).expect("store opens");
    let mut group = c.benchmark_group("cas_store_io");
    group.sample_size(10);
    for size in [1024usize, 64 * 1024, 1024 * 1024, 64 * 1024 * 1024] {
        let label = if size >= 1024 * 1024 {
            format!("{}mib", size / (1024 * 1024))
        } else {
            format!("{}kib", size / 1024)
        };
        let payload = vec![0x5Au8; size];
        let digest = store.put_content(&payload).expect("baseline put");
        group.bench_function(format!("put_hot_{label}"), |b| {
            b.iter(|| store.put_content(black_box(&payload)).expect("put"));
        });
        group.bench_function(format!("get_{label}"), |b| {
            b.iter(|| store.get_content(black_box(&digest)).expect("get"));
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    bench_key,
    bench_store,
    bench_clone_out,
    bench_store_io
);
criterion_main!(benches);
