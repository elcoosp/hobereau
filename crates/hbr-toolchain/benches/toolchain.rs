//! HM-06 toolchain benchmarks (criterion, `sample_size(10)` per §10).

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

criterion_group!(benches, bench_probe_and_fingerprint);
criterion_main!(benches);
