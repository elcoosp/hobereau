// HM-16 acceptance pins (milestones/HM-16.md), each quoted verbatim in a
// comment above the test that encodes it (ARCHITECTURE testing-tiers
// convention). A1/A2/A3 are additionally re-anchored on the existing
// probe/fingerprint/doctor contract tests; this file pins the HM-16 seam
// that had no test: the stat-guided warm probe (A4) plus the
// warm-equals-cold fingerprint equality.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use hbr_fixtures::fake_toolchain;
use hbr_toolchain::{ProbeCache, fingerprint_cached, probe};

fn scratch(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-toolchain-hm16-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

// HM-16 A1: "When DEVELOPER_DIR is set, the probe reads it directly and
// never spawns xcrun (FakeDriver asserts zero xcrun calls)."
#[test]
fn a1_developer_dir_probe_never_spawns_xcrun() {
    let root = scratch("a1");
    let fake = fake_toolchain(&root, b"#!/bin/sh\necho fake\n").expect("fake layout");
    let driver = hbr_fixtures::FakeDriver::new(Vec::new());
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_owned(),
        fake.developer_dir.to_string_lossy().to_string(),
    );
    let layout = probe(&env, &driver).expect("the probe resolves the fake layout");
    assert!(
        layout.missing_tools.is_empty(),
        "{:?}",
        layout.missing_tools
    );
    assert!(
        driver.invocations().is_empty(),
        "A1: the probe never spawned anything (zero xcrun calls)"
    );
}

// HM-16 A2 (warm equality): "The toolchain fingerprint is stable across
// probes of an identical fake layout and changes when any tool binary
// digest changes." — probed through the persisted stat cache, the warm
// fingerprint equals the cold one.
#[test]
fn a2_fingerprint_is_stable_across_cold_and_warm_probes() {
    let root = scratch("a2");
    let fake = fake_toolchain(&root, b"fake tool bytes v1").expect("fake layout");
    // The stat cache's racy window (1 s) is settled at record time, so the
    // first hash must observe the files more than the window after their
    // last write for the persisted entries to be trustworthy.
    std::thread::sleep(Duration::from_millis(1100));

    // Per-test, inside the test's own scratch root: a sibling test
    // sharing the directory would rehash the cache under this one.
    let meta_dir = root.join("toolchain-meta");
    std::fs::create_dir_all(&meta_dir).expect("meta dir");
    let layout = {
        let driver = hbr_fixtures::FakeDriver::new(Vec::new());
        let mut env = BTreeMap::new();
        env.insert(
            "DEVELOPER_DIR".to_owned(),
            fake.developer_dir.to_string_lossy().to_string(),
        );
        probe(&env, &driver).expect("probe")
    };

    let cold_cache = ProbeCache::open(&meta_dir);
    let cold = fingerprint_cached(&layout, &cold_cache).expect("cold fingerprint");
    cold_cache.persist().expect("persist");

    let warm_cache = ProbeCache::open(&meta_dir);
    let warm = fingerprint_cached(&layout, &warm_cache).expect("warm fingerprint");
    assert_eq!(
        cold, warm,
        "A2: the fingerprint is stable across identical probes"
    );
    assert_eq!(
        warm_cache.rehashes(),
        0,
        "A4: the warm probe performed no hashing"
    );

    // The A2 second half: any tool byte change changes the fingerprint.
    std::fs::write(
        fake.developer_dir
            .join("Toolchains/XcodeDefault.xctoolchain/usr/bin/clang"),
        b"fake tool bytes v2",
    )
    .expect("edit");
    let edited_cache = ProbeCache::open(&meta_dir);
    let edited = fingerprint_cached(&layout, &edited_cache).expect("edited fingerprint");
    assert_ne!(cold, edited, "A2: a tool digest change changes the digest");
}

// HM-16 A4: "A warm probe performs no hashing of tool binaries
// (stat-guided)."
#[test]
fn a4_warm_probe_performs_no_hashing() {
    let root = scratch("a4");
    let fake = fake_toolchain(&root, b"tool bytes").expect("fake layout");
    std::thread::sleep(Duration::from_millis(1100));

    // Per-test, inside the test's own scratch root: a sibling test
    // sharing the directory would rehash the cache under this one.
    let meta_dir = root.join("toolchain-meta");
    std::fs::create_dir_all(&meta_dir).expect("meta dir");
    let layout = {
        let driver = hbr_fixtures::FakeDriver::new(Vec::new());
        let mut env = BTreeMap::new();
        env.insert(
            "DEVELOPER_DIR".to_owned(),
            fake.developer_dir.to_string_lossy().to_string(),
        );
        probe(&env, &driver).expect("probe")
    };

    let cold_cache = ProbeCache::open(&meta_dir);
    let cold = fingerprint_cached(&layout, &cold_cache).expect("cold");
    assert!(
        cold_cache.rehashes() > 0,
        "the cold probe hashed the fake tools once"
    );
    cold_cache.persist().expect("persist");

    let warm_cache = ProbeCache::open(&meta_dir);
    let warm = fingerprint_cached(&layout, &warm_cache).expect("warm");
    assert_eq!(warm, cold);
    assert_eq!(
        warm_cache.rehashes(),
        0,
        "A4: the warm probe performed no hashing (stat-guided)"
    );
}
