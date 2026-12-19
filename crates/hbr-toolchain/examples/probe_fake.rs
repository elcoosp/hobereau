// HM-16 demo: the Xcode-style probe and fingerprint over a fake
// developer dir — DEVELOPER_DIR set means the probe reads it directly and
// never spawns `xcrun` (A1, the journal shows zero invocations); the
// BLAKE3 fingerprint is stable across identical layouts (A2); the
// stat-guided probe cache at `<cache>/toolchain-meta` makes the warm
// probe a stat pass (A4). All fakes, no real tools.
//
// Run with: `cargo run -p hbr-toolchain --example probe_fake`

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_fixtures::{FakeDriver, fake_toolchain};
use hbr_toolchain::{ProbeCache, fingerprint_cached, probe};

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-toolchain-hm16-demo-{}", std::process::id()));
    let cache_root = std::env::temp_dir().join(format!(
        "hbr-toolchain-hm16-demo-cache-{}",
        std::process::id()
    ));
    let fake = fake_toolchain(&root, b"#!/bin/sh\necho fake swiftc\n").expect("fake layout");

    // A1: DEVELOPER_DIR set — the probe reads it directly, zero spawns.
    let driver = FakeDriver::new(Vec::new());
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_owned(),
        fake.developer_dir.to_string_lossy().to_string(),
    );
    let layout = probe(&env, &driver).expect("the probe resolves the fake layout");
    println!(
        "probe: developer_dir={} missing_tools={:?} xcrun_spawns={}",
        layout.developer_dir.display(),
        layout.missing_tools,
        driver.invocations().len()
    );

    // A2/A4: cold fingerprint hashes every file once; the warm probe (the
    // cache persisted under <cache>/toolchain-meta) hashes nothing.
    let meta_dir: PathBuf = cache_root.join("toolchain-meta");
    std::fs::create_dir_all(&meta_dir).expect("meta dir");
    std::thread::sleep(std::time::Duration::from_millis(1100));

    let cold_cache = ProbeCache::open(&meta_dir);
    let cold = fingerprint_cached(&layout, &cold_cache).expect("cold fingerprint");
    cold_cache.persist().expect("persist");
    println!(
        "cold fingerprint: toolchain={} rehashes={}",
        &cold.toolchain[..12],
        cold_cache.rehashes()
    );

    let warm_cache = ProbeCache::open(&meta_dir);
    let warm = fingerprint_cached(&layout, &warm_cache).expect("warm fingerprint");
    println!(
        "warm fingerprint: toolchain={} rehashes={}",
        &warm.toolchain[..12],
        warm_cache.rehashes()
    );
    assert_eq!(cold, warm, "the fingerprint is stable across probes");
    assert_eq!(
        warm_cache.rehashes(),
        0,
        "A4: the warm probe hashes nothing"
    );

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&cache_root);
}
