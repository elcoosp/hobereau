//! The HM-58 runnable demo (`examples/noop_demo.rs`): the no-change fast
//! path, both warm-daemon (A1) and cold-CLI (A2), plus the lowered-model
//! cache (A3). The milestone names fakes on Linux; this demo exercises the
//! real `StatCache`, the real `BuildFingerprint`, the real `ColdFastPath`
//! and the real `LoweredModelCache` over a real scratch repo, so it runs in
//! milliseconds anywhere a `StatCache` can stat a file.
//!
//! The demo prints, for each fast path, the counter the acceptance pin
//! names — `stat_probes` for the warm daemon (A1: zero stat calls), the
//! `StatCache`'s `rehashes` for the cold CLI (A2: zero content hashing) —
//! and shows the lowered-model cache hit (A3: no re-parse). It exits 0.
//!
//! Run with `cargo run -p hbr-daemon --example noop_demo`.

use std::collections::BTreeMap;

use hbr_daemon::cold_path::{ColdFastPath, ColdVerdict};
use hbr_daemon::fingerprint::EnvWhitelist;
use hbr_daemon::state::StateMap;
use hbr_fs::{Digest, StatCache};
use hbr_graph::model_cache::{CacheVerdict, LoweredModelCache, ProjectDigests};

/// A scratch repo with a settled `hobereau.toml` (the mtime pushed into the
/// past so the `StatCache`'s racy-window re-hash does not fire on the second
/// consult — a persisted cache's entry is settled; the fresh-write racy
/// window is HM-04's guard, not the no-change behavior the demo shows).
fn scratch_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("hobereau.toml");
    std::fs::write(&path, "name = \"noop-demo\"\n").expect("config");
    let times = std::fs::FileTimes::new()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60));
    let _ = std::fs::File::open(&path).and_then(|f| f.set_times(times));
    dir
}

fn main() {
    let dir = scratch_repo();
    let root = dir.path();
    let env = EnvWhitelist::default_build();
    let request_env = BTreeMap::new();

    // --- A1: the warm-daemon no-change fast path (zero stat calls). ---
    let mut map = StateMap::new(1024 * 1024);
    let entry = map.entry(root).expect("the warm entry revalidates");
    let warmed = entry.stat_probes();
    assert!(warmed > 0, "warming stats the tracked files");
    // First consult: a miss records the fingerprint (zero stats).
    assert!(matches!(
        entry.fast_path(&env, &request_env),
        hbr_daemon::fingerprint::FastPathVerdict::Miss { .. }
    ));
    // No watcher event: the second consult is up to date, zero stat calls.
    assert!(matches!(
        entry.fast_path(&env, &request_env),
        hbr_daemon::fingerprint::FastPathVerdict::UpToDate { .. }
    ));
    let warm_delta = entry.stat_probes() - warmed;
    println!("A1 warm-daemon fast path:");
    println!("  stat_probes delta on the no-change consult: {warm_delta}");
    assert_eq!(
        warm_delta, 0,
        "A1: zero stat calls on the no-change rebuild"
    );
    drop(map);

    // --- A2: the cold-CLI no-change fast path (zero tool invocations,
    //         zero content hashing). ---
    let stat_cache = StatCache::new();
    let mut cold = ColdFastPath::new(env);
    let miss = cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the first cold consult stats");
    let ColdVerdict::Miss { fingerprint } = miss else {
        panic!("the first cold consult is a miss");
    };
    cold.record(fingerprint);
    let hashed_once = stat_cache.rehashes();
    assert!(
        hashed_once > 0,
        "the cold cache hashed the tracked file once"
    );
    let verdict = cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the no-change cold consult stats");
    let cold_delta = stat_cache.rehashes() - hashed_once;
    println!("A2 cold-CLI fast path:");
    println!("  rehashes delta on the no-change consult: {cold_delta}");
    assert!(
        matches!(verdict, ColdVerdict::UpToDate { .. }),
        "A2: the no-change rebuild is up to date (zero tool invocations)"
    );
    assert_eq!(
        cold_delta, 0,
        "A2: zero content hashing (the StatCache rehashes counter is unchanged)"
    );

    // --- A3: the lowered-model cache (no re-parse on a no-change rebuild). ---
    let mut model_cache: LoweredModelCache<String> = LoweredModelCache::new();
    let key = ProjectDigests::of(&stat_cache, root, &["hobereau.toml"]).expect("the key builds");
    // A first lower under the key + settings: a miss, then insert.
    assert!(matches!(
        model_cache.consult(&key, "settings-v1"),
        CacheVerdict::Miss
    ));
    model_cache.insert(
        key.clone(),
        "settings-v1".to_owned(),
        "lowered-model".to_owned(),
    );
    // The no-change rebuild: same key + settings -> hit (no re-parse).
    match model_cache.consult(&key, "settings-v1") {
        CacheVerdict::Hit(value) => {
            println!("A3 lowered-model cache:");
            println!("  no-change consult: hit (value={value:?}) — no re-parse");
        }
        CacheVerdict::Miss => panic!("the no-change lowered-model consult is a hit"),
    }
    // A dependent file change -> miss (re-parse).
    let changed = ProjectDigests::from_pairs([("hobereau.toml", "CHANGED")]);
    assert!(
        matches!(
            model_cache.consult(&changed, "settings-v1"),
            CacheVerdict::Miss
        ),
        "A3: a changed dependent file busts the cache"
    );

    // The shared fingerprint noun: the warm and cold paths agree on the
    // fingerprint for the same inputs (the daemon and the CLI never
    // disagree about "up to date").
    let cold_fp = cold
        .last_fingerprint()
        .expect("the cold path recorded a fingerprint")
        .to_hex();
    println!("shared BuildFingerprint (cold path): {cold_fp}");
    let _ = Digest::of_bytes(b"noop-demo"); // keep the Digest import meaningful for readers
    println!("demo ok");
}
