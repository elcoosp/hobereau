//! HM-21 `SwiftPM` benchmarks (criterion, `sample_size(10)` per §A.8): the
//! declarative manifest parse, the model lowering and the unified load
//! dispatch + fallback cache hit (HM-21 A1/A2).

use std::collections::BTreeMap;
use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_swiftpm::{
    CheckoutLedger, DumpCache, PackageResolved, SliceDestination, XcFramework, XcVariant,
    load_manifest, lower_package, origin_hash, parse_manifest, resolve_checkouts,
};

/// A declarative manifest with several targets — the realistic parse
/// workload.
const DECLARATIVE: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "HelloApp",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "HelloCore", targets: ["HelloCore"]),
        .executable(name: "HelloApp", targets: ["HelloApp"]),
    ],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.2.0"),
        .package(path: "Vendor/LocalLib"),
    ],
    targets: [
        .executableTarget(name: "HelloApp", dependencies: ["HelloCore"]),
        .target(name: "HelloCore", dependencies: [.target(name: "Util")]),
        .target(name: "Util"),
        .target(name: "Extra"),
        .target(name: "More"),
        .testTarget(name: "HelloTests", dependencies: ["HelloCore"]),
    ]
)
"#;

const PINNED: &str = r#"{
  "pins" : [
    {
      "identity" : "swift-argument-parser",
      "kind" : "remoteSourceControl",
      "location" : "https://github.com/apple/swift-argument-parser.git",
      "state" : { "revision" : "c8edc0f0a26b37cb29b3cfcbc6d4bc86ec590fd6", "version" : "1.2.3" }
    }
  ],
  "version" : 2
}"#;

fn bench_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("swiftpm_parse");
    group.sample_size(10);
    group.bench_function("parse_declarative_6_targets", |b| {
        b.iter(|| parse_manifest(black_box(DECLARATIVE)).expect("parses"));
    });
    group.finish();
}

fn bench_lower(c: &mut Criterion) {
    let manifest = parse_manifest(DECLARATIVE).expect("parses");
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let mut group = c.benchmark_group("swiftpm_lower");
    group.sample_size(10);
    group.bench_function("lower_6_targets", |b| {
        b.iter(|| lower_package(black_box(&manifest), Some(black_box(&resolved))).expect("lowers"));
    });
    group.finish();
}

// HM-21 A1/A2 in the hot path: the unified load dispatches declarative
// text in-process, and the (digest, fingerprint) cache hit short-circuits
// the fallback without a subprocess.
fn bench_load(c: &mut Criterion) {
    let mut group = c.benchmark_group("swiftpm_load");
    group.sample_size(10);
    group.bench_function("load_declarative_dispatch", |b| {
        b.iter(|| {
            let mut cache = DumpCache::new();
            load_manifest(
                &NoDumpDriver,
                std::path::Path::new("/tmp/hbr-spm-bench"),
                &BTreeMap::new(),
                black_box(DECLARATIVE),
                "bench-fingerprint",
                &mut cache,
            )
            .expect("loads")
        });
    });
    group.bench_function("load_fallback_cache_hit", |b| {
        let mut cache = DumpCache::new();
        cache
            .dump(
                &WarmDumpDriver,
                std::path::Path::new("/tmp/hbr-spm-bench"),
                &BTreeMap::new(),
                IMPERATIVE,
                "bench-fingerprint",
            )
            .expect("warm cache");
        b.iter(|| {
            load_manifest(
                &NoDumpDriver,
                std::path::Path::new("/tmp/hbr-spm-bench"),
                &BTreeMap::new(),
                black_box(IMPERATIVE),
                "bench-fingerprint",
                &mut cache,
            )
            .expect("loads")
        });
    });
    group.finish();
}

/// A driver the benches must never invoke: a call here panics, so the
/// bench doubles as a zero-subprocess assertion (HM-21 A1).
struct NoDumpDriver;

impl ToolDriver for NoDumpDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        panic!("the bench path must not spawn a subprocess (HM-21 A1)");
    }
}

/// The warm-up driver: serves one canned dump so the cache-hit bench has
/// a memoized entry without measuring the subprocess (which is fake here
/// anyway).
struct WarmDumpDriver;

impl ToolDriver for WarmDumpDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        Ok(ToolResponse::plain(
            0,
            br#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[]}"#
                .to_vec(),
            Vec::new(),
        ))
    }
}

/// The warm-up git fake for the resolve bench: clone/checkout succeed and
/// `rev-parse HEAD` reports the pinned revision so the ledger holds a
/// verified checkout before the measured loop.
struct WarmGitDriver;

impl ToolDriver for WarmGitDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        let revision = "c8edc0f0a26b37cb29b3cfcbc6d4bc86ec590fd6";
        if req.argv[..2] == ["git", "rev-parse"] {
            Ok(ToolResponse::plain(
                0,
                format!("{revision}\n").into_bytes(),
                Vec::new(),
            ))
        } else {
            Ok(ToolResponse::plain(0, Vec::new(), Vec::new()))
        }
    }
}

const IMPERATIVE: &str =
    "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";

// HM-22 in the hot path: the resolution dispatch (pin lookup + ledger
// digest skip) and the origin-hash recipe over the manifest text. The
// bench driver must never be invoked — the ledger hit path is the
// measured surface (HM-22 A3's skip contract).
fn bench_resolve(c: &mut Criterion) {
    let manifest = parse_manifest(DECLARATIVE).expect("parses");
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let mut ledger = CheckoutLedger::new();
    // Warm the ledger once through the scripted git fake so the measured
    // path is the digest skip.
    resolve_checkouts(
        &WarmGitDriver,
        std::path::Path::new("/tmp/hbr-spm-bench"),
        &BTreeMap::new(),
        &manifest,
        &resolved,
        std::path::Path::new("/tmp/hbr-spm-bench-repos"),
        &mut ledger,
    )
    .expect("the warm-up pins the ledger");
    let mut group = c.benchmark_group("swiftpm_resolve");
    group.sample_size(10);
    group.bench_function("resolve_two_deps_second_hit", |b| {
        b.iter(|| {
            resolve_checkouts(
                &NoDumpDriver,
                std::path::Path::new("/tmp/hbr-spm-bench"),
                &BTreeMap::new(),
                black_box(&manifest),
                black_box(&resolved),
                std::path::Path::new("/tmp/hbr-spm-bench-repos"),
                &mut ledger,
            )
            .expect("resolves")
        });
    });
    group.bench_function("origin_hash_manifest_recipe", |b| {
        b.iter(|| origin_hash(black_box(&[DECLARATIVE]), black_box(&[])));
    });
    group.finish();
}

// HM-50 in the hot path: the XCFramework `Info.plist` parse and the
// slice selection run once per binary target per build — the plist read
// and the matrix walk are the measured surface (A2).
fn bench_xcframework(c: &mut Criterion) {
    let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
	<key>AvailableLibraries</key>
	<array>
		<dict>
			<key>LibraryIdentifier</key><string>ios-arm64</string>
			<key>LibraryPath</key><string>CartHost.framework</string>
			<key>SupportedArchitectures</key><array><string>arm64</string></array>
			<key>SupportedPlatform</key><string>ios</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key><string>ios-arm64_x86_64-simulator</string>
			<key>LibraryPath</key><string>CartHost.framework</string>
			<key>SupportedArchitectures</key><array><string>arm64</string><string>x86_64</string></array>
			<key>SupportedPlatform</key><string>ios</string>
			<key>SupportedPlatformVariant</key><string>simulator</string>
		</dict>
		<dict>
			<key>LibraryIdentifier</key><string>macos-arm64</string>
			<key>LibraryPath</key><string>CartHost.framework</string>
			<key>SupportedArchitectures</key><array><string>arm64</string></array>
			<key>SupportedPlatform</key><string>macos</string>
		</dict>
	</array>
	<key>CFBundlePackageType</key><string>XFWK</string>
	<key>XCFrameworkFormatVersion</key><string>1.0</string>
</dict></plist>
"#;
    let framework = XcFramework::from_plist(plist.as_bytes()).expect("the bench plist parses");
    let destination = SliceDestination::new("ios", "x86_64", Some(XcVariant::Simulator));
    let mut group = c.benchmark_group("swiftpm_xcframework");
    group.sample_size(10);
    group.bench_function("plist_parse_three_slices", |b| {
        b.iter(|| XcFramework::from_plist(black_box(plist.as_bytes())).expect("parses"));
    });
    group.bench_function("select_slice_matrix", |b| {
        b.iter(|| {
            framework
                .select_slice(black_box(&destination))
                .expect("selects");
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    bench_parse,
    bench_lower,
    bench_load,
    bench_resolve,
    bench_xcframework
);
criterion_main!(benches);
