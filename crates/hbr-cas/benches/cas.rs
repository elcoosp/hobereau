//! HM-03 CAS benchmarks (criterion, `sample_size(10)` per §10).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_cas::{ActionKey, CasStore, Domain, KeyInput};
use hbr_fs::{PathToken, StatCache};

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

/// Builds a small deterministic fixture root and the matching [`KeyInput`].
fn fixture(label: &str) -> (PathBuf, KeyInput) {
    let root = scratch(label);
    std::fs::create_dir_all(root.join("src")).expect("fixture dirs");
    std::fs::write(root.join("src/main.swift"), b"print(\"bench\")").expect("fixture file");
    std::fs::write(root.join("src/util.swift"), b"func f() -> Int { 1 }").expect("fixture file");

    let cache = StatCache::new();
    let mut inputs = BTreeMap::new();
    for rel in ["src/main.swift", "src/util.swift"] {
        let token = PathToken::new(rel).expect("valid token");
        let digest = cache.digest(&root, &token).expect("digest").to_hex();
        inputs.insert(token, digest);
    }
    let input = KeyInput {
        domain: Domain::Swiftc,
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: "bench-sdk".to_owned(),
        argv: vec![
            "swiftc".to_owned(),
            root.join("src/main.swift").display().to_string(),
            root.join("src/util.swift").display().to_string(),
            "-o".to_owned(),
            root.join("out.o").display().to_string(),
        ],
        inputs,
        settings: BTreeMap::from([("SWIFT_VERSION".to_owned(), "5".to_owned())]),
    };
    (root, input)
}

fn bench_key(c: &mut Criterion) {
    let (root, input) = fixture("key");
    let mut group = c.benchmark_group("cas_key");
    group.sample_size(10);
    group.bench_function("build_with_rewrite", |b| {
        b.iter(|| ActionKey::build(black_box(&input), black_box(&root)).expect("key"));
    });
    group.finish();
}

fn bench_store(c: &mut Criterion) {
    let cache = scratch("store");
    let store = CasStore::open(&cache).expect("store opens");
    let (root, input) = fixture("store");
    let key = ActionKey::build(&input, &root).expect("key");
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
    let (root, input) = fixture("clone");
    let key = ActionKey::build(&input, Path::new(&root)).expect("key");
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

criterion_group!(benches, bench_key, bench_store, bench_clone_out);
criterion_main!(benches);
