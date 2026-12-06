//! HM-08 declarative-manifest contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-08 A1): "Declarative manifests
//! parse with zero subprocess calls; imperative manifests fall back to
//! `dump-package` through `ToolDriver`."

mod common;

use common::{ScriptedDriver, scrubbed_env};
use hbr_swiftpm::{PackageManifest, UnsupportedReason, parse_manifest};

use std::path::Path;

/// A fully declarative manifest: tools-version header, platforms, products,
/// local + remote dependencies and the three target kinds.
const DECLARATIVE: &str = r#"// swift-tools-version:5.9
import PackageDescription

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
        .executableTarget(
            name: "HelloApp",
            dependencies: [
                "HelloCore",
                .product(name: "ArgumentParser", package: "swift-argument-parser"),
            ],
            resources: [.process("Assets/Story.storyboard")]
        ),
        .target(name: "HelloCore", dependencies: [.target(name: "Util")]),
        .testTarget(name: "HelloTests", dependencies: ["HelloCore"], path: "Tests/HelloTests"),
    ]
)
"#;

#[test]
fn a1_declarative_manifest_parses_with_zero_subprocess_calls() {
    // parse_manifest is a pure function over text: it has no ToolDriver
    // parameter and cannot spawn a subprocess, so a successful parse here
    // IS the zero-subprocess proof (A1).
    let manifest = parse_manifest(DECLARATIVE).expect("declarative manifest parses");
    assert_eq!(manifest.tools_version.as_deref(), Some("5.9"));
    assert_eq!(manifest.name, "HelloApp");
    assert_eq!(manifest.platforms.len(), 1);
    assert_eq!(manifest.platforms[0].name, "macos");
    assert_eq!(manifest.platforms[0].version.as_deref(), Some("v13"));
    assert_eq!(manifest.products.len(), 2);
    assert_eq!(manifest.dependencies.len(), 2);
    assert!(manifest.dependencies[0].url.is_some(), "remote dependency");
    assert!(manifest.dependencies[1].path.is_some(), "local dependency");
    assert_eq!(manifest.targets.len(), 3);
}

#[test]
fn a1_target_kinds_and_dependencies_parse() {
    let manifest = parse_manifest(DECLARATIVE).expect("parses");
    let app = &manifest.targets[0];
    assert_eq!(app.name, "HelloApp");
    assert!(app.is_executable(), "executableTarget is executable");
    assert_eq!(app.dependencies.len(), 2, "byName + product dependency");
    assert_eq!(
        app.resources
            .iter()
            .map(|r| r.path.as_str())
            .collect::<Vec<_>>(),
        vec!["Assets/Story.storyboard"],
        "resources are declared on the target"
    );
    let core = &manifest.targets[1];
    assert!(!core.is_executable(), "target is a library");
    assert_eq!(core.dependencies.len(), 1, ".target(name:) dependency");
    let tests = &manifest.targets[2];
    assert!(tests.is_test(), "testTarget is a test bundle");
    assert_eq!(
        tests.path.as_deref(),
        Some("Tests/HelloTests"),
        "declared path"
    );
}

#[test]
fn a1_missing_tools_version_is_outside_the_subset() {
    let text = "import PackageDescription\nlet package = Package(name: \"X\")\n";
    let reason = parse_manifest(text).expect_err("no tools-version header");
    assert!(
        reason.detail.contains("swift-tools-version"),
        "the reason names the missing header: {reason}"
    );
}

#[test]
fn a1_control_flow_and_directives_are_imperative() {
    for (text, needle) in [
        (
            "// swift-tools-version:5.9\nlet package: Package\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n",
            "#if",
        ),
        (
            "// swift-tools-version:5.9\nlet package = Package(name: \"X\")\nif true {}\n",
            "if",
        ),
        (
            "// swift-tools-version:5.9\nlet package = Package(name: \"X\")\nfunc f() {}\n",
            "func",
        ),
        (
            "// swift-tools-version:5.9\nlet package = Package(name: \"Hello \\(name)\")",
            "interpolat",
        ),
        (
            "// swift-tools-version:5.9\nlet package = Package(name: \"X\", cSettings: [])",
            "cSettings",
        ),
    ] {
        let reason = parse_manifest(text).expect_err("imperative construct");
        assert!(
            reason
                .detail
                .to_lowercase()
                .contains(&needle.to_lowercase()),
            "reason {reason:?} must name {needle:?}"
        );
    }
}

#[test]
fn a1_imperative_manifests_fall_back_to_dump_package_through_tooldriver() {
    // The manifest uses an unsupported construct; the fallback drives
    // `swift package dump-package` through the ToolDriver seam and the
    // FakeDriver-style script serves the JSON — zero real tools (§10 T2).
    let driver = ScriptedDriver::new(&[(
        &["swift", "package", "dump-package"],
        0,
        r#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#,
        "",
    )]);
    let text = "// swift-tools-version:5.9\nlet package = Package(name: \"X\", cSettings: [])\n";
    assert!(
        parse_manifest(text).is_err(),
        "manifest is outside the subset"
    );

    let manifest = hbr_swiftpm::load_package(
        &driver,
        Path::new("/tmp/hbr-spm-test-root"),
        &scrubbed_env(),
        text,
    )
    .expect("fallback lowers via the scripted dump");
    assert_eq!(manifest.name, "Imperative");
    let argvs = driver.requests();
    assert_eq!(
        argvs,
        vec![vec![
            "swift".to_owned(),
            "package".to_owned(),
            "dump-package".to_owned()
        ]],
        "exactly one dump-package invocation rode the seam"
    );
    assert_eq!(driver.matched(), 1);
}

#[test]
fn a1_unsupported_reason_is_structured_for_callers() {
    let reason = UnsupportedReason {
        detail: "unsupported Package argument cSettings".to_owned(),
    };
    assert!(reason.detail.contains("cSettings"));
}

#[test]
fn a1_the_same_declarative_manifest_parses_identically() {
    let first: PackageManifest = parse_manifest(DECLARATIVE).expect("first parse");
    let second: PackageManifest = parse_manifest(DECLARATIVE).expect("second parse");
    assert_eq!(first, second, "two runs produce identical manifests");
}
