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

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// Swift 6.3 `dump-package` prints `"swiftLanguageVersions": null` when the
// manifest declares no language mode (swift-collections 1.6.0, a
// composable-architecture dependency); the dump model tolerates the null
// and lowers an empty version list.
#[test]
fn dump_package_null_swift_language_versions_decode() {
    let json = r#"{
        "name": "Nulls",
        "platforms": [],
        "products": [],
        "dependencies": [],
        "targets": [{"dependencies": [], "exclude": [], "name": "Nulls", "resources": [], "settings": [], "type": "regular"}],
        "toolsVersion": {"_version": "6.0.0", "experimentalFeatures": []},
        "swiftLanguageVersions": null,
        "traits": []
    }"#;
    let description = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("a null swiftLanguageVersions decodes");
    let manifest = description.into_manifest().expect("the dump lowers");
    assert!(
        manifest.swift_language_versions.is_empty(),
        "a null language list lowers empty: {:?}",
        manifest.swift_language_versions
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// The `opencombine` dependency `combine-schedulers` declares is referenced
// only by a target product dependency conditioned on
// `.when(platforms: [.linux, .android], traits: ["OpenCombineSchedulers"])`
// (Swift 6.3 dumps it as the fourth product slot). On macOS no target
// references it, so SwiftPM prunes it from resolution and Package.resolved,
// and lowering must neither demand a pin for it nor emit the inactive edge.
#[test]
fn dump_package_platform_conditioned_product_dependency_is_pruned_on_macos() {
    let json = r#"{
        "name": "combine-schedulers",
        "platforms": [],
        "products": [{"name": "CombineSchedulers", "settings": [], "targets": ["CombineSchedulers"], "type": {"library": ["automatic"]}}],
        "dependencies": [
            {"sourceControl": [{"identity": "opencombine", "location": {"remote": [{"urlString": "https://github.com/OpenCombine/OpenCombine.git"}]}, "requirement": {"range": [{"lowerBound": "0.14.0", "upperBound": "1.0.0"}]}}]}
        ],
        "targets": [{
            "dependencies": [{"product": ["OpenCombineShim", "OpenCombine", null, {"platformNames": ["linux", "android"], "traits": ["OpenCombineSchedulers"]}]}],
            "exclude": [], "name": "CombineSchedulers", "resources": [], "settings": [], "type": "regular"
        }],
        "toolsVersion": {"_version": "6.1.0", "experimentalFeatures": []},
        "traits": []
    }"#;
    let manifest = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the conditioned product slot decodes")
        .into_manifest()
        .expect("the dump lowers");
    let lowered = hbr_swiftpm::lower_package(&manifest, None)
        .expect("the macOS-inactive opencombine needs no pin");
    assert!(
        lowered[0].deps.is_empty(),
        "the macOS-inactive product edge does not lower: {:?}",
        lowered[0].deps
    );
    // Control: when the condition admits macOS the dependency is active and
    // the fail-closed pin rule still holds.
    let active = json.replace(r#""linux", "android""#, r#""macos""#);
    let manifest = hbr_swiftpm::PackageDescription::from_json(&active)
        .expect("the macOS-conditioned product slot decodes")
        .into_manifest()
        .expect("the dump lowers");
    let error = hbr_swiftpm::lower_package(&manifest, None)
        .expect_err("an active unpinned dependency still fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0502");
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// The declarative lane parses the target-dependency condition too
// (`.product(name:package:condition: .when(platforms:traits:))`), so the
// combine-schedulers shape lowers from source without the dump fallback.
#[test]
fn declarative_product_condition_parses_and_prunes_on_macos() {
    let manifest = parse_manifest(
        "// swift-tools-version:6.1\nimport PackageDescription\nlet package = Package(\n    \
         name: \"CombineSchedulers\",\n    dependencies: [\n        \
         .package(url: \"https://github.com/OpenCombine/OpenCombine.git\", from: \"0.14.0\"),\n    ],\n    \
         targets: [.target(name: \"CombineSchedulers\", dependencies: [\n        \
         .product(name: \"OpenCombineShim\", package: \"OpenCombine\", condition: .when(platforms: [.linux, .android], traits: [\"OpenCombineSchedulers\"]))\n    ])]\n)\n",
    )
    .expect("the target condition is inside the declarative subset");
    let lowered = hbr_swiftpm::lower_package(&manifest, None)
        .expect("the macOS-inactive dependency needs no pin");
    assert!(
        lowered[0].deps.is_empty(),
        "the macOS-inactive product edge does not lower: {:?}",
        lowered[0].deps
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// Resolution follows the same pruning rule as SwiftPM: a package dependency
// that only a non-macOS target dependency references is not listed, solved
// or pinned (the upstream composable-architecture `Package.resolved` omits
// `opencombine` for exactly this reason).
#[test]
fn resolve_prunes_a_macos_inactive_transitive_dependency() {
    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};
    use hbr_swiftpm::{ResolveOptions, resolve_package_graph};
    use std::collections::BTreeMap;

    const SCHED_URL: &str = "https://github.com/pointfreeco/combine-schedulers";
    const OPEN_URL: &str = "https://github.com/OpenCombine/OpenCombine.git";
    const SCHED_SHA: &str = "1111111111111111111111111111111111111111";
    let root = parse_manifest(
        "// swift-tools-version:6.1\nlet package = Package(\n    name: \"Root\",\n    \
         dependencies: [\n        .package(url: \"https://github.com/pointfreeco/combine-schedulers\", from: \"1.0.0\"),\n    ],\n    \
         targets: [.target(name: \"Root\", dependencies: [.product(name: \"CombineSchedulers\", package: \"combine-schedulers\")])]\n)\n",
    )
    .expect("root manifest parses");
    let sched_manifest = format!(
        "// swift-tools-version:6.1\nlet package = Package(\n    name: \"CombineSchedulers\",\n    \
         dependencies: [\n        .package(url: \"{OPEN_URL}\", from: \"0.14.0\"),\n    ],\n    \
         targets: [.target(name: \"CombineSchedulers\", dependencies: [\n        \
         .product(name: \"OpenCombineShim\", package: \"OpenCombine\", condition: .when(platforms: [.linux, .android], traits: [\"OpenCombineSchedulers\"]))\n    ])]\n)\n"
    );
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "ls-remote", "--tags", SCHED_URL],
            ToolResponse::plain(0, format!("{SCHED_SHA}\trefs/tags/1.2.0\n"), Vec::new()),
        ),
        ScriptStep::new(
            &["git", "show", &format!("{SCHED_SHA}:Package.swift")],
            ToolResponse::plain(0, sched_manifest, Vec::new()),
        ),
    ]);
    let guard = scratch("prune-resolve");
    let plan = resolve_package_graph(
        &driver,
        &BTreeMap::new(),
        &guard,
        &root,
        &ResolveOptions::none(),
    )
    .expect("the platform-excluded opencombine is not resolved");
    assert!(
        plan.selections.contains_key("combine-schedulers"),
        "the active dependency resolves"
    );
    assert!(
        !plan.selections.contains_key("opencombine"),
        "the macOS-inactive dependency is pruned: {:?}",
        plan.selections.keys().collect::<Vec<_>>()
    );
    assert!(
        !driver
            .invocations()
            .iter()
            .any(|request| request.argv.iter().any(|part| part == OPEN_URL)),
        "no git call targets the pruned dependency: {:?}",
        driver.invocations()
    );
    let _ = std::fs::remove_dir_all(&guard);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM only resolves dependencies reachable from a dependency package's
// products: `swift-identified-collections` declares and uses
// `swift-collections-benchmark` only in its benchmark executable target,
// which no product includes, so the upstream `Package.resolved` omits it.
// Lowering must not demand a pin for it either.
#[test]
fn dependency_package_prunes_a_dependency_only_its_unproducted_target_uses() {
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"Identified\",\n    \
         products: [.library(name: \"IdentifiedCollections\", targets: [\"IdentifiedCollections\"])],\n    \
         dependencies: [\n        .package(url: \"https://github.com/apple/swift-collections\", from: \"1.0.2\"),\n        \
         .package(url: \"https://github.com/apple/swift-collections-benchmark\", from: \"0.0.2\"),\n    ],\n    \
         targets: [\n        .target(name: \"IdentifiedCollections\", dependencies: [\n            \
         .product(name: \"OrderedCollections\", package: \"swift-collections\")\n        ]),\n        \
         .executableTarget(name: \"swift-identified-collections-benchmark\", dependencies: [\n            \
         .product(name: \"CollectionsBenchmark\", package: \"swift-collections-benchmark\")\n        ]),\n    ]\n)\n",
    )
    .expect("the manifest parses");
    let resolved = hbr_swiftpm::PackageResolved::from_json(
        r#"{"pins":[{"identity":"swift-collections","kind":"remoteSourceControl","location":"https://github.com/apple/swift-collections","state":{"revision":"a0cb0954ecb21e4e31b0070e6ed5674e8556685a","version":"1.6.0"}}],"version":2}"#,
    )
    .expect("the pin file parses");
    let lowered = hbr_swiftpm::lower_package(&manifest, Some(&resolved))
        .expect("the benchmark-only dependency needs no pin");
    assert_eq!(
        lowered.len(),
        2,
        "both targets lower; only the product reachable dependency needs a pin"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// Swift 6.3 dumps a plugin product as `{"plugin": null}` (swift-docc-plugin,
// a pinned composable-architecture dependency); the dump model decodes the
// shaped plugin type instead of failing the schema.
#[test]
fn dump_package_plugin_product_type_decodes() {
    let json = r#"{
        "name": "Swift-DocC",
        "platforms": [],
        "products": [
            {"name": "Swift-DocC", "settings": [], "targets": ["Swift-DocC"], "type": {"plugin": null}}
        ],
        "dependencies": [],
        "targets": [{"dependencies": [], "exclude": [], "name": "Swift-DocC", "resources": [], "settings": [], "type": "plugin"}],
        "toolsVersion": {"_version": "5.9.0", "experimentalFeatures": []},
        "swiftLanguageVersions": null,
        "traits": []
    }"#;
    let manifest = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the plugin product shape decodes")
        .into_manifest()
        .expect("the dump lowers");
    assert_eq!(manifest.products.len(), 1);
    assert!(
        matches!(manifest.products[0].kind, hbr_swiftpm::ProductKind::Plugin),
        "the plugin product kind rides through: {:?}",
        manifest.products[0].kind
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A reused pin whose manifest declares an unpinned transitive version
// requirement still solves and pins it (swift-docc-plugin's
// swift-docc-symbolkit), matching SwiftPM's Package.resolved.
#[test]
fn resolve_pins_an_unpinned_transitive_of_a_reused_pin() {
    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};
    use hbr_swiftpm::{PackageResolved, ResolveOptions, resolve_package_graph};
    use std::collections::BTreeMap;

    const PLUGIN_URL: &str = "https://github.com/swiftlang/swift-docc-plugin";
    const SYMBOL_URL: &str = "https://github.com/swiftlang/swift-docc-symbolkit";
    const PLUGIN_REV: &str = "647c708be89f834fa6a6d4945442793a77ddf5b6";
    const SYMBOL_SHA: &str = "2222222222222222222222222222222222222222";
    let root = parse_manifest(
        "// swift-tools-version:6.1\nlet package = Package(\n    name: \"Root\",\n    \
         dependencies: [\n        .package(url: \"https://github.com/swiftlang/swift-docc-plugin\", from: \"1.0.0\"),\n    ],\n    \
         targets: [.target(name: \"Root\", dependencies: [.product(name: \"Swift-DocC\", package: \"swift-docc-plugin\")])]\n)\n",
    )
    .expect("root manifest parses");
    let plugin_manifest = format!(
        "// swift-tools-version:5.7\nlet package = Package(\n    name: \"SwiftDocCPlugin\",\n    \
         products: [.library(name: \"Swift-DocC\", targets: [\"Swift-DocC\"])],\n    \
         dependencies: [.package(url: \"{SYMBOL_URL}\", from: \"1.0.0\")],\n    \
         targets: [.target(name: \"Swift-DocC\", dependencies: [.product(name: \"SymbolKit\", package: \"swift-docc-symbolkit\")])]\n)\n"
    );
    let symbol_manifest = "// swift-tools-version:5.7\nlet package = Package(\n    name: \"SymbolKit\",\n    \
         products: [.library(name: \"SymbolKit\", targets: [\"SymbolKit\"])],\n    \
         targets: [.target(name: \"SymbolKit\")]\n)\n";
    let pins = PackageResolved::from_json(&format!(
        r#"{{"pins":[{{"identity":"swift-docc-plugin","kind":"remoteSourceControl","location":"{PLUGIN_URL}","state":{{"revision":"{PLUGIN_REV}","version":"1.5.0"}}}}],"version":3}}"#
    ))
    .expect("pins parse");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "show", &format!("{PLUGIN_REV}:Package.swift")],
            ToolResponse::plain(0, plugin_manifest, Vec::new()),
        ),
        ScriptStep::new(
            &["git", "ls-remote", "--tags", SYMBOL_URL],
            ToolResponse::plain(0, format!("{SYMBOL_SHA}\trefs/tags/1.0.0\n"), Vec::new()),
        ),
        ScriptStep::new(
            &["git", "show", &format!("{SYMBOL_SHA}:Package.swift")],
            ToolResponse::plain(0, symbol_manifest, Vec::new()),
        ),
    ]);
    let guard = scratch("reuse-transitive");
    let options = ResolveOptions {
        mirrors: &hbr_swiftpm::MirrorsConfig::default(),
        offline: false,
        pins: Some(&pins),
        update: &[],
    };
    let plan = resolve_package_graph(&driver, &BTreeMap::new(), &guard, &root, &options)
        .expect("the transitive of a reused pin resolves");
    assert_eq!(
        plan.selections["swift-docc-plugin"].revision, PLUGIN_REV,
        "the reused pin keeps its revision"
    );
    let symbol = plan
        .selections
        .get("swift-docc-symbolkit")
        .expect("the pinned package's unpinned transitive joins the plan");
    assert_eq!(
        symbol.version.as_ref().map(ToString::to_string).as_deref(),
        Some("1.0.0")
    );
    let _ = std::fs::remove_dir_all(&guard);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM applies the testing search paths to every target of the package
// (Swift Build sets `ENABLE_TESTING_SEARCH_PATHS=YES` project-wide), so
// the lowered settings carry the switch on a plain test-support target as
// well as the test target (sentry-cocoa's `SentryTestUtilsObjC`).
#[test]
fn swiftpm_lowers_the_testing_search_paths_for_every_target() {
    let root = scratch("testing-paths");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Utils")).expect("target dir");
    std::fs::write(pkg.join("Sources/Utils/Utils.m"), "void u(void) {}\n").expect("source");
    std::fs::create_dir_all(pkg.join("Tests/UtilsTests")).expect("test dir");
    std::fs::write(
        pkg.join("Tests/UtilsTests/UtilsTests.swift"),
        "import XCTest\n",
    )
    .expect("test source");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [\n        .target(name: \"Utils\"),\n        \
         .testTarget(name: \"UtilsTests\", dependencies: [\"Utils\"])\n    ]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    for target in &lowered.targets {
        assert_eq!(
            target
                .settings
                .get("ENABLE_TESTING_SEARCH_PATHS")
                .map(String::as_str),
            Some("YES"),
            "{} carries SwiftPM's project-wide testing search path switch",
            target.name
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// The transitively pinned packages (`Package.resolved` pins the whole
// resolved graph while the root manifest declares only its direct
// dependencies) resolve through the same fetch lane: each pin verifies
// its checkout under `repos_root/<identity>`, the ledger digest skips an
// already verified checkout, and a revision-less transitive pin fails
// closed before any git call.
#[test]
fn transitive_pins_resolve_through_the_fetch_lane_and_fail_closed_without_a_revision() {
    use hbr_exec::ToolResponse;
    use hbr_fixtures::{FakeDriver, ScriptStep};
    use hbr_swiftpm::{
        CheckoutLedger, PackageResolved, ResolvedDependency, resolve_checkouts,
        resolve_transitive_checkouts,
    };
    use std::collections::BTreeMap;

    const REV: &str = "532d8b529501fb73a2455b179e8aaa96b35ab308";
    const DIRECT_URL: &str = "https://github.com/example/MathKit.git";
    const TRANSITIVE_URL: &str = "https://github.com/example/InlineKit.git";
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"RootPkg\",\n    \
         dependencies: [\n        .package(url: \"https://github.com/example/MathKit.git\", \
         from: \"1.0.0\")\n    ],\n    targets: [\n        .target(name: \"Root\", \
         dependencies: [.product(name: \"MathKit\", package: \"mathkit\")])\n    ]\n)\n",
    )
    .expect("the root manifest parses");
    let two_pins = PackageResolved::from_json(&format!(
        r#"{{"pins":[{{"identity":"mathkit","kind":"remoteSourceControl","location":"{DIRECT_URL}","state":{{"revision":"{REV}","version":"1.0.0"}}}},{{"identity":"inlinekit","kind":"remoteSourceControl","location":"{TRANSITIVE_URL}","state":{{"revision":"{REV}","version":"1.0.0"}}}}],"version":2}}"#
    ))
    .expect("both pins parse");
    let root = scratch("transitive-fetch");
    let repos = root.join(".hobereau/deps");
    for identity in ["mathkit", "inlinekit"] {
        std::fs::create_dir_all(repos.join(identity).join(".git")).expect("checkout marker");
    }
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{REV}\n"), Vec::new()),
    )]);
    let mut ledger = CheckoutLedger::new();
    let direct = resolve_checkouts(
        &driver,
        &root,
        &BTreeMap::new(),
        &manifest,
        &two_pins,
        &repos,
        &mut ledger,
    )
    .expect("the declared dependency resolves");
    assert_eq!(direct.dependencies.len(), 1, "one declared dependency");
    let transitive = resolve_transitive_checkouts(
        &driver,
        &root,
        &BTreeMap::new(),
        &manifest,
        &two_pins,
        &repos,
        &mut ledger,
    )
    .expect("the transitive pin resolves");
    assert_eq!(
        transitive.dependencies.len(),
        1,
        "only the pin the manifest does not declare is transitive: {:?}",
        transitive.dependencies
    );
    let ResolvedDependency::Pinned {
        identity,
        url,
        revision,
        checkout,
        fetched,
    } = &transitive.dependencies[0]
    else {
        panic!("the transitive pin lowers to Pinned");
    };
    assert_eq!(identity, "inlinekit");
    assert_eq!(url, TRANSITIVE_URL);
    assert_eq!(revision, REV);
    assert_eq!(checkout, &repos.join("inlinekit"));
    assert!(!fetched, "the checkout already at the pin needs no clone");
    assert!(
        ledger.contains(TRANSITIVE_URL, REV),
        "the ledger records the transitive checkout"
    );
    let before = driver.invocations().len();
    let again = resolve_transitive_checkouts(
        &driver,
        &root,
        &BTreeMap::new(),
        &manifest,
        &two_pins,
        &repos,
        &mut ledger,
    )
    .expect("a second resolve succeeds");
    assert_eq!(
        driver.invocations().len(),
        before,
        "the ledger digest skips the already-verified transitive checkout"
    );
    assert!(
        again.dependencies.iter().all(|dependency| matches!(
            dependency,
            ResolvedDependency::Pinned { fetched: false, .. }
        )),
        "no refetch on the warm ledger"
    );

    let version_only = PackageResolved::from_json(&format!(
        r#"{{"pins":[{{"identity":"mathkit","kind":"remoteSourceControl","location":"{DIRECT_URL}","state":{{"revision":"{REV}","version":"1.0.0"}}}},{{"identity":"inlinekit","kind":"remoteSourceControl","location":"{TRANSITIVE_URL}","state":{{"version":"1.0.0"}}}}],"version":2}}"#
    ))
    .expect("the revision-less pin parses");
    let strict = FakeDriver::new(Vec::new());
    let error = resolve_transitive_checkouts(
        &strict,
        &root,
        &BTreeMap::new(),
        &manifest,
        &version_only,
        &repos,
        &mut CheckoutLedger::new(),
    )
    .expect_err("a transitive pin without a revision fails closed");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0508",
        "the revision-less transitive pin is HBR-0508: {error}"
    );
    assert!(
        strict.invocations().is_empty(),
        "no git call runs before the revision gate: {:?}",
        strict.invocations()
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// sentry-cocoa's `SentryTestUtilsObjC` is an Objective-C target with
// resources: SwiftPM generates the C-family `resource_bundle_accessor.h` /
// `resource_bundle_accessor.m` pair (the header defines
// `SWIFTPM_MODULE_BUNDLE`, the implementation resolves the
// `<Pkg>_<Target>.bundle` directory) — and only for a target whose sources
// include Objective-C. The hermetic accessor drops SwiftPM's absolute
// build-path fallback (a keyed record never embeds a checkout path).
#[test]
fn swiftpm_generates_the_clang_resource_bundle_accessor_pair() {
    let accessor = hbr_swiftpm::clang_resource_accessor(
        "SentryTestUtilsObjC",
        "sentry-cocoa_SentryTestUtilsObjC",
    );
    assert!(
        accessor
            .header
            .contains("NSBundle* SentryTestUtilsObjC_SWIFTPM_MODULE_BUNDLE(void);"),
        "the header declares the accessor function: {}",
        accessor.header
    );
    assert!(
        accessor
            .header
            .contains("#define SWIFTPM_MODULE_BUNDLE SentryTestUtilsObjC_SWIFTPM_MODULE_BUNDLE()"),
        "the header defines the SwiftPM macro the corpus source imports: {}",
        accessor.header
    );
    assert!(
        accessor.header.contains("#if __OBJC__"),
        "the header only carries Objective-C declarations: {}",
        accessor.header
    );
    assert!(
        accessor
            .implementation
            .contains("sentry-cocoa_SentryTestUtilsObjC.bundle"),
        "the implementation resolves the package's bundle name: {}",
        accessor.implementation
    );
    assert!(
        accessor
            .implementation
            .contains("NSBundle* SentryTestUtilsObjC_SWIFTPM_MODULE_BUNDLE(void)"),
        "the implementation defines the declared function: {}",
        accessor.implementation
    );
    assert!(
        !accessor.implementation.contains("/tmp")
            && !accessor.implementation.contains("/Users")
            && !accessor.implementation.contains(".build"),
        "the hermetic accessor embeds no build path: {}",
        accessor.implementation
    );

    // The C99 mangling of a target name with a non-identifier character.
    let mangled = hbr_swiftpm::clang_resource_accessor("ObjC-Kit", "Pkg_ObjC-Kit");
    assert!(
        mangled
            .header
            .contains("NSBundle* ObjC_Kit_SWIFTPM_MODULE_BUNDLE(void);"),
        "the function name is the C99-mangled target name: {}",
        mangled.header
    );
}

#[test]
fn swiftpm_lowers_the_clang_accessor_only_for_objc_targets_with_resources() {
    let root = scratch("clang-accessor");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/ObjCKit/include")).expect("objc target dir");
    std::fs::create_dir_all(pkg.join("Sources/ObjCKit/Fixtures")).expect("fixture dir");
    std::fs::create_dir_all(pkg.join("Sources/CKit/include")).expect("c target dir");
    std::fs::create_dir_all(pkg.join("Sources/CKit/Fixtures")).expect("fixture dir");
    std::fs::write(pkg.join("Sources/ObjCKit/Kit.m"), "void kit(void) {}\n").expect("objc source");
    std::fs::write(pkg.join("Sources/ObjCKit/Fixtures/a.txt"), "fixture\n").expect("resource");
    std::fs::write(
        pkg.join("Sources/CKit/kit.c"),
        "int kit(void) { return 0; }\n",
    )
    .expect("c source");
    std::fs::write(pkg.join("Sources/CKit/Fixtures/b.txt"), "fixture\n").expect("resource");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [\n        .target(name: \"ObjCKit\", resources: [.copy(\"Fixtures\")]),\n        \
         .target(name: \"CKit\", resources: [.copy(\"Fixtures\")])\n    ]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let objc = lowered
        .resource_bundles
        .iter()
        .find(|bundle| bundle.target == "ObjCKit")
        .expect("the Objective-C bundle lowers");
    let clang = objc
        .clang_accessor
        .as_ref()
        .expect("an Objective-C target with resources gets the C-family accessor pair");
    assert!(
        clang.implementation.contains("P_ObjCKit.bundle"),
        "the accessor resolves the package's bundle: {}",
        clang.implementation
    );
    let c_only = lowered
        .resource_bundles
        .iter()
        .find(|bundle| bundle.target == "CKit")
        .expect("the C bundle lowers");
    assert!(
        c_only.clang_accessor.is_none(),
        "a C-only target gets no Objective-C resource accessor"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// sentry-cocoa's `SentrySwizzle.h` guards `unswizzleInstanceMethod:inClass:key:`
// behind `#if defined(DEBUG)` and the manifest declares `.define("DEBUG",
// to: "1", .when(configuration: .debug))`. The dump fallback must lower the
// active (Debug) configuration's conditional settings and drop release-only
// ones, or the clang invocation misses `-DDEBUG=1` and the test target fails
// with "no known class method for selector 'unswizzleInstanceMethod:inClass:key:'".
#[test]
fn dump_lowers_debug_conditional_settings_and_skips_release_only() {
    let json = r#"{
        "name": "P",
        "toolsVersion": {"_version": "6.0.0", "experimentalFeatures": []},
        "dependencies": [],
        "products": [],
        "platforms": [],
        "targets": [{
            "name": "SentryTestsObjC",
            "type": "regular",
            "settings": [
                {"tool": "c", "kind": {"define": {"_0": "SWIFT_PACKAGE=1"}}},
                {"tool": "c", "kind": {"define": {"_0": "DEBUG=1"}},
                 "condition": {"config": "debug", "platformNames": []}},
                {"tool": "c", "kind": {"define": {"_0": "NDEBUG=1"}},
                 "condition": {"config": "release", "platformNames": []}}
            ]
        }]
    }"#;
    let manifest = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the Swift 6 dump shape decodes")
        .into_manifest()
        .expect("the Swift 6 dump shape lowers");
    let target = &manifest.targets[0];
    let defines: Vec<&[String]> = target
        .c_settings
        .iter()
        .filter_map(|entry| match entry {
            hbr_swiftpm::SettingEntry::Member { member, args } if member == "define" => {
                Some(args.as_slice())
            }
            _ => None,
        })
        .collect();
    assert!(
        defines
            .iter()
            .any(|args| args.len() == 1 && args[0] == "DEBUG=1"),
        "the debug-conditional define reaches the lowered settings: {defines:?}"
    );
    assert!(
        !defines
            .iter()
            .any(|args| args.len() == 1 && args[0] == "NDEBUG=1"),
        "the release-only conditional define is skipped: {defines:?}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM 6.3 treats a `.docc` bundle as an opaque documentation
// directory (`FileRuleDescription.docc` is `.ignored`): the tutorial and
// resource snippets under `Documentation.docc/Resources` (swift-syntax's
// `Formatter.step10.swift`) are neither compile sources nor resources.
#[test]
fn swiftpm_excludes_docc_bundle_contents_from_sources_and_resources() {
    let root = scratch("docc");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Lib/Documentation.docc/Resources"))
        .expect("docc dir");
    std::fs::create_dir_all(pkg.join("Sources/Lib/Assets.xcassets")).expect("assets dir");
    std::fs::write(pkg.join("Sources/Lib/Lib.swift"), "struct L {}\n").expect("source");
    std::fs::write(
        pkg.join("Sources/Lib/Documentation.docc/Resources/Formatter.step10.swift"),
        "import SwiftParser\n",
    )
    .expect("snippet");
    std::fs::write(
        pkg.join("Sources/Lib/Documentation.docc/Resources/step.tutorial"),
        "tutorial\n",
    )
    .expect("tutorial");
    std::fs::write(
        pkg.join("Sources/Lib/Assets.xcassets/Contents.json"),
        "{}\n",
    )
    .expect("asset");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let target = &lowered.targets[0];
    assert_eq!(
        target.sources,
        vec!["Sources/Lib/Lib.swift".to_owned()],
        "a .docc bundle contributes no compile sources: {:?}",
        target.sources
    );
    assert!(
        target.resources.iter().all(|path| !path.contains(".docc")),
        "a .docc bundle contributes no resources: {:?}",
        target.resources
    );
    assert!(
        target
            .resources
            .iter()
            .any(|path| path.ends_with("Assets.xcassets")),
        "non-docc bundle resources still lower: {:?}",
        target.resources
    );
    let bundle = lowered
        .resource_bundles
        .iter()
        .find(|bundle| bundle.target == "Lib")
        .expect("the resource bundle lowers");
    assert!(
        bundle
            .resources
            .iter()
            .all(|resource| !resource.path.contains(".docc")),
        "the resource bundle carries no .docc entry: {:?}",
        bundle.resources
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM 6.3's debug build defines the active compilation condition
// `DEBUG` on every Swift target (`swiftc ... -D DEBUG`, verified against
// `swift build -v` on the host toolchain); the phase-1 lowering compiles
// the debug configuration, so the lowered settings carry `DEBUG` and a
// manifest `swiftSettings` define joins it instead of replacing it
// (sentry-cocoa's `SentryDispatchSourceWrapper.queue` is `#if DEBUG`).
#[test]
fn swiftpm_lowers_the_debug_compilation_condition() {
    let root = scratch("debug-condition");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Lib")).expect("target dir");
    std::fs::write(pkg.join("Sources/Lib/lib.swift"), "struct L {}\n").expect("source");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\", swiftSettings: [.define(\"CUSTOM_FLAG\")])]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let conditions = lowered.targets[0]
        .settings
        .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
        .map(String::as_str)
        .unwrap_or_default();
    let tokens: Vec<&str> = conditions.split_whitespace().collect();
    assert!(
        tokens.contains(&"DEBUG"),
        "SwiftPM's debug build defines DEBUG: {conditions:?}"
    );
    assert!(
        tokens.contains(&"CUSTOM_FLAG"),
        "a manifest swiftSettings define joins the default condition: {conditions:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// active compilation conditions: every enabled trait of a package is added
// to `SWIFT_ACTIVE_COMPILATION_CONDITIONS` for that package's targets.
// swift-dependencies' `#if CombineSchedulers` guards the `mainQueue`
// dependency key, so a package whose default trait enables
// `CombineSchedulers` must lower the trait into the target settings or its
// consumers fail with `@Dependency(\.mainQueue)` keypath resolution errors.
#[test]
fn package_traits_lower_into_active_compilation_conditions() {
    let manifest = parse_manifest(
        "// swift-tools-version:6.1\nimport PackageDescription\nlet package = Package(\n    \
         name: \"P\",\n    traits: [\n        \"Clocks\",\n        \"CombineSchedulers\",\n        \
         .default(enabledTraits: [\"CombineSchedulers\"]),\n    ],\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = hbr_swiftpm::lower_package(&manifest, None).expect("the package lowers");
    let conditions = lowered[0]
        .settings
        .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(
        conditions
            .split_whitespace()
            .any(|t| t == "CombineSchedulers"),
        "the default-enabled trait reaches the compilation conditions: {conditions:?}"
    );
    assert!(
        !conditions.split_whitespace().any(|t| t == "Clocks"),
        "an undeclared-by-default trait stays off: {conditions:?}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// The Swift 6.3 `dump-package` output declares the package traits in the
// top-level `traits` array (with the `.default` member named `"default"`);
// the dump fallback lower them into the same active compilation conditions.
#[test]
fn dump_lowers_package_traits_into_active_compilation_conditions() {
    let json = r#"{
        "name": "swift-dependencies",
        "toolsVersion": {"_version": "6.3.0", "experimentalFeatures": []},
        "dependencies": [],
        "products": [],
        "platforms": [],
        "traits": [
            {"enabledTraits": [], "name": "Clocks"},
            {"description": "The default traits of this package.", "enabledTraits": ["CombineSchedulers"], "name": "default"},
            {"enabledTraits": [], "name": "CombineSchedulers"}
        ],
        "targets": [{
            "name": "Dependencies",
            "type": "regular",
            "dependencies": [],
            "exclude": [],
            "resources": [],
            "settings": []
        }]
    }"#;
    let manifest = hbr_swiftpm::PackageDescription::from_json(json)
        .expect("the dumped traits array decodes")
        .into_manifest()
        .expect("the dumped traits lower");
    let lowered = hbr_swiftpm::lower_package(&manifest, None).expect("the package lowers");
    let conditions = lowered[0]
        .settings
        .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(
        conditions
            .split_whitespace()
            .any(|t| t == "CombineSchedulers"),
        "the dumped default trait reaches the compilation conditions: {conditions:?}"
    );
    assert!(
        !conditions.split_whitespace().any(|t| t == "Clocks"),
        "an undeclared-by-default trait stays off: {conditions:?}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// SwiftPM 6.3 passes `-D SWIFT_PACKAGE` to every Swift target of a
// package (`swift build -v` on a minimal package: `-D SWIFT_PACKAGE -D
// DEBUG -D SWIFT_MODULE_RESOURCE_BUNDLE_UNAVAILABLE`), so a
// `#if !SWIFT_PACKAGE` branch (PromiseKit's
// `CustomStringConvertible.swift`) compiles. A manifest
// `swiftSettings` define of the same condition must not duplicate it.
#[test]
fn swiftpm_lowers_the_swift_package_condition_without_duplicating_a_manifest_define() {
    let root = scratch("swift-package-condition");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Lib")).expect("target dir");
    std::fs::write(pkg.join("Sources/Lib/lib.swift"), "struct L {}\n").expect("source");
    let manifest = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &manifest, None).expect("the package lowers");
    let conditions = lowered.targets[0]
        .settings
        .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(
        conditions.split_whitespace().any(|t| t == "SWIFT_PACKAGE"),
        "SwiftPM defines SWIFT_PACKAGE on every Swift target: {conditions:?}"
    );

    let explicit = parse_manifest(
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"P\",\n    \
         targets: [.target(name: \"Lib\", swiftSettings: [.define(\"SWIFT_PACKAGE\")])]\n)\n",
    )
    .expect("the manifest parses");
    let lowered = lower_package_at(&pkg, &explicit, None).expect("the package lowers");
    let conditions = lowered.targets[0]
        .settings
        .get("SWIFT_ACTIVE_COMPILATION_CONDITIONS")
        .map(String::as_str)
        .unwrap_or_default();
    let count = conditions
        .split_whitespace()
        .filter(|t| *t == "SWIFT_PACKAGE")
        .count();
    assert_eq!(
        count, 1,
        "a manifest-supplied SWIFT_PACKAGE define is not duplicated: {conditions:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
