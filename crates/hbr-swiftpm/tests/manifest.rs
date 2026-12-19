//! HM-21 declarative-manifest contract tests.
//!
//! Plan pin (milestones/HM-21.md A1): "Declarative manifests parse with
//! zero subprocess calls; imperative manifests fall back to `dump-package`
//! through `ToolDriver`."
//!
//! Re-pinned from the v1 HM-08 contract per the HM-21 scope: the settings
//! arrays are inside the subset now, the four extra target kinds parse,
//! and `UnsupportedReason` names the construct and its span (A3). The
//! full HM-21 pins live in `tests/hm21_pins.rs`.

use std::path::Path;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{PackageManifest, UnsupportedReason, parse_manifest};

/// A fully declarative manifest: tools-version header, platforms, products,
/// local + remote dependencies and the phase-1 target kinds.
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
    assert!(reason.span.start.line <= 1, "the header is the first line");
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
            "// swift-tools-version:5.9\nvar settings: [SwiftSetting] = []\nlet package = Package(name: \"X\")\n",
            "var",
        ),
    ] {
        let reason = parse_manifest(text).expect_err("imperative construct");
        assert!(
            reason
                .construct
                .to_lowercase()
                .contains(&needle.to_lowercase()),
            "the construct {reason:?} must name {needle:?}"
        );
    }
}

// The v1 pin counted `cSettings: []` as imperative; HM-21 moves the
// settings arrays inside the subset (scope: "settings arrays").
#[test]
fn hm21_settings_arrays_are_inside_the_subset() {
    let text = "// swift-tools-version:5.9\nlet package = Package(name: \"X\", targets: [.target(name: \"T\", cSettings: [.define(\"V\")])])\n";
    let manifest = parse_manifest(text).expect("settings arrays parse declaratively");
    assert_eq!(
        manifest.targets[0].c_settings,
        vec![hbr_swiftpm::SettingEntry::member("define", &["V"])],
        "cSettings entries are inside the subset now"
    );
}

// HM-21 A1: "Declarative manifests parse with zero subprocess calls;
// imperative manifests fall back to dump-package through ToolDriver."
#[test]
fn a1_imperative_manifests_fall_back_to_dump_package_through_tooldriver() {
    // The manifest uses an unsupported construct; the fallback drives
    // `swift package dump-package` through the ToolDriver seam and the
    // FakeDriver script serves the JSON — zero real tools (§A.12 T2).
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(
            0,
            br#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#.to_vec(),
            Vec::new(),
        ),
    )]);
    let text =
        "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";
    assert!(
        parse_manifest(text).is_err(),
        "manifest is outside the subset"
    );

    let manifest = hbr_swiftpm::load_package(
        &driver,
        Path::new("/tmp/hbr-spm-test-root"),
        &hbr_exec::EnvPolicy::from_env(
            &std::collections::BTreeMap::new(),
            Path::new("/tmp/hbr-spm-test-tmp"),
        )
        .scrub(),
        text,
    )
    .expect("fallback lowers via the scripted dump");
    assert_eq!(manifest.name, "Imperative");
    let invocations = driver.invocations();
    assert_eq!(
        invocations.len(),
        1,
        "exactly one dump-package invocation rode the seam"
    );
    assert_eq!(
        invocations[0].argv,
        vec![
            "swift".to_owned(),
            "package".to_owned(),
            "dump-package".to_owned()
        ]
    );
}

// HM-21 A3: "Unsupported syntax names the construct and its span."
#[test]
fn a1_unsupported_reason_is_structured_for_callers() {
    let reason = UnsupportedReason {
        construct: "`#if` compiler directive".to_owned(),
        detail: "compiler directives make the manifest imperative".to_owned(),
        span: hbr_diag::Span::new(hbr_swiftpm::MANIFEST_FILE, 2, 1, 2, 4),
    };
    assert!(reason.construct.contains("#if"));
    assert_eq!(reason.span.start.line, 2, "the span is carried");
}

#[test]
fn a1_the_same_declarative_manifest_parses_identically() {
    let first: PackageManifest = parse_manifest(DECLARATIVE).expect("first parse");
    let second: PackageManifest = parse_manifest(DECLARATIVE).expect("second parse");
    assert_eq!(first, second, "two runs produce identical manifests");
}
