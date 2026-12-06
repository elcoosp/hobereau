//! HM-02 fs benchmarks (criterion, `sample_size(10)` per §10).

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_fs::{PathToken, StatCache, walk_sorted};

static SEQ: AtomicU32 = AtomicU32::new(0);

/// Builds a small deterministic fixture tree once per process.
fn fixture_root() -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("hbr-fs-bench-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(root.join("src/app")).expect("fixture dirs");
    std::fs::create_dir_all(root.join("src/lib")).expect("fixture dirs");
    std::fs::write(root.join("src/app/main.swift"), b"print(\"hello\")").expect("fixture file");
    std::fs::write(root.join("src/lib/util.swift"), b"func f() -> Int { 1 }")
        .expect("fixture file");
    root
}

fn bench_tokens(c: &mut Criterion) {
    let mut group = c.benchmark_group("fs_token");
    group.sample_size(10);

    group.bench_function("new_valid", |b| {
        b.iter(|| PathToken::new(black_box("src/app/main.swift")).expect("valid token"));
    });

    group.bench_function("display", |b| {
        let token = PathToken::new("src/app/main.swift").expect("valid token");
        b.iter(|| black_box(&token).to_string());
    });

    group.finish();
}

fn bench_stat_cache(c: &mut Criterion) {
    let root = fixture_root();
    let token = PathToken::new("src/app/main.swift").expect("valid token");
    let mut cache = StatCache::new();

    let mut group = c.benchmark_group("fs_stat_cache");
    group.sample_size(10);
    group.bench_function("digest_cache_hot", |b| {
        b.iter(|| {
            cache
                .digest(black_box(&root), black_box(&token))
                .expect("digest")
        });
    });
    group.finish();
}

fn bench_walk(c: &mut Criterion) {
    let root = fixture_root();
    let mut group = c.benchmark_group("fs_walk");
    group.sample_size(10);
    group.bench_function("walk_sorted", |b| {
        b.iter(|| walk_sorted(black_box(&root)).expect("walk"));
    });
    group.finish();
}

criterion_group!(benches, bench_tokens, bench_stat_cache, bench_walk);
criterion_main!(benches);
