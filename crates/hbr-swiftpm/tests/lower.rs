//! HM-08 lowering contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-08 A3): "The `SwiftPM` target graph
//! lowers into `hbr-model` including testTarget and resource bundles."

use hbr_model::{Dependency, DependencyKind, Platform, Product};
use hbr_swiftpm::{PackageManifest, PackageResolved, lower_package, parse_manifest};

/// Declarative manifest with all three target kinds, resources and a local
/// + remote dependency.
const DECLARATIVE: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "HelloApp",
    platforms: [.macOS(.v13)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.2.0"),
        .package(path: "Vendor/LocalLib"),
    ],
    targets: [
        .executableTarget(
            name: "HelloApp",
            dependencies: ["HelloCore", .product(name: "ArgumentParser", package: "swift-argument-parser")],
            resources: [.process("Assets/Story.storyboard"), .copy("Fixtures/a.txt")]
        ),
        .target(name: "HelloCore", dependencies: [.target(name: "Util")]),
        .target(name: "Util"),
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

fn manifest() -> PackageManifest {
    parse_manifest(DECLARATIVE).expect("declarative manifest parses")
}

#[test]
fn a3_target_graph_lowers_into_the_canonical_model() {
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    assert_eq!(
        targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        vec!["HelloApp", "HelloCore", "HelloTests", "Util"],
        "targets are sorted by name for determinism"
    );
}

#[test]
fn a3_executable_targets_lower_to_applications() {
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    let app = &targets[0];
    assert_eq!(app.product, Product::Application);
    assert_eq!(
        app.platforms,
        vec![Platform::MacOs],
        "the platform set carries macOS in phase 1"
    );
    assert_eq!(app.min_os, "13.0", "the .macOS(.v13) pin becomes min_os");
    assert_eq!(
        app.deps,
        vec![
            Dependency::from_kind(DependencyKind::Product, "ArgumentParser"),
            Dependency::target("HelloCore"),
        ],
        "dependencies lower typed, sorted for determinism"
    );
}

#[test]
fn a3_library_targets_lower_to_static_libraries() {
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    let core = &targets[1];
    assert_eq!(core.product, Product::StaticLib);
    assert_eq!(core.deps, vec![Dependency::target("Util")]);
    let util = &targets[3];
    assert_eq!(util.product, Product::StaticLib);
    assert_eq!(util.deps, Vec::<Dependency>::new());
}

#[test]
fn a3_test_targets_lower_to_test_bundles() {
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    let tests = &targets[2];
    assert_eq!(
        tests.product,
        Product::TestBundle,
        "testTarget → TestBundle"
    );
    assert_eq!(tests.deps, vec![Dependency::target("HelloCore")]);
}

#[test]
fn a3_resource_bundles_lower_into_the_model() {
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    let app = &targets[0];
    assert_eq!(
        app.resources,
        vec![
            "Assets/Story.storyboard".to_owned(),
            "Fixtures/a.txt".to_owned(),
        ],
        "declared resources ride into Target.resources in declaration order"
    );
    assert_eq!(
        targets[1].resources,
        Vec::<String>::new(),
        "targets without resources lower empty"
    );
}

#[test]
fn a2_unpinned_remote_dependency_fails_closed() {
    // No Package.resolved at all.
    let error = lower_package(&manifest(), None).expect_err("no resolved file");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0502");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("swift-argument-parser"),
        "the unpinned dependency is named: {error:?}"
    );

    // A Package.resolved that pins something else.
    let other = PackageResolved::from_json(r#"{"pins": [], "version": 2}"#).expect("parses");
    let error = lower_package(&manifest(), Some(&other)).expect_err("pin missing");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0502");
}

#[test]
fn a2_pinned_remote_dependency_is_honored() {
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    assert_eq!(targets.len(), 4, "the pinned remote lets lowering proceed");
}

#[test]
fn local_path_dependencies_need_no_pin() {
    // The manifest has a local .package(path:) dependency; a resolved file
    // covering only the remote dep is sufficient (A2 pins remote deps).
    let resolved = PackageResolved::from_json(PINNED).expect("pins parse");
    let targets = lower_package(&manifest(), Some(&resolved)).expect("lowers");
    assert_eq!(targets[0].product, Product::Application);
}

#[test]
fn duplicate_target_names_fail_with_hbr_0506() {
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"D\",\n    targets: [\n        .target(name: \"Same\"),\n        .target(name: \"Same\"),\n    ]\n)\n",
    )
    .expect("parses");
    let error = lower_package(&manifest, None).expect_err("duplicate names");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0506");
}

#[test]
fn dependencies_on_undeclared_targets_fail_with_hbr_0506() {
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"D\",\n    targets: [\n        .target(name: \"A\", dependencies: [\"Missing\"]),\n    ]\n)\n",
    )
    .expect("parses");
    let error = lower_package(&manifest, None).expect_err("undeclared dependency");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0506");
    assert!(
        error.diagnostic().message().contains("Missing"),
        "the dangling dependency is named: {error:?}"
    );
}
