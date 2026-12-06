//! hbr-fs benchmarks (criterion, `sample_size(10)` per the testing-tiers
//! convention): HM-02 token/walk primitives, and since HM-04 the warm stat
//! pass over 10k files (HM-04 Performance).

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_fs::{HashPolicy, PathToken, StatCache, walk_sorted};

mod fixture;
use fixture::fixture_root;

static SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch_root(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("hbr-fs-bench-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&root).expect("fixture dirs");
    root
}

/// Writes `count` deterministic files under `root`, sorted by name.
fn write_files(root: &std::path::Path, count: usize) -> Vec<PathToken> {
    let mut tokens = Vec::with_capacity(count);
    for index in 0..count {
        let rel = format!("src/gen{index:05}.swift");
        let path = root.join(&rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("fixture dirs");
        }
        std::fs::write(&path, format!("func f{index}() -> Int {{ {index} }}"))
            .expect("fixture file");
        tokens.push(PathToken::new(&rel).expect("valid token"));
    }
    tokens.sort();
    tokens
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
    let cache = StatCache::new();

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

/// HM-04 Performance: "10k-file warm stat pass: record baseline now; enforced
/// as a budget from HM-65". The pass measures the settled hot path, so the
/// cache runs with a closed racy window (the racy-guard behavior itself is
/// covered by the A1 tests; fixture files are freshly written and would be
/// racy for the whole measurement otherwise).
fn bench_stat_cache_warm_10k(c: &mut Criterion) {
    let root = scratch_root("warm10k");
    let tokens = write_files(&root, 10_000);

    let policy = HashPolicy::default().with_racy_window(Duration::ZERO);
    let cache = StatCache::with_policy(policy);
    let cold_started = Instant::now();
    for token in &tokens {
        cache.digest(&root, token).expect("cold digest");
    }
    let cold = cold_started.elapsed();

    let mut group = c.benchmark_group("fs_stat_cache_warm");
    group.sample_size(10);
    group.bench_function("warm_pass_10k", |b| {
        b.iter(|| {
            for token in &tokens {
                cache
                    .digest(black_box(&root), black_box(token))
                    .expect("warm digest");
            }
        });
    });
    group.finish();

    println!(
        "HM-04 baseline: 10k-file cold stat pass {cold:?}; warm pass measured by criterion \
         (fs_stat_cache_warm/warm_pass_10k)"
    );
    let _ = std::fs::remove_dir_all(&root);
}


/// HM-05 Performance: "Copying 1k small files via reflink should be at least
/// 10x faster than the v1 spawn-per-file path (target; measure and record)."
/// This host has no clonefile/FICLONE (Linux ext4), so the bench records the
/// in-process fallback copy of a 1k tree — the v1 `/bin/cp -c` spawn-per-file
/// path no longer exists to compare against. The >=10x reflink-vs-spawn
/// comparison is a macOS T3 measurement (fenced, HM-05 risks table).
fn bench_copy_tree_1k(c: &mut Criterion) {
    let src_root = scratch_root("copytree-src");
    for index in 0..1_000 {
        let rel = format!("src/gen{index:05}.swift");
        let path = src_root.join(&rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("fixture dirs");
        std::fs::write(&path, format!("func f{index}() -> Int {{ {index} }}"))
            .expect("fixture file");
    }

    let mut group = c.benchmark_group("fs_copy_tree");
    group.sample_size(10);
    group.bench_function("copy_tree_1k_files", |b| {
        b.iter_batched(
            || scratch_root("copytree-dst"),
            |dst_root| {
                hbr_fs::copy_tree(
                    black_box(&src_root),
                    black_box(&dst_root),
                    hbr_fs::MaterializePolicy::Copy,
                    &hbr_fs::SymlinkPolicy::Record,
                    &hbr_fs::FileCopy::with_policy(hbr_fs::MaterializePolicy::Copy),
                )
                .expect("tree copy");
                let _ = std::fs::remove_dir_all(&dst_root);
            },
            criterion::BatchSize::PerIteration,
        );
    });
    group.finish();

    let _ = std::fs::remove_dir_all(&src_root);
}

/// HM-05 durability levels on the atomic-write path: one write per
/// iteration at each level through the real sync seam.
fn bench_write_atomic_durability(c: &mut Criterion) {
    let root = scratch_root("durability");
    let sync = hbr_fs::real_sync();

    let mut group = c.benchmark_group("fs_atomic");
    group.sample_size(10);
    for (name, durability) in [
        ("none", hbr_fs::Durability::None),
        ("file", hbr_fs::Durability::File),
        ("file_and_parent_dir", hbr_fs::Durability::FileAndParentDir),
    ] {
        group.bench_function(name, |b| {
            b.iter(|| {
                hbr_fs::write_atomic_with(
                    black_box(&root.join("state.bin")),
                    b"state payload",
                    durability,
                    &sync,
                )
                .expect("atomic write");
            });
        });
    }
    group.finish();

    let _ = std::fs::remove_dir_all(&root);
}

criterion_group!(
    benches,
    bench_tokens,
    bench_stat_cache,
    bench_walk,
    bench_stat_cache_warm_10k,
    bench_copy_tree_1k,
    bench_write_atomic_durability
);
criterion_main!(benches);
