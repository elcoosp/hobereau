//! HM-21 `SwiftPM` benchmarks (criterion, `sample_size(10)` per §A.8): the
//! declarative manifest parse, the model lowering and the unified load
//! dispatch + fallback cache hit (HM-21 A1/A2).

use std::collections::BTreeMap;
use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_swiftpm::{DumpCache, PackageResolved, load_manifest, lower_package, parse_manifest};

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

const IMPERATIVE: &str =
    "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";

criterion_group!(benches, bench_parse, bench_lower, bench_load);
criterion_main!(benches);
