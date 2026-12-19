//! Toolchain benchmarks (criterion, `sample_size(10)` per A.12): the
//! probe/fingerprint/scrub group, the HM-16 warm-probe group and the
//! HM-17 SDK-fingerprint group (settings-only vs deep over a 256-header
//! SDK).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_exec::EnvPolicy;
use hbr_fixtures::FakeDriver;
use hbr_toolchain::{fingerprint, probe};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A fixed fake developer-dir layout under the system temp dir.
fn fake_developer_dir() -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("hbr-toolchain-bench-{}-{seq}", std::process::id()));
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), format!("{tool} fake binary")).expect("tool written");
    }
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/include")).expect("sdk is creatable");
    std::fs::write(sdk.join("SDKSettings.plist"), b"plist bytes").expect("sdk settings written");
    root
}

fn env_with(developer_dir: &std::path::Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    env
}

fn bench_probe_and_fingerprint(c: &mut Criterion) {
    let mut group = c.benchmark_group("toolchain");
    group.sample_size(10);
    let root = fake_developer_dir();
    let driver = FakeDriver::new(Vec::new());
    let env = env_with(&root);

    let layout = probe(&env, &driver).expect("probe resolves");

    group.bench_function("probe", |b| {
        b.iter(|| probe(black_box(&env), &driver).expect("probe resolves"));
    });
    group.bench_function("fingerprint", |b| {
        b.iter(|| fingerprint(black_box(&layout)).expect("fingerprints"));
    });
    group.bench_function("scrub", |b| {
        b.iter(|| EnvPolicy::from_env(black_box(&env), &root).scrub());
    });
    group.finish();
}

/// HM-16 Performance: "Warm probe target: single-digit milliseconds" —
/// the fingerprint through a persisted probe cache (the cold probe hashes
/// every fake tool once, persists, and the measured iteration is the warm
/// call that must re-hash nothing).
fn bench_warm_probe(c: &mut Criterion) {
    let mut group = c.benchmark_group("toolchain_warm_hm16");
    group.sample_size(10);

    let root =
        std::env::temp_dir().join(format!("hbr-toolchain-bench-hm16-{}", std::process::id()));
    let fake =
        hbr_fixtures::fake_toolchain(&root, b"fake tool bytes for the bench").expect("fake layout");
    std::thread::sleep(std::time::Duration::from_millis(1100));

    let layout = {
        let driver = hbr_fixtures::FakeDriver::new(Vec::new());
        let mut env = std::collections::BTreeMap::new();
        env.insert(
            "DEVELOPER_DIR".to_owned(),
            fake.developer_dir.to_string_lossy().to_string(),
        );
        hbr_toolchain::probe(&env, &driver).expect("probe")
    };
    let meta_dir = root.parent().unwrap().join("toolchain-meta");
    std::fs::create_dir_all(&meta_dir).expect("meta dir");

    let cold_cache = hbr_toolchain::ProbeCache::open(&meta_dir);
    let cold = hbr_toolchain::fingerprint_cached(&layout, &cold_cache).expect("cold fingerprint");
    cold_cache.persist().expect("persist");
    drop(cold_cache);

    group.bench_function("warm_fingerprint", |b| {
        b.iter(|| {
            let cache = hbr_toolchain::ProbeCache::open(&meta_dir);
            let fingerprints =
                hbr_toolchain::fingerprint_cached(black_box(&layout), &cache).expect("warm");
            assert_eq!(black_box(fingerprints), cold, "the warm probe is stable");
        });
    });
    group.finish();
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-17 Performance: the SDK fingerprint is cheap by default — "SDK
/// fingerprint from `SDKSettings`, version and product build version (not
/// every header); optional deep fingerprint". The measured SDK carries 256
/// header files the shallow fingerprint must never read: the settings-only
/// mode is O(settings bytes), the deep mode is the opt-in full walk.
fn bench_sdk_fingerprint_hm17(c: &mut Criterion) {
    use hbr_toolchain::sdk::{Sdk, SdkFingerprintDepth, sdk_fingerprint};

    let mut group = c.benchmark_group("toolchain_sdk_hm17");
    group.sample_size(10);

    let root =
        std::env::temp_dir().join(format!("hbr-toolchain-bench-hm17-{}", std::process::id()));
    let settings = hbr_fixtures::fake_toolchain(&root, b"fake tool bytes").expect("fake layout");
    let sdk_root = hbr_fixtures::fake_sdk(
        &settings.developer_dir,
        "MacOSX.platform",
        "MacOSX15.0.sdk",
        concat!(
            "{\"CanonicalName\":\"macosx15.0\",\"Version\":\"15.0\",",
            "\"ProductBuildVersion\":\"24A335\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"},",
            "\"DefaultProperties\":{\"PLATFORM_NAME\":\"macosx\"}}"
        ),
    )
    .expect("fake sdk");
    for index in 0..256 {
        let header = sdk_root.join(format!("usr/include/Header{index:03}.h"));
        std::fs::create_dir_all(header.parent().expect("parent")).expect("header dir");
        std::fs::write(header, format!("header {index}")).expect("header written");
    }
    let sdk = Sdk::open("MacOSX", &sdk_root);

    group.bench_function("sdk_fingerprint_settings", |b| {
        b.iter(|| {
            sdk_fingerprint(black_box(&sdk), SdkFingerprintDepth::Settings).expect("shallow")
        });
    });
    group.bench_function("sdk_fingerprint_deep_256", |b| {
        b.iter(|| sdk_fingerprint(black_box(&sdk), SdkFingerprintDepth::Deep).expect("deep"));
    });
    group.finish();
    let _ = std::fs::remove_dir_all(&root);
}

criterion_group!(
    benches,
    bench_probe_and_fingerprint,
    bench_warm_probe,
    bench_sdk_fingerprint_hm17
);
criterion_main!(benches);
