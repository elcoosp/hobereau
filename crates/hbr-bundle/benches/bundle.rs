//! HM-29 bundle benchmarks (criterion, `sample_size(10)` per §A.12): the
//! sorted-walk bundle state digest, the canonical Info.plist render, a
//! full 64-resource assembly pass and the cached-action consult (a miss
//! assembles and stores; a hit replays the stored manifest).

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_bundle::{
    BundleKeyInput, BundlePlan, InfoPlist, PlistEntry, assemble, assemble_cached, bundle_digest,
};
use hbr_cas::{ActionCache, CasStore};
use hbr_fs::{FileCopy, PathToken};

/// A realistic bundle tree: 64 resources across nested directories plus a
/// executable-sized binary blob.
fn hello_plan() -> BundlePlan {
    let entries = BTreeMap::from([
        (
            "CFBundleExecutable".to_owned(),
            PlistEntry::String("HelloApp".to_owned()),
        ),
        (
            "CFBundleIdentifier".to_owned(),
            PlistEntry::String("dev.elcoosp.hello".to_owned()),
        ),
        (
            "CFBundleName".to_owned(),
            PlistEntry::String("HelloApp".to_owned()),
        ),
        (
            "CFBundlePackageType".to_owned(),
            PlistEntry::String("APPL".to_owned()),
        ),
        (
            "CFBundleShortVersionString".to_owned(),
            PlistEntry::String("1.0".to_owned()),
        ),
        (
            "CFBundleVersion".to_owned(),
            PlistEntry::String("1".to_owned()),
        ),
    ]);
    let mut resources = Vec::new();
    for index in 0..64 {
        resources.push(format!(
            "Sources/HelloApp/Assets/group{}/asset{index}.dat",
            index % 8
        ));
    }
    BundlePlan::from_entries(
        "HelloApp",
        hbr_model::Product::Application,
        "macos",
        "13.0",
        "build/bin/HelloApp",
        resources,
        entries,
    )
    .expect("bench plan builds")
}

/// Materializes the bench worktree: executable bytes and 64 resources.
fn bench_root(label: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("hbr-bundle-bench-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("bench root is creatable");
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe dir")).expect("exe dir");
    std::fs::write(&executable, vec![0xAB_u8; 8192]).expect("exe written");
    let plan = hello_plan();
    for resource in &plan.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource dir")).expect("resource dir");
        std::fs::write(&path, format!("{resource}\n").into_bytes()).expect("resource written");
    }
    root
}

fn bench_bundle_digest(c: &mut Criterion) {
    let root = bench_root("digest");
    let app_dir = root.join("build/HelloApp.app");
    let plan = hello_plan();
    assemble(&plan, &root, &FileCopy::new()).expect("bench assembly");
    c.bench_function("bundle_digest_65_files", |b| {
        b.iter(|| {
            let digest = bundle_digest(black_box(&app_dir)).expect("digest");
            assert_eq!(digest.len(), 64);
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

fn bench_info_plist_render(c: &mut Criterion) {
    let entries = BTreeMap::from([
        (
            "CFBundleExecutable".to_owned(),
            PlistEntry::String("HelloApp".to_owned()),
        ),
        (
            "CFBundleIdentifier".to_owned(),
            PlistEntry::String("dev.elcoosp.hello".to_owned()),
        ),
        (
            "CFBundleName".to_owned(),
            PlistEntry::String("HelloApp".to_owned()),
        ),
        (
            "CFBundlePackageType".to_owned(),
            PlistEntry::String("APPL".to_owned()),
        ),
        (
            "CFBundleShortVersionString".to_owned(),
            PlistEntry::String("1.0".to_owned()),
        ),
        (
            "CFBundleVersion".to_owned(),
            PlistEntry::String("1".to_owned()),
        ),
    ]);
    let plist = InfoPlist::from_entries(entries);
    c.bench_function("info_plist_render_canonical", |b| {
        b.iter(|| {
            let xml = plist.to_xml().expect("render");
            assert!(xml.contains("<key>CFBundleExecutable</key>"));
        });
    });
}

fn bench_assemble(c: &mut Criterion) {
    let root = bench_root("assemble");
    let plan = hello_plan();
    let copy = FileCopy::new();
    c.bench_function("assemble_64_resources", |b| {
        b.iter(|| {
            let out =
                assemble(black_box(&plan), black_box(&root), black_box(&copy)).expect("assembly");
            assert_eq!(out.digest.len(), 64);
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

/// The state-key inputs for the bench bundle (digests hash the real
/// bytes; no fingerprints are probed — the bench pins the cache shape).
fn bench_key_input(root: &std::path::Path, plan: &BundlePlan) -> BundleKeyInput {
    let executable = PathToken::new("build/bin/HelloApp").expect("token");
    let exe_bytes = std::fs::read(root.join(executable.as_path())).expect("exe read");
    let mut resources = BTreeMap::new();
    for resource in &plan.resources {
        let token = PathToken::new(resource).expect("token");
        let bytes = std::fs::read(root.join(resource)).expect("resource read");
        resources.insert(token, blake3::hash(&bytes).to_hex().to_string());
    }
    BundleKeyInput {
        toolchain_fingerprint: "bench-toolchain".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (executable, blake3::hash(&exe_bytes).to_hex().to_string()),
        resources,
        resource_bundles: BTreeMap::new(),
        info_plist_digest: plan.info_plist.digest_hex().expect("plist digest"),
        companion: None,
        embeds: Vec::new(),
        product: plan.product.to_string(),
        platform: plan.platform.clone(),
        min_os: plan.min_os.clone(),
    }
}

fn bench_cached_consult(c: &mut Criterion) {
    let root = bench_root("cached");
    let plan = hello_plan();
    let copy = FileCopy::new();
    let cache_dir = root.join(".hobereau/cache");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let cache = ActionCache::open(&cache_dir).expect("cache opens");
    let key_input = bench_key_input(&root, &plan);
    // Prime the cache so the second consult measures the hit path.
    let first =
        assemble_cached(&plan, &root, &copy, &key_input, &cache, &store).expect("priming consult");
    assert!(!first.hit, "the priming consult misses");
    c.bench_function("assemble_cached_hit_replay_64_resources", |b| {
        b.iter(|| {
            let consult = assemble_cached(
                black_box(&plan),
                black_box(&root),
                black_box(&copy),
                black_box(&key_input),
                black_box(&cache),
                black_box(&store),
            )
            .expect("cached consult");
            assert!(consult.hit, "the primed consult hits");
            assert_eq!(consult.output.digest.len(), 64);
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

criterion_group!(
    benches,
    bench_bundle_digest,
    bench_info_plist_render,
    bench_assemble,
    bench_cached_consult
);
criterion_main!(benches);
