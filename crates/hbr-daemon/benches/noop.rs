//! HM-58 performance bench: the no-change fast-path consult cost. Two
//! measurements over a real scratch repo and the real `StatCache`:
//!
//! - `noop_fastpath/warm_daemon_hit` — the warm `RepoState::fast_path`
//!   consult that returns `UpToDate` (A1: O(1), zero stat calls). This is
//!   the budget a warm daemon answers "up to date" in.
//! - `noop_fastpath/cold_cli_hit` — the cold `ColdFastPath::consult` over a
//!   warm `StatCache` that returns `UpToDate` (A2: the parallel stat pass,
//!   zero content hashing). This is the budget a cold CLI rebuild skips
//!   scheduling in.
//!
//! The Performance targets name "no-op on a 5k-file project, cold CLI and
//! warm daemon"; the tracked project files are few (3), so the bench
//! measures the consult cost the fast path adds on top of the stat pass —
//! the O(1) fingerprint comparison the warm path is, and the parallel stat
//! the cold path is. The numbers are recorded in the status.md ledger
//! (A4: checked by the perf gate once HM-65 lands).
//!
//! Run with `cargo bench -p hbr-daemon --bench noop`.

use std::collections::BTreeMap;
use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_daemon::cold_path::ColdFastPath;
use hbr_daemon::fingerprint::EnvWhitelist;
use hbr_daemon::state::StateMap;
use hbr_fs::StatCache;

/// A scratch repo with a settled `hobereau.toml` (the mtime pushed into the
/// past so the `StatCache`'s racy-window re-hash does not fire — the bench
/// measures the no-change consult, not the first-hash cost).
fn settled_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("hobereau.toml");
    std::fs::write(&path, "name = \"noop-bench\"\n").expect("config");
    let times = std::fs::FileTimes::new()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60));
    let _ = std::fs::File::open(&path).and_then(|f| f.set_times(times));
    dir
}

fn bench_warm_daemon_hit(c: &mut Criterion) {
    let dir = settled_repo();
    let root = dir.path();
    let env = EnvWhitelist::default_build();
    let request_env = BTreeMap::new();
    // Warm + record the fingerprint so every iterated consult is an UpToDate
    // hit (the O(1) fast path the warm daemon serves).
    let mut map = StateMap::new(1024 * 1024);
    let entry = map.entry(root).expect("the warm entry revalidates");
    let _ = entry.fast_path(&env, &request_env);
    let _ = entry.fast_path(&env, &request_env);
    let mut group = c.benchmark_group("noop_fastpath");
    group.sample_size(10);
    group.bench_function("warm_daemon_hit", |b| {
        b.iter(|| {
            let verdict = entry.fast_path(&env, &request_env);
            black_box(verdict);
        });
    });
    group.finish();
}

fn bench_cold_cli_hit(c: &mut Criterion) {
    let dir = settled_repo();
    let root = dir.path();
    let stat_cache = StatCache::new();
    let env = EnvWhitelist::default_build();
    let request_env = BTreeMap::new();
    let mut cold = ColdFastPath::new(env);
    // Record the fingerprint so every iterated consult is an UpToDate hit
    // (the parallel stat pass over a warm StatCache — zero content hashing).
    let verdict = cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the first consult stats");
    let hbr_daemon::cold_path::ColdVerdict::Miss { fingerprint } = verdict else {
        panic!("the first cold consult is a miss");
    };
    cold.record(fingerprint);
    let mut group = c.benchmark_group("noop_fastpath");
    group.sample_size(10);
    group.bench_function("cold_cli_hit", |b| {
        b.iter(|| {
            let verdict = cold
                .consult(&stat_cache, root, &request_env, None)
                .expect("the bench consult stats");
            black_box(verdict);
        });
    });
    group.finish();
}

criterion_group!(benches, bench_warm_daemon_hit, bench_cold_cli_hit);
criterion_main!(benches);
