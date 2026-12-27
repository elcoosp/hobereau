//! HM-55 corpus-exposed `SwiftPM` lowering fixes: `SwiftPM` compiles every
//! Objective-C source with ARC (its clang invocation always carries
//! `-fobjc-arc`), so the lowered target settings carry the
//! `CLANG_ENABLE_OBJC_ARC` default the compile flags catalog maps.

use std::path::PathBuf;

use hbr_swiftpm::{lower_package_at, parse_manifest};

fn scratch(label: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("hbr-swiftpm-hm55-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root");
    root
}

#[test]
fn swiftpm_lowers_the_objc_arc_default_into_the_target_settings() {
    let root = scratch("arc");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Lib")).expect("target dir");
    std::fs::write(pkg.join("Sources/Lib/lib.swift"), "struct L {}\n").expect("source");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let settings = &lowered.targets[0].settings;
    assert_eq!(
        settings.get("CLANG_ENABLE_OBJC_ARC").map(String::as_str),
        Some("YES"),
        "SwiftPM compiles Objective-C with ARC by default"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// The Swift 6.3 `dump-package` output names the platform field
// `platformName` (with an `options` array) and a plain target type
// `regular`; the dump model accepts that shape (recorded from the
// sentry-cocoa / composable-architecture corpus dumps).
#[test]
fn swift_6_3_dump_package_platform_shape_decodes() {
    let json = r#"{
        "name": "Corpus",
        "platforms": [
            {"options": [], "platformName": "ios", "version": "15.0"},
            {"options": [], "platformName": "macos", "version": "12.0"}
        ],
        "products": [
            {"name": "Corpus", "settings": [], "targets": ["Corpus"], "type": {"library": ["automatic"]}}
        ],
        "dependencies": [
            {"sourceControl": [{
                "identity": "kscrash",
                "location": {"remote": [{"urlString": "https://github.com/getsentry/KSCrash.git"}]},
                "productFilter": null,
                "requirement": {"revision": ["054badc5466f3a02b5076ef6234989990de2392e"]},
                "traits": [{"condition": {"traits": ["NoUIFramework"]}, "name": "NoUIFramework"}]
            }]},
            {"fileSystem": [{
                "identity": "local",
                "path": "Tests/Local",
                "productFilter": null,
                "traits": []
            }]}
        ],
        "targets": [
            {
                "checksum": "abc",
                "dependencies": [],
                "exclude": [],
                "name": "Corpus",
                "packageAccess": false,
                "resources": [],
                "settings": [],
                "type": "binary",
                "url": "https://example.invalid/Corpus.zip"
            }
        ],
        "toolsVersion": {"_version": "5.9.0", "experimentalFeatures": []},
        "traits": []
    }"#;
    let description = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the Swift 6.3 dump schema decodes");
    let manifest = description.into_manifest().expect("the dump lowers");
    assert_eq!(manifest.name, "Corpus");
    assert_eq!(
        manifest
            .platforms
            .iter()
            .map(|platform| (platform.name.as_str(), platform.version.as_deref()))
            .collect::<Vec<_>>(),
        vec![("ios", Some("15.0")), ("macos", Some("12.0"))],
        "the platformName shape lowers into the platform declarations"
    );
    assert_eq!(
        manifest.dependencies[0].url.as_deref(),
        Some("https://github.com/getsentry/KSCrash.git"),
        "the remote URL rides through"
    );
    assert_eq!(
        manifest.dependencies[1].path.as_deref(),
        Some("Tests/Local"),
        "the filesystem dependency path rides through"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// `dump-package` prints the declared deployment versions as dotted strings
// (`"12.0"`), where the declarative manifest carries `v12` tokens; the
// lowering accepts both spellings.
#[test]
fn swift_6_3_dump_package_platform_versions_lower() {
    let json = r#"{
        "name": "Sparkle",
        "platforms": [{"options": [], "platformName": "macos", "version": "12.0"}],
        "products": [{"name": "Sparkle", "settings": [], "targets": ["Sparkle"], "type": {"library": ["automatic"]}}],
        "dependencies": [],
        "targets": [{
            "checksum": "f5328479d1cc4474e22ee872b4bba05f1db736490aedf9edfa50cf07f98a6c15",
            "dependencies": [],
            "exclude": [],
            "name": "Sparkle",
            "packageAccess": false,
            "resources": [],
            "settings": [],
            "type": "binary",
            "url": "https://github.com/sparkle-project/Sparkle/releases/download/2.11.0/Sparkle-for-Swift-Package-Manager.zip"
        }],
        "toolsVersion": {"_version": "5.5.0", "experimentalFeatures": []},
        "traits": []
    }"#;
    let description = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the Sparkle Swift 6.3 dump schema decodes");
    let manifest = description.into_manifest().expect("the dump lowers");
    let lowered = hbr_swiftpm::lower_package(&manifest, None)
        .expect("the dotted platform version lowers into the canonical model");
    assert_eq!(
        lowered[0].min_os, "12.0",
        "the dumped dotted platform version lowers to the deployment string"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// Real SwiftPM manifests spell the tools-version header with a space after
// the colon (`// swift-tools-version: 6.1`, the composable-architecture
// dependency graph); SwiftPM accepts it, so the declarative lane does too.
#[test]
fn swift_tools_version_header_accepts_whitespace_after_the_colon() {
    let manifest = parse_manifest(
        "// swift-tools-version: 6.1\nimport PackageDescription\nlet package = Package(\n    \
         name: \"P\",\n    targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the spaced tools-version header is inside the declarative subset");
    assert_eq!(manifest.tools_version.as_deref(), Some("6.1"));
    assert_eq!(manifest.targets[0].name, "Lib");
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM package identities are case-insensitive (`package: "KSCrash"` in
// a target dependency resolves the `kscrash` identity derived from
// `https://github.com/getsentry/KSCrash.git` — the sentry-cocoa graph).
#[test]
fn product_dependencies_match_package_identities_case_insensitively() {
    let manifest = parse_manifest(
        "// swift-tools-version:6.0\nlet package = Package(\n    name: \"Sentry\",\n    \
         dependencies: [\n        .package(url: \"https://github.com/getsentry/KSCrash.git\", \
         revision: \"054badc5466f3a02b5076ef6234989990de2392e\"),\n    ],\n    targets: [\n        \
         .target(name: \"Sentry\", dependencies: [.product(name: \"RecordingCore\", \
         package: \"KSCrash\")])\n    ]\n)\n",
    )
    .expect("the manifest parses");
    let resolved = hbr_swiftpm::PackageResolved::from_json(
        r#"{"pins":[{"identity":"kscrash","kind":"remoteSourceControl","location":"https://github.com/getsentry/KSCrash.git","state":{"revision":"054badc5466f3a02b5076ef6234989990de2392e"}}],"version":2}"#,
    )
    .expect("the pin file parses");
    let lowered = hbr_swiftpm::lower_package(&manifest, Some(&resolved))
        .expect("a product from a case-differing package identity resolves");
    assert_eq!(lowered[0].deps.len(), 1);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// The dump fallback's scrubbed env redirects TMPDIR to `<package>/.hobereau/tmp`;
// a fresh dependency checkout carries no `.hobereau` state yet, so the dump
// creates the tmp directory before invoking the tool.
#[test]
fn dump_package_creates_the_scrubbed_tmp_directory() {
    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};
    let root =
        std::env::temp_dir().join(format!("hbr-swiftpm-hm55-dumptmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("package root");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(
            0,
            br#"{"name":"Solo","targets":[{"name":"Solo","type":"library","dependencies":[]}]}"#
                .to_vec(),
            Vec::new(),
        ),
    )]);
    let env = std::collections::BTreeMap::new();
    let manifest = hbr_swiftpm::load_package(
        &driver,
        &root,
        &env,
        "import PackageDescription\nlet package = Package(name: \"Solo\")\n",
    )
    .expect("the dump runs against a fresh package root");
    assert_eq!(manifest.name, "Solo");
    assert!(
        root.join(".hobereau/tmp").is_dir(),
        "the scrubbed TMPDIR is created before the tool runs"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM compiles every C-family target with `-fmodules` (the
// sentry-cocoa test sources `@import SentryProfiling;`), so the lowered
// target settings carry `CLANG_ENABLE_MODULES=YES`.
#[test]
fn swiftpm_lowers_the_clang_modules_default_into_the_target_settings() {
    let root = scratch("modules");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Lib")).expect("target dir");
    std::fs::write(pkg.join("Sources/Lib/lib.m"), "int l(void) { return 0; }\n").expect("source");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let settings = &lowered.targets[0].settings;
    assert_eq!(
        settings.get("CLANG_ENABLE_MODULES").map(String::as_str),
        Some("YES"),
        "SwiftPM compiles C-family targets with clang modules enabled"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A package-level `swiftLanguageVersions` entry in the dumped description
// (`swiftLanguageModes: [.v5]` → `swiftLanguageVersions: ["5"]`, the
// sentry-cocoa manifest) sets the default `SWIFT_VERSION` for every target
// instead of the tools-version default.
#[test]
fn dump_package_swift_language_versions_set_the_default_swift_version() {
    let json = r#"{
        "name": "Lang",
        "platforms": [{"options": [], "platformName": "macos", "version": "12.0"}],
        "products": [{"name": "Lang", "settings": [], "targets": ["Lang"], "type": {"library": ["automatic"]}}],
        "dependencies": [],
        "targets": [{"dependencies": [], "exclude": [], "name": "Lang", "resources": [], "settings": [], "type": "regular"}],
        "toolsVersion": {"_version": "6.2.0", "experimentalFeatures": []},
        "swiftLanguageVersions": ["5"],
        "traits": []
    }"#;
    let description = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the dump with swiftLanguageVersions decodes");
    let manifest = description.into_manifest().expect("the dump lowers");
    assert_eq!(manifest.swift_language_versions, vec!["5".to_owned()]);
    let lowered = hbr_swiftpm::lower_package(&manifest, None).expect("the package lowers");
    assert_eq!(
        lowered[0].settings.get("SWIFT_VERSION").map(String::as_str),
        Some("5"),
        "the package-level language mode overrides the tools-version default"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A revision-pinned dependency's manifest is read from its own repository
// (the mirror under `.hobereau/deps/<identity>`) when the root checkout
// cannot show the revision (sentry-cocoa's KSCrash revision pin).
#[test]
fn revision_pinned_dependency_manifest_reads_from_its_mirror() {
    use hbr_diag::Diagnostic;
    use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
    struct MirrorDriver {
        root: std::path::PathBuf,
        manifest: String,
        invocations: std::sync::Mutex<Vec<ToolRequest>>,
    }
    impl ToolDriver for MirrorDriver {
        fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            self.invocations.lock().expect("lock").push(req.clone());
            let argv: Vec<&str> = req.argv.iter().map(String::as_str).collect();
            if argv.get(..2) == Some(&["git", "clone"]) {
                return Ok(ToolResponse::plain(0, Vec::new(), Vec::new()));
            }
            if argv.get(..2) == Some(&["git", "show"]) {
                if req.cwd == self.root {
                    return Ok(ToolResponse::plain(
                        128,
                        Vec::new(),
                        b"fatal: path 'Package.swift' exists on disk, but not in the revision"
                            .to_vec(),
                    ));
                }
                return Ok(ToolResponse::plain(
                    0,
                    self.manifest.clone().into_bytes(),
                    Vec::new(),
                ));
            }
            Ok(ToolResponse::plain(1, Vec::new(), b"unexpected".to_vec()))
        }
    }
    let sha = "054badc5466f3a02b5076ef6234989990de2392e";
    let root_text = format!(
        "// swift-tools-version:6.0\nlet package = Package(\n    name: \"Root\",\n    \
         dependencies: [\n        .package(url: \"https://github.com/getsentry/KSCrash.git\", \
         revision: \"{sha}\"),\n    ],\n    targets: [.target(name: \"Lib\")]\n)\n"
    );
    let root = parse_manifest(&root_text).expect("root manifest parses");
    let guard =
        std::env::temp_dir().join(format!("hbr-swiftpm-hm55-revmirror-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&guard);
    std::fs::create_dir_all(&guard).expect("fixture root");
    let driver = MirrorDriver {
        root: guard.clone(),
        manifest:
            "// swift-tools-version:5.9\nlet package = Package(\n    name: \"KSCrash\",\n    \
                   targets: [.target(name: \"RecordingCore\")]\n)\n"
                .to_owned(),
        invocations: std::sync::Mutex::new(Vec::new()),
    };
    let plan = hbr_swiftpm::resolve_package_graph(
        &driver,
        &std::collections::BTreeMap::new(),
        &guard,
        &root,
        &hbr_swiftpm::ResolveOptions::none(),
    )
    .expect("the revision pin resolves through the mirror");
    assert_eq!(plan.selections["kscrash"].revision, sha);
    let invocations = driver.invocations.lock().expect("lock").clone();
    assert!(
        invocations
            .iter()
            .any(|request| request.argv.get(..2) == Some(&["git".to_owned(), "clone".to_owned()])),
        "the resolver mirrors the dependency repository: {invocations:?}"
    );
    let _ = std::fs::remove_dir_all(&guard);
}
/// The dump fallback redirects `TMPDIR` under `<root>/.hobereau/tmp`
/// (the §A.6 scrubbed env): on a fresh checkout root (a verify mirror
/// excludes `.hobereau`) that directory does not exist yet and
/// `swift package dump-package` refuses with "doesn't exist in file
/// system". The dump seam creates its scratch directory before driving
/// the tool.
#[test]
fn dump_package_creates_the_missing_scratch_tmp_dir() {
    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};
    use hbr_swiftpm::load_package;
    use std::collections::BTreeMap;

    const IMPERATIVE: &str =
        "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";
    const DUMP_JSON: &str = r#"{"name":"Imperative","platforms":[],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#;
    let root = scratch("dump-tmp");
    assert!(!root.join(".hobereau/tmp").exists());
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(0, DUMP_JSON.as_bytes().to_vec(), Vec::new()),
    )]);
    let manifest =
        load_package(&driver, &root, &BTreeMap::new(), IMPERATIVE).expect("the dump fallback runs");
    assert_eq!(manifest.name, "Imperative");
    assert!(
        root.join(".hobereau/tmp").is_dir(),
        "the dump seam creates the TMPDIR it redirects the tool into"
    );
    let _ = std::fs::remove_dir_all(&root);
}
