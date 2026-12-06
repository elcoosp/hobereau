//! HM-08 `SwiftPM` benchmarks (criterion, `sample_size(10)` per §10): the
//! declarative manifest parse and the model lowering.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_swiftpm::{PackageResolved, lower_package, parse_manifest};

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

criterion_group!(benches, bench_parse, bench_lower);
criterion_main!(benches);
