//! HM-23 pin contract tests (`SwiftPM` III: lowering into the model).
//! Every acceptance pin from `milestones/HM-23.md` is quoted verbatim above
//! the test that encodes it (§10 testing tiers). Discovery runs against a
//! real on-disk fixture tree (the T2 tier: real file system, no toolchain).

use std::fs;
use std::path::{Path, PathBuf};

use hbr_diag::Severity;
use hbr_fixtures::golden_check_str;
use hbr_model::Product;
use hbr_swiftpm::{
    PackageManifest, PackageResolved, ResourceRule, lower_package_at, parse_manifest,
};

/// Writes a fixture file under `root`, creating parent directories.
fn write(root: &Path, rel: &str, body: &str) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdirs");
    fs::write(&path, body).expect("write fixture file");
    path
}

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-swiftpm-hm23-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The A1/A2 fixture package: executable with declared resources, a test
/// target, a C target and a plain library; several hidden/ignored entries.
const MANIFEST: &str = r#"// swift-tools-version:5.9
let package = Package(
    name: "DemoPkg",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(
            name: "HelloApp",
            resources: [.process("Assets/Story.storyboard"), .copy("Fixtures")],
            exclude: ["Scratch", "Notes/secret.txt"]
        ),
        .target(name: "MyClib"),
        .target(name: "Util"),
        .testTarget(name: "HelloTests", dependencies: ["Util"]),
    ]
)
"#;

fn resolved() -> Option<PackageResolved> {
    None
}

/// Builds the A1 fixture tree: real files on disk under the temp root.
fn a1_fixture(name: &str) -> FixtureGuard {
    let guard = FixtureGuard::new(name);
    let root = guard.path("pkg");
    write(&root, "Sources/HelloApp/main.swift", "print(1)");
    write(
        &root,
        "Sources/HelloApp/Assets/Story.storyboard",
        "<storyboard/>",
    );
    write(&root, "Sources/HelloApp/Fixtures/a.txt", "a");
    write(&root, "Sources/HelloApp/Fixtures/b.txt", "b");
    write(
        &root,
        "Sources/MyClib/src/mine.c",
        "int mine(void){return 0;}",
    );
    write(&root, "Sources/MyClib/include/MyClib.h", "int mine(void);");
    write(&root, "Sources/MyClib/include/inner.h", "int inner(void);");
    write(&root, "Sources/Util/util.swift", "func util() {}");
    write(&root, "Tests/HelloTests/tests.swift", "func t() {}");
    guard
}

/// A1: "The `SwiftPM` target graph lowers into `hbr-model` including testTarget
/// and resource bundles."
#[test]
fn a1_target_graph_lowers_with_test_target_and_resource_bundles() {
    let guard = a1_fixture("a1");
    let root = guard.path("pkg");
    let manifest: PackageManifest = parse_manifest(MANIFEST).expect("manifest parses");
    let lowered =
        lower_package_at(&root, &manifest, resolved().as_ref()).expect("lowers end to end");

    // The testTarget lowers as the test bundle.
    let tests = lowered
        .targets
        .iter()
        .find(|target| target.name == "HelloTests")
        .expect("test target lowers");
    assert_eq!(
        tests.product,
        Product::TestBundle,
        "testTarget → TestBundle"
    );

    // The declared resources discover real files and bundle as
    // `<Pkg>_<Target>.bundle` (SwiftPM `manifest.displayName + "_" + name`).
    let app = lowered
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("app target lowers");
    assert_eq!(
        app.resources,
        vec![
            "Sources/HelloApp/Assets/Story.storyboard".to_owned(),
            "Sources/HelloApp/Fixtures/a.txt".to_owned(),
            "Sources/HelloApp/Fixtures/b.txt".to_owned(),
        ],
        "resources are the discovered paths, sorted; a declared resource          directory matches every file under it (SwiftPM descendant matching)"
    );
    let bundle = lowered
        .resource_bundles
        .iter()
        .find(|bundle| bundle.target == "HelloApp")
        .expect("the resource bundle lowers");
    assert_eq!(bundle.bundle_name, "DemoPkg_HelloApp");
    assert!(
        bundle.accessor_source.contains("DemoPkg_HelloApp"),
        "the synthesized `Bundle.module` accessor bakes the bundle name in"
    );
    assert!(
        bundle.accessor_source.contains(".bundle"),
        "the accessor probes the `<Pkg>_<Target>.bundle` path"
    );
    // Targets without resources produce no bundle record.
    assert!(
        !lowered
            .resource_bundles
            .iter()
            .any(|bundle| bundle.target == "Util"),
        "no bundle for a target without resources"
    );
}

/// A1 companion: declared `.process`/`.copy` rules ride with the discovered
/// files (HM-23 scope: "Resources .process/.copy").
#[test]
fn a1_resource_rules_ride_with_discovered_files() {
    let guard = a1_fixture("a1rules");
    let root = guard.path("pkg");
    let manifest: PackageManifest = parse_manifest(MANIFEST).expect("manifest parses");
    let lowered = lower_package_at(&root, &manifest, resolved().as_ref()).expect("lowers");
    let bundle = lowered
        .resource_bundles
        .iter()
        .find(|bundle| bundle.target == "HelloApp")
        .expect("bundle present");
    let rules: Vec<(String, ResourceRule)> = bundle
        .resources
        .iter()
        .map(|resource| (resource.path.clone(), resource.rule))
        .collect();
    assert!(rules.contains(&(
        "Sources/HelloApp/Assets/Story.storyboard".to_owned(),
        ResourceRule::Process
    )));
    // `.copy("Fixtures")` covers the directory and every file under it.
    assert!(
        rules.contains(&(
            "Sources/HelloApp/Fixtures/a.txt".to_owned(),
            ResourceRule::Copy
        )),
        "files under a declared .copy directory inherit the rule: {rules:?}"
    );
    assert!(
        rules.contains(&(
            "Sources/HelloApp/Fixtures/b.txt".to_owned(),
            ResourceRule::Copy
        )),
        "every file under the declared directory carries the rule: {rules:?}"
    );
}

/// A2: "Source discovery is sorted and ignores excluded and hidden files
/// exactly as `SwiftPM` does (fixture matrix)."
#[test]
fn a2_source_discovery_is_sorted_and_ignores_excluded_and_hidden() {
    let guard = a1_fixture("a2");
    let root = guard.path("pkg");
    // Hidden and ignored entries SwiftPM skips: dot files, dot directories,
    // an .xcodeproj directory, a versioned manifest at the package root and
    // the declared exclusions.
    let pkg = guard.path("pkg");
    write(&pkg, "Sources/HelloApp/.dot.swift", "bogus");
    write(&pkg, "Sources/HelloApp/.hidden/inside.swift", "bogus");
    write(
        &pkg,
        "Sources/HelloApp/App.xcodeproj/project.pbxproj",
        "bogus",
    );
    write(&pkg, "Sources/HelloApp/Scratch/junk.swift", "bogus");
    write(&pkg, "Sources/HelloApp/Notes/secret.txt", "bogus");
    write(&pkg, "Package@swift-5.9.swift", "bogus");
    write(&pkg, "Sources/Util/zzz.swift", "func zzz() {}");
    write(&pkg, "Sources/Util/aaa.swift", "func aaa() {}");

    let manifest: PackageManifest = parse_manifest(MANIFEST).expect("manifest parses");
    let lowered = lower_package_at(&root, &manifest, resolved().as_ref()).expect("lowers");
    let util = lowered
        .targets
        .iter()
        .find(|target| target.name == "Util")
        .expect("util target lowers");
    assert_eq!(
        util.sources,
        vec![
            "Sources/Util/aaa.swift".to_owned(),
            "Sources/Util/util.swift".to_owned(),
            "Sources/Util/zzz.swift".to_owned(),
        ],
        "discovered sources are sorted"
    );
    let app = lowered
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("app target lowers");
    assert!(
        !app.sources.iter().any(|path| path.contains(".dot")
            || path.contains(".hidden")
            || path.contains("xcodeproj")
            || path.contains("Scratch")
            || path.contains("secret")),
        "hidden and excluded files are ignored: {:?}",
        app.sources
    );
}

/// A2 companion: the target-path resolution matrix — declared `path:`,
/// the `src/` fallback root, the whole-predefined-dir rule for a single
/// target at tools ≥ 5.9, and the module-not-found failure.
#[test]
fn a2_target_path_resolution_matrix() {
    let guard = FixtureGuard::new("a2paths");

    // Declared `path:` override.
    let root = guard.path("declared");
    write(&root, "Vendor/LocalKit/kit.swift", "struct K {}");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"LocalKit\", path: \"Vendor/LocalKit\")]\n)\n",
    )
    .expect("parses");
    let lowered = lower_package_at(&root, &manifest, None).expect("declared path lowers");
    assert_eq!(
        lowered.targets[0].sources,
        vec!["Vendor/LocalKit/kit.swift".to_owned()]
    );

    // `src/` is the third predefined root; `Sources` is absent here.
    let root = guard.path("srcroot");
    write(&root, "src/Solo/one.swift", "let x = 1");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Solo\")]\n)\n",
    )
    .expect("parses");
    let lowered = lower_package_at(&root, &manifest, None).expect("src root lowers");
    assert_eq!(
        lowered.targets[0].sources,
        vec!["src/Solo/one.swift".to_owned()]
    );

    // A single target may occupy the whole predefined directory (tools ≥ 5.9).
    let root = guard.path("wholedir");
    write(&root, "Sources/only.swift", "let x = 1");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Solo\")]\n)\n",
    )
    .expect("parses");
    let lowered = lower_package_at(&root, &manifest, None).expect("whole dir lowers");
    assert_eq!(
        lowered.targets[0].sources,
        vec!["Sources/only.swift".to_owned()]
    );

    // No source directory: fail closed with the SwiftPM-shaped message.
    let root = guard.path("missing");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Solo\")]\n)\n",
    )
    .expect("parses");
    let error = lower_package_at(&root, &manifest, None).expect_err("no sources");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0513");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("Source files for target Solo should be located under"),
        "the diagnostic mirrors SwiftPM's module-not-found text: {error:?}"
    );
}

/// A3: "A C target's public include directory yields a synthesized module
/// map equal to `SwiftPM`'s (golden)."
#[test]
fn a3_c_include_dir_yields_a_synthesized_module_map_golden() {
    let guard = a1_fixture("a3");
    let root = guard.path("pkg");
    let manifest: PackageManifest = parse_manifest(MANIFEST).expect("manifest parses");
    let lowered = lower_package_at(&root, &manifest, resolved().as_ref()).expect("lowers");
    let map = lowered
        .module_maps
        .iter()
        .find(|map| map.target == "MyClib")
        .expect("the C target synthesizes a module map");
    assert_eq!(map.c99name, "MyClib");
    // SwiftPM's ModuleMapGenerator: the umbrella header wins when
    // `<include>/<c99name>.h` exists (Sources/PackageLoading/
    // ModuleMapGenerator.swift `determineModuleMapType`).
    golden_check_str(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm23_module_map.txt"),
        &map.content,
    )
    .expect("module map matches the golden");
}

/// A3 companion: the c99 name mangling and the umbrella-directory fallback
/// (no `<c99name>.h` umbrella → `umbrella "<dir>"`).
#[test]
fn a3_module_map_covers_mangling_and_umbrella_directory() {
    let guard = FixtureGuard::new("a3rules");
    let root = guard.path("pkg");
    write(&root, "Sources/My-Clib/src/a.c", "int a(void);");
    write(&root, "Sources/My-Clib/include/alpha.h", "int alpha(void);");
    write(&root, "Sources/My-Clib/include/beta.h", "int beta(void);");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"My-Clib\")]\n)\n",
    )
    .expect("parses");
    let lowered = lower_package_at(&root, &manifest, None).expect("lowers");
    let map = lowered
        .module_maps
        .iter()
        .find(|map| map.target == "My-Clib")
        .expect("module map present");
    assert_eq!(map.c99name, "My_Clib", "c99 mangling maps `-` to `_`");
    assert_eq!(
        map.content, "module My_Clib {\n    umbrella \"include\"\n    export *\n}\n\n",
        "the umbrella-directory fallback mirrors SwiftPM's generator"
    );
}

/// A4: "Features newer than the declared tools-version produce a diagnostic
/// instead of silently applying."
#[test]
fn a4_feature_newer_than_tools_version_produces_a_diagnostic() {
    let guard = FixtureGuard::new("a4");
    let root = guard.path("pkg");
    write(&root, "Sources/Lib/lib.swift", "struct L {}");
    // `enableUpcomingFeature` is PackageDescription 5.8; tools 5.7 must not
    // silently apply it.
    let manifest = parse_manifest(
        "// swift-tools-version:5.7\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Lib\", swiftSettings: [.enableUpcomingFeature(\"ConciseMagicFile\")])]\n)\n",
    )
    .expect("parses");
    let error = lower_package_at(&root, &manifest, None).expect_err("gated feature must diagnose");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0514");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("enableUpcomingFeature"),
        "the diagnostic names the member: {error:?}"
    );
    assert!(
        error.diagnostic().message().contains("5.8"),
        "the diagnostic names the required tools version: {error:?}"
    );

    // `swiftLanguageMode` is PackageDescription 6.0; tools 5.9 gates it.
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Lib\", swiftSettings: [.swiftLanguageMode(.v5)])]\n)\n",
    )
    .expect("parses");
    let error = lower_package_at(&root, &manifest, None).expect_err("gated member");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0514");
    assert!(
        error.diagnostic().message().contains("swiftLanguageMode"),
        "the diagnostic names the member: {error:?}"
    );
}

/// A4 companion: at the declared tools version the setting applies to the
/// model target layer, mapped exactly as `SwiftPM`'s assignment table does.
#[test]
fn a4_settings_at_the_declared_tools_version_lower_into_the_model() {
    let guard = FixtureGuard::new("a4apply");
    let root = guard.path("pkg");
    write(&root, "Sources/Lib/lib.swift", "struct L {}");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(\n        name: \"Lib\",\n        swiftSettings: [\n            .enableUpcomingFeature(\"ConciseMagicFile\"),\n            .define(\"DEBUG_FLAG\"),\n            .unsafeFlags([\"-strict-concurrency=complete\"]),\n        ],\n        cSettings: [.headerSearchPath(\"include\"), .define(\"C_FLAG\")],\n        linkerSettings: [.linkedLibrary(\"m\"), .linkedFramework(\"Cocoa\")]\n    )]\n)\n",
    )
    .expect("parses");
    let lowered = lower_package_at(&root, &manifest, None).expect("lowers");
    let settings = &lowered.targets[0].settings;
    assert_eq!(
        settings.get("OTHER_SWIFT_FLAGS").map(String::as_str),
        Some("-enable-upcoming-feature ConciseMagicFile -strict-concurrency=complete"),
        "swift flags accumulate in declaration order (SwiftPM assignment table)"
    );
    assert_eq!(
        settings
            .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
            .map(String::as_str),
        Some("SWIFT_PACKAGE DEBUG DEBUG_FLAG"),
        "the SwiftPM default conditions precede the manifest define"
    );
    assert_eq!(
        settings
            .get("GCC_PREPROCESSOR_DEFINITIONS")
            .map(String::as_str),
        Some("C_FLAG")
    );
    assert_eq!(
        settings.get("HEADER_SEARCH_PATHS").map(String::as_str),
        Some("include")
    );
    assert_eq!(
        settings.get("LINK_LIBRARIES").map(String::as_str),
        Some("m"),
        "SwiftPM maps linkedLibrary to LINK_LIBRARIES"
    );
    assert_eq!(
        settings.get("LINK_FRAMEWORKS").map(String::as_str),
        Some("Cocoa"),
        "SwiftPM maps linkedFramework to LINK_FRAMEWORKS"
    );
    // The tools version sets the default `SWIFT_VERSION` (SwiftPM's default
    // assignment: tools 5.9 → swift language 5).
    assert_eq!(settings.get("SWIFT_VERSION").map(String::as_str), Some("5"));
}

/// A4 companion: members outside the phase-1 mapping fail closed (P2:
/// never silently skip) instead of being dropped.
#[test]
fn a4_unmapped_settings_member_fails_closed() {
    let guard = FixtureGuard::new("a4unknown");
    let root = guard.path("pkg");
    write(&root, "Sources/Lib/lib.swift", "struct L {}");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Lib\", swiftSettings: [.strictMemorySafety()])]\n)\n",
    )
    .expect("parses");
    let error = lower_package_at(&root, &manifest, None).expect_err("unmapped member");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0515");
    assert!(
        error.diagnostic().message().contains("strictMemorySafety"),
        "the diagnostic names the member: {error:?}"
    );
}

/// The declaration-only lowering keeps the HM-21 contract: no file system,
/// settings now lowered (HM-23) but no discovery.
#[test]
fn declaration_only_lowering_maps_settings_without_discovery() {
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Lib\", swiftSettings: [.define(\"A\")])]\n)\n",
    )
    .expect("parses");
    let targets = hbr_swiftpm::lower_package(&manifest, None).expect("lowers");
    assert_eq!(
        targets[0].sources,
        Vec::<String>::new(),
        "no fs, no discovery"
    );
    assert_eq!(
        targets[0]
            .settings
            .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
            .map(String::as_str),
        Some("SWIFT_PACKAGE DEBUG A")
    );
}

/// Mixed-language sources stay fenced (HM-43): a target with both Swift and
/// C sources fails closed, mirroring `SwiftPM`'s mixed-sources error.
#[test]
fn mixed_language_sources_fail_closed() {
    let guard = FixtureGuard::new("mixed");
    let root = guard.path("pkg");
    write(&root, "Sources/Mix/a.swift", "let x = 1");
    write(&root, "Sources/Mix/b.c", "int b(void){return 0;}");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Mix\")]\n)\n",
    )
    .expect("parses");
    let error = lower_package_at(&root, &manifest, None).expect_err("mixed sources");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0513");
    assert!(
        error.diagnostic().message().contains("mixed language"),
        "the diagnostic mirrors SwiftPM's mixed-sources text: {error:?}"
    );
}

/// The diagnostic parity: every HM-23 error keeps the crate origin context.
#[test]
fn hm23_errors_carry_the_crate_origin() {
    let guard = FixtureGuard::new("origin");
    let root = guard.path("pkg");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    targets: [.target(name: \"Ghost\")]\n)\n",
    )
    .expect("parses");
    let error = lower_package_at(&root, &manifest, None).expect_err("no sources");
    assert_eq!(
        error
            .diagnostic()
            .context()
            .get("origin")
            .map(String::as_str),
        Some("hbr-swiftpm")
    );
    assert_eq!(
        error.diagnostic().severity(),
        Severity::Error,
        "discovery failures are hard errors, not warnings"
    );
}
