//! HM-21 acceptance-pin tests (milestones/HM-21.md).
//!
//! Every test quotes its pin verbatim in a comment above it, per the repo
//! TDD protocol (AGENTS.md §4). The seams: `parse_manifest` is pure text
//! (T1), the fallback rides the [`hbr_fixtures::FakeDriver`] seam (T2) and
//! goldens pin the parsed shape.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, golden_check_str};
use hbr_model::Product;
use hbr_swiftpm::{
    DumpCache, ManifestSource, PackageDescription, PackageManifest, SettingEntry, TargetKind,
    load_manifest, lower_package, parse_manifest,
};

/// A fully declarative manifest exercising the HM-21 subset: settings
/// arrays, `sources`, `exclude`, `publicHeadersPath` and the four extra
/// target kinds (`.macro`, `.plugin`, `.binaryTarget`, `.systemLibrary`).
const RICH_DECLARATIVE: &str = r#"// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "RichApp",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "RichCore", targets: ["RichCore"]),
        .executable(name: "RichApp", targets: ["RichApp"]),
    ],
    dependencies: [
        .package(path: "Vendor/LocalKit"),
    ],
    targets: [
        .executableTarget(
            name: "RichApp",
            dependencies: ["RichCore"],
            sources: ["Cmd", "Cmd/Internal"],
            exclude: ["Cmd/scratch.txt"],
            swiftSettings: [
                .enableUpcomingFeature("StrictConcurrency"),
                .unsafeFlags(["-warnings-as-errors"]),
            ],
            cSettings: [.define("BRIDGE_V2")],
            cxxSettings: [],
            linkerSettings: [.linkedLibrary("z")]
        ),
        .target(name: "RichCore", publicHeadersPath: "include"),
        .macro(name: "RichMacros"),
        .plugin(
            name: "RichPlugin",
            capability: .buildTool
        ),
        .binaryTarget(
            name: "PrebuiltKit",
            path: "Vendor/PrebuiltKit.xcframework"
        ),
        .binaryTarget(
            name: "RemoteKit",
            url: "https://example.com/RemoteKit.xcframework.zip",
            checksum: "a1b2c3d4e5f60718293a4b5c6d7e8f90"
        ),
        .systemLibrary(name: "LibZ", pkgConfig: "libz", path: "Vendor/LibZ")
    ]
)
"#;

/// The dump-package JSON served by the fake for imperative manifests.
const IMPERATIVE_DUMP: &str = r#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#;

/// A manifest outside the subset: a `#if` compiler directive at a known
/// byte offset (the A3 span evidence).
const IMPERATIVE: &str =
    "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";

fn fake_dump() -> FakeDriver {
    FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(0, IMPERATIVE_DUMP.as_bytes().to_vec(), Vec::new()),
    )])
}

fn scrubbed_env() -> BTreeMap<String, String> {
    hbr_exec::EnvPolicy::from_env(&BTreeMap::new(), Path::new("/tmp/hbr-spm-hm21-tmp")).scrub()
}

fn package_root() -> &'static Path {
    Path::new("/tmp/hbr-spm-hm21-root")
}

// HM-21 scope: "targets (.target, .executableTarget, .testTarget, .macro,
// .plugin, .binaryTarget, .systemLibrary), settings arrays, resources,
// exclude, sources, publicHeadersPath."
#[test]
fn the_hm21_subset_parses_the_full_declaration_surface() {
    let manifest = parse_manifest(RICH_DECLARATIVE).expect("the rich manifest parses");
    assert_eq!(manifest.name, "RichApp");
    assert_eq!(manifest.targets.len(), 7, "all declared targets");
    let kinds: Vec<(&str, Option<&str>)> = manifest
        .targets
        .iter()
        .map(|target| match &target.kind {
            TargetKind::Library { .. } => ("library", None),
            TargetKind::Executable => ("executable", None),
            TargetKind::Test => ("test", None),
            TargetKind::Macro => ("macro", None),
            TargetKind::Plugin { capability } => ("plugin", Some(capability.as_str())),
            TargetKind::Binary { .. } => ("binary", None),
            TargetKind::SystemLibrary => ("systemLibrary", None),
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("executable", None),
            ("library", None),
            ("macro", None),
            ("plugin", Some("buildTool")),
            ("binary", None),
            ("binary", None),
            ("systemLibrary", None)
        ],
        "the four extra target kinds parse with their payloads"
    );
    let binaries: Vec<&hbr_swiftpm::TargetDecl> = manifest
        .targets
        .iter()
        .filter(|target| matches!(target.kind, TargetKind::Binary { .. }))
        .collect();
    match &binaries[0].kind {
        TargetKind::Binary {
            location: hbr_swiftpm::BinaryLocation::Path(path),
        } => {
            assert_eq!(path, "Vendor/PrebuiltKit.xcframework");
        }
        other => panic!("the first binary target declares a path: {other:?}"),
    }
    match &binaries[1].kind {
        TargetKind::Binary {
            location: hbr_swiftpm::BinaryLocation::Url { url, checksum },
        } => {
            assert_eq!(url, "https://example.com/RemoteKit.xcframework.zip");
            assert_eq!(
                checksum.as_deref(),
                Some("a1b2c3d4e5f60718293a4b5c6d7e8f90")
            );
        }
        other => panic!("the second binary target declares a url: {other:?}"),
    }
    let system = &manifest.targets[6];
    assert_eq!(system.pkg_config.as_deref(), Some("libz"), "pkgConfig");
}

// HM-21 scope: "settings arrays".
#[test]
fn settings_arrays_parse_into_typed_entries() {
    let manifest = parse_manifest(RICH_DECLARATIVE).expect("parses");
    let app = &manifest.targets[0];
    assert_eq!(
        app.swift_settings,
        vec![
            SettingEntry::member("enableUpcomingFeature", &["StrictConcurrency"]),
            SettingEntry::member("unsafeFlags", &["-warnings-as-errors"]),
        ],
        "swiftSettings entries parse with their arguments"
    );
    assert_eq!(
        app.c_settings,
        vec![SettingEntry::member("define", &["BRIDGE_V2"])]
    );
    assert!(app.cxx_settings.is_empty(), "an empty array stays empty");
    assert_eq!(
        app.linker_settings,
        vec![SettingEntry::member("linkedLibrary", &["z"])]
    );
}

// HM-21 scope: "resources, exclude, sources, publicHeadersPath".
#[test]
fn sources_exclude_and_public_headers_path_parse() {
    let manifest = parse_manifest(RICH_DECLARATIVE).expect("parses");
    let app = &manifest.targets[0];
    assert_eq!(
        app.sources,
        vec!["Cmd".to_owned(), "Cmd/Internal".to_owned()],
        "declared sources ride on the target"
    );
    assert_eq!(
        app.exclude,
        vec!["Cmd/scratch.txt".to_owned()],
        "exclude globs ride on the target"
    );
    let core = &manifest.targets[1];
    assert_eq!(
        core.public_headers_path.as_deref(),
        Some("include"),
        "publicHeadersPath rides on the target"
    );
}

// HM-21 A1: "Declarative manifests parse with zero subprocess calls;
// imperative manifests fall back to dump-package through ToolDriver."
#[test]
fn a1_declarative_loads_with_zero_subprocess_calls() {
    let driver = fake_dump();
    let mut cache = DumpCache::new();
    let loaded = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        RICH_DECLARATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("the rich declarative manifest loads");
    assert_eq!(loaded.manifest.name, "RichApp");
    assert_eq!(
        loaded.source,
        ManifestSource::Declarative,
        "the declarative path is flagged as such"
    );
    assert!(
        driver.invocations().is_empty(),
        "A1: zero subprocess calls for a declarative manifest"
    );
}

// HM-21 A1: "Declarative manifests parse with zero subprocess calls;
// imperative manifests fall back to dump-package through ToolDriver."
#[test]
fn a1_imperative_manifest_falls_back_through_the_tool_driver() {
    let driver = fake_dump();
    let mut cache = DumpCache::new();
    let loaded = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        IMPERATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("the fallback produces the dumped manifest");
    assert_eq!(loaded.manifest.name, "Imperative");
    assert!(
        matches!(loaded.source, ManifestSource::DumpFallback { .. }),
        "the fallback is flagged to the caller"
    );
    let invocations = driver.invocations();
    assert_eq!(
        invocations.len(),
        1,
        "A1: exactly one dump-package invocation rides the seam"
    );
    assert_eq!(
        invocations[0].argv,
        vec![
            "swift".to_owned(),
            "package".to_owned(),
            "dump-package".to_owned()
        ]
    );
    // §A.6 hermeticity: the child env is exactly the whitelist keys
    // (TMPDIR is redirected under the package root by the loader, so the
    // assertion pins the key set, not the value).
    let expected_keys = ["PATH", "TMPDIR", "LANG", "ZERO_AR_DATE"];
    assert_eq!(
        invocations[0].env.len(),
        expected_keys.len(),
        "exactly the whitelist keys: {:?}",
        invocations[0].env.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        invocations[0].env.get("LANG").map(String::as_str),
        Some("C")
    );
    assert_eq!(
        invocations[0].env.get("ZERO_AR_DATE").map(String::as_str),
        Some("1")
    );
}

// HM-21 A2: "The dump-package result is cached by (manifest digest,
// toolchain fingerprint) and a second load performs zero subprocess calls."
#[test]
fn a2_dump_result_is_cached_by_digest_and_fingerprint() {
    let driver = fake_dump();
    let mut cache = DumpCache::new();

    let first = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        IMPERATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("first load dumps");
    assert_eq!(driver.invocations().len(), 1, "the miss invokes the tool");

    let second = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        IMPERATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("second load is a cache hit");
    assert_eq!(
        driver.invocations().len(),
        1,
        "A2: a second load with the same (digest, fingerprint) performs zero \
         subprocess calls"
    );
    assert_eq!(first.manifest, second.manifest, "the hit matches the dump");

    let other_toolchain = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        IMPERATIVE,
        "toolchain-fp-b",
        &mut cache,
    )
    .expect("a different toolchain fingerprint is a miss");
    assert_eq!(
        driver.invocations().len(),
        2,
        "A2: the toolchain fingerprint is part of the cache key"
    );
    assert_eq!(other_toolchain.manifest, first.manifest);
    assert_eq!(
        cache.len(),
        2,
        "the cache holds one entry per (digest, fingerprint) pair"
    );
}

// HM-21 A3: "Unsupported syntax names the construct and its span."
#[test]
fn a3_unsupported_syntax_names_the_construct_and_its_span() {
    let reason = parse_manifest(IMPERATIVE).expect_err("the #if directive is unsupported");
    assert!(
        reason.construct.contains("#if"),
        "the construct is named: {reason}"
    );
    // `#if` sits on line 2 (the header is line 1), column 1.
    assert_eq!(reason.span.file, "Package.swift", "the span names the file");
    assert_eq!(
        reason.span.start.line, 2,
        "the span points at the directive"
    );
    assert_eq!(reason.span.start.column, 1, "the directive starts the line");
    assert!(
        reason.span.end > reason.span.start,
        "the span covers the construct"
    );
    let diagnostic = hbr_swiftpm::SwiftpmError::ManifestUnsupported {
        reason: reason.clone(),
    }
    .diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-0507",
        "the unsupported manifest maps to its registered code"
    );
    assert!(
        diagnostic.message().contains("#if"),
        "the diagnostic names the construct"
    );
    assert!(
        diagnostic.message().contains("2:1"),
        "the diagnostic carries the span: {}",
        diagnostic.message()
    );
    assert!(
        diagnostic
            .labels()
            .iter()
            .any(|label| label.primary && label.span == reason.span),
        "the span rides the diagnostic as the primary label"
    );
}

// HM-21 A3, error-path variant: the construct and span reach the caller
// even when the fallback is not available (the load surfaces the reason).
#[test]
fn a3_the_fallback_flags_the_reason_with_its_span() {
    let driver = fake_dump();
    let mut cache = DumpCache::new();
    let loaded = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        IMPERATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("the fallback covers the unsupported manifest");
    match loaded.source {
        ManifestSource::DumpFallback { reason } => {
            assert!(reason.construct.contains("#if"), "construct: {reason}");
            assert!(reason.span.end > reason.span.start, "the span is present");
        }
        ManifestSource::Declarative => {
            panic!("expected the fallback source, got the declarative path")
        }
    }
}

// HM-21 A4: "The parser is total under proptest: no panics on arbitrary
// input."
mod totality {
    use super::*;

    use proptest::prelude::*;

    /// Realistic manifest fragments (balanced braces and member syntax)
    /// shuffled into token soup — closer to real Package.swift bytes than
    /// arbitrary unicode.
    fn token_soup() -> impl Strategy<Value = String> {
        const FRAGMENTS: [&str; 16] = [
            "// swift-tools-version:5.9",
            "let package = Package(",
            "name: \"X\"",
            ".target(name: \"T\")",
            "[",
            "]",
            "(",
            ")",
            ",",
            ":",
            "#if os(macOS)",
            "\\(interpolated)",
            "\"string \\(x) literal\"",
            "/* block",
            "swiftSettings: []",
            "$invalid",
        ];
        proptest::collection::vec(proptest::sample::select(FRAGMENTS.to_vec()), 0..=24).prop_map(
            |pieces| {
                let mut text = String::new();
                for piece in pieces {
                    text.push_str(piece);
                    text.push('\n');
                }
                text
            },
        )
    }

    proptest! {
        #[test]
        fn a4_no_panic_on_arbitrary_input(text in proptest::string::string_regex(".*").unwrap()) {
            let _ = parse_manifest(&text);
        }
    }

    proptest! {
        #[test]
        fn a4_no_panic_on_manifest_shaped_soup(soup in token_soup()) {
            let _ = parse_manifest(&soup);
        }
    }
}

// HM-21 deliverable: "typed PackageDescription serde model".
#[test]
fn the_typed_package_description_model_decodes_the_dump_schema() {
    let json = r#"{
        "name": "Dumped",
        "platforms": [{"platform": "macos", "version": "13.0"}],
        "products": [
            {"name": "DumpedKit", "type": {"library": ["automatic"]}, "targets": ["DumpedLib"]}
        ],
        "dependencies": [
            {"identity": "swift-log", "url": "https://github.com/apple/swift-log", "requirement": {"range": ["1.0.0..<2.0.0"]}}
        ],
        "targets": [
            {
                "name": "DumpedLib",
                "type": "library",
                "dependencies": [{"by_name": "DumpedBin"}],
                "sources": ["Src"]
            },
            {"name": "DumpedBin", "type": "binary", "path": "Vendor/Bin.xcframework"},
            {"name": "DumpedMacro", "type": "macro", "dependencies": []}
        ]
    }"#;
    let description = PackageDescription::from_json(json).expect("the typed model decodes");
    assert_eq!(description.name.as_deref(), Some("Dumped"));
    let manifest: PackageManifest = description.into_manifest().expect("the dump lowers");
    assert_eq!(manifest.name, "Dumped");
    assert_eq!(
        manifest.dependencies[0].requirement.as_deref(),
        Some("range 1.0.0..<2.0.0"),
        "the dump requirement renders into the declaration"
    );
    assert_eq!(manifest.products.len(), 1);
    assert_eq!(manifest.targets.len(), 3);
    assert!(matches!(
        manifest.targets[0].kind,
        TargetKind::Library { .. }
    ));
    assert_eq!(
        manifest.targets[0].sources,
        vec!["Src".to_owned()],
        "dumped sources ride into the declaration"
    );
    assert!(
        matches!(manifest.targets[1].kind, TargetKind::Binary { .. }),
        "a dumped binary target keeps its kind"
    );
    assert!(matches!(manifest.targets[2].kind, TargetKind::Macro));
}

// HM-21 lowering surface: the parsed subset carries forward into the
// canonical model (declared sources and header dirs are data, not disk
// walks; settings lowering is HM-23).
#[test]
fn the_hm21_surface_lowers_into_the_canonical_model() {
    let manifest = parse_manifest(RICH_DECLARATIVE).expect("parses");
    let targets = lower_package(&manifest, None).expect("lowers without pins (path deps only)");
    let by_name: BTreeMap<String, Product> = targets
        .iter()
        .map(|target| (target.name.clone(), target.product))
        .collect();
    assert_eq!(
        by_name.get("RichMacros").copied(),
        Some(Product::Macro),
        "macro targets lower to the host-platform macro product (HM-44)"
    );
    assert_eq!(by_name.get("RichPlugin").copied(), Some(Product::Bundle));
    assert_eq!(
        by_name.get("PrebuiltKit").copied(),
        Some(Product::XCFramework),
        "binary targets lower to the XCFramework product"
    );
    assert_eq!(
        by_name.get("LibZ").copied(),
        Some(Product::StaticLib),
        "system libraries lower to the library product"
    );
    let app = targets
        .iter()
        .find(|target| target.name == "RichApp")
        .expect("the app target lowers");
    assert_eq!(
        app.sources,
        vec!["Cmd".to_owned(), "Cmd/Internal".to_owned()],
        "declared sources ride into the model"
    );
    let core = targets
        .iter()
        .find(|target| target.name == "RichCore")
        .expect("the core target lowers");
    assert_eq!(
        core.headers,
        vec!["include".to_owned()],
        "publicHeadersPath rides into the model headers"
    );
}

// HM-21 deliverable: "Tests: T2 (FakeDriver and goldens) encoding every
// acceptance pin." The parsed rich manifest is pinned by a golden.
#[test]
fn the_parsed_rich_manifest_matches_the_schema_golden() {
    let manifest = parse_manifest(RICH_DECLARATIVE).expect("parses");
    let rendered = serde_json::to_string_pretty(&manifest).expect("manifest serializes");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/spm_manifest_hm21.json");
    golden_check_str(&golden, &rendered).expect("the golden matches");
}

// The subset boundary stays honest: conditional settings are outside the
// flat-settings subset (A3 names them, the fallback takes over).
#[test]
fn conditional_settings_are_outside_the_subset_with_a_span() {
    let text = "// swift-tools-version:5.9\nlet package = Package(\n    name: \"X\",\n    targets: [.target(name: \"T\", swiftSettings: [.when(platforms: [.macOS])])]\n)\n";
    let reason = parse_manifest(text).expect_err("conditional settings are outside the subset");
    assert!(
        reason.construct.contains(".when"),
        "the construct is named: {reason}"
    );
    let at = text.find(".when").expect("present");
    let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    assert_eq!(
        reason.span.start.column,
        u32::try_from(at - line_start + 1).expect("line fits in u32"),
        "the span points at the construct (1-based column)"
    );
    assert_eq!(reason.span.start.line, 4, "the construct is on line 4");
}

// A `let` variable before the Package call is imperative (the dump fallback
// covers it) — the v1 FORBIDDEN_WORDS scan with spans.
#[test]
fn variable_declarations_stay_outside_the_subset() {
    let text = "// swift-tools-version:5.9\nlet settings: [SwiftSetting] = []\nlet package = Package(name: \"X\")\n";
    let reason = parse_manifest(text).expect_err("variables are imperative");
    assert!(reason.construct.contains("let"), "construct: {reason}");
    assert_eq!(
        reason.span.start.line, 2,
        "the variable declaration is on line 2"
    );
    assert_eq!(reason.span.start.column, 1);
}

// The load path dispatches both kinds through one call (the capability
// hbr-cli consumes; the v1 hand-rolled orchestration is superseded).
#[test]
fn the_load_dispatch_keeps_the_declarative_path_pure() {
    let driver = fake_dump();
    let mut cache = DumpCache::new();
    let root = Arc::new(package_root().to_path_buf());
    let _ = &root;
    let declarative = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        RICH_DECLARATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("declarative loads");
    let imperative = load_manifest(
        &driver,
        package_root(),
        &scrubbed_env(),
        IMPERATIVE,
        "toolchain-fp-a",
        &mut cache,
    )
    .expect("imperative loads through the fallback");
    assert!(matches!(declarative.source, ManifestSource::Declarative));
    assert!(matches!(
        imperative.source,
        ManifestSource::DumpFallback { .. }
    ));
    assert_eq!(
        driver.invocations().len(),
        1,
        "only the imperative manifest spawned a subprocess"
    );
}
