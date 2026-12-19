//! The HM-91 pin suite (`hbr-test`, slices a). The pins ride the real
//! interfaces: the test target's flags synthesize through the real
//! `hbr-compile` settings-to-flags catalog (HM-45's seam) and the
//! bundle link consult rides `hbr-bundle`'s real loadable-bundle
//! consult (HM-70 A2's `Product::TestBundle` row); the generated
//! `.xctestrun` document parses and writes over the deterministic
//! `hbr-resources` plist engine and pins structurally against the
//! recorded Xcode-produced sample (see
//! `fixtures/test/provenance.md`).
//!
//! Plan pins, quoted verbatim from `milestones/HM-91.md`:
//!
//! > **A1** "A test bundle target builds with testability and XCTest
//! > search paths; a generated .xctestrun matches the structure of
//! > recorded Xcode-produced samples (golden)."
//!
//! > **A2** "A UI test runner app is assembled from the platform's
//! > XCTRunner.app with the test bundle embedded and re-signed (golden
//! > tree)." — pinned with slice b.
//!
//! > **A3** "Test selection maps to xctestrun keys." — pinned with
//! > slice c.
//!
//! > **A4** "Results are reported through the events model (pass, fail,
//! > skip, durations, failure locations as diagnostics)." — pinned with
//! > slice c.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_model::{MachOType, Product};
use hbr_resources::PlistValue;
use hbr_test::{
    TestBundleTarget, TestError, XctestrunConfiguration, XctestrunDocument, XctestrunTarget,
    generate_xctestrun, read_xctestrun_document, swift_test_compile_argv, test_bundle_link_consult,
    test_settings, xctest_framework_search_paths,
};

/// The recorded sample (see `fixtures/test/provenance.md` for the
/// field-by-field sources).
const RECORDED: &str = include_str!("../../../fixtures/test/xctestrun-recorded.plist");

/// The app-hosted unit-test target the pins plan: the
/// `UnitTests.xctest` bundle, testable, the `XCTest` search paths, the
/// app host as `TEST_HOST`/`BUNDLE_LOADER`.
fn unit_target() -> TestBundleTarget {
    let paths = xctest_framework_search_paths(
        "/platforms/iPhoneSimulator.platform/Developer/SDKs/PhoneSimulator.sdk",
        "/platforms/iPhoneSimulator.platform",
    );
    TestBundleTarget {
        module_name: "UnitTests".to_owned(),
        bundle_name: "UnitTests.xctest".to_owned(),
        sources: vec![
            "Sources/UnitTests/CartTests.swift".to_owned(),
            "Sources/UnitTests/SessionTests.swift".to_owned(),
        ],
        triple: "arm64-apple-ios18.0-simulator".to_owned(),
        arch: "arm64".to_owned(),
        min_os: "18.0".to_owned(),
        testability: true,
        framework_search_paths: paths,
        test_host: Some("Products/SampleApp.app/SampleApp".to_owned()),
        bundle_loader: Some("Products/SampleApp.app/SampleApp".to_owned()),
    }
}

/// **A1** "A test bundle target builds with testability and `XCTest`
/// search paths; a generated .xctestrun matches the structure of
/// recorded Xcode-produced samples (golden)." (T2, first half): the
/// settings the target plans carry the testability flag and the two
/// `XCTest` framework search paths; the swift argv synthesizes through
/// the real `hbr-compile` catalog — `-enable-testing` is the
/// catalog's own `ENABLE_TESTABILITY` row lowering, `-F<dir>` its
/// `FRAMEWORK_SEARCH_PATHS` lowering — and the module, sources and
/// triple ride the same argv.
#[test]
fn a1_t2_test_target_builds_with_testability_and_xctest_search_paths() {
    let target = unit_target();
    let settings = test_settings(&target).expect("the target validates");
    assert_eq!(
        settings.get("ENABLE_TESTABILITY").map(String::as_str),
        Some("YES"),
        "testability is a setting the catalog consumes"
    );
    assert_eq!(
        settings.get("TEST_HOST").map(String::as_str),
        Some("Products/SampleApp.app/SampleApp"),
        "the app host rides TEST_HOST"
    );
    assert_eq!(
        settings.get("BUNDLE_LOADER").map(String::as_str),
        Some("Products/SampleApp.app/SampleApp"),
        "the link-side host rides BUNDLE_LOADER"
    );
    let argv = swift_test_compile_argv(Path::new("/repo"), None, &target)
        .expect("the argv synthesizes through the real catalog");
    assert!(
        argv.contains(&"-enable-testing".to_owned()),
        "the catalog's ENABLE_TESTABILITY row lowers to -enable-testing: {argv:?}"
    );
    assert!(
        argv.contains(
            &"-F/platforms/iPhoneSimulator.platform/Developer/SDKs/PhoneSimulator.sdk/Developer/Library/Frameworks".to_owned()
        ),
        "the SDK's Developer/Library/Frameworks search path lowers to -F: {argv:?}"
    );
    assert!(
        argv.contains(
            &"-F/platforms/iPhoneSimulator.platform/Developer/Library/Frameworks".to_owned()
        ),
        "the platform's Developer/Library/Frameworks search path lowers to -F: {argv:?}"
    );
    let module_pos = argv
        .iter()
        .position(|element| element == "-module-name")
        .expect("the argv names the module");
    assert_eq!(argv[module_pos + 1], "UnitTests");
    let map_pos = argv
        .iter()
        .position(|element| element == "-output-file-map")
        .expect("the argv carries the output-file-map (the planner's own source contract)");
    assert_eq!(
        argv[map_pos + 1],
        "build/UnitTests/output-file-map.json",
        "the sources ride the output-file-map the planner writes, not bare argv elements: {argv:?}"
    );
    assert!(
        argv.contains(&"arm64-apple-ios18.0-simulator".to_owned()),
        "the deployment triple rides the argv: {argv:?}"
    );
}

/// **A1** (T2, link half): the bundle link consult rides the real
/// `hbr-bundle` seam — the `.xctest` product links as `MH_BUNDLE`
/// with the declared `-bundle_loader`, exactly the pair the real
/// test-bundle link carries.
#[test]
fn a1_t2_test_bundle_link_consult_returns_mh_bundle_with_the_declared_loader() {
    let target = unit_target();
    let consult = test_bundle_link_consult(&target).expect("the consult plans");
    assert_eq!(consult.binary_type, MachOType::Bundle);
    assert_eq!(
        consult.bundle_loader.as_deref(),
        Some("Products/SampleApp.app/SampleApp")
    );
    // The same consult refuses a non-bundle product typed — the
    // product registry is the consult's own authority.
    assert!(hbr_bundle::loadable_bundle_link(Product::Application, None).is_err());
}

/// **A1** (T2, document half): the generated `.xctestrun` matches the
/// structure of the recorded Xcode-produced sample — the same
/// top-level keys (`TestPlan`, `TestConfigurations`,
/// `__xctestrun_metadata__`), the same per-target keys, and a full
/// read → generate → read round-trip that preserves the model. The
/// bytes are golden-checked against the checked-in deterministic
/// plist (update with `HBR_UPDATE_GOLDENS=1`).
#[test]
fn a1_t2_generated_xctestrun_matches_the_recorded_sample_structure() {
    // The recorded sample parses into the same model the generator
    // writes.
    let recorded = read_xctestrun_document(RECORDED.as_bytes())
        .expect("the recorded sample reads as the documented structure");
    assert_eq!(recorded.format_version, 2);
    assert_eq!(
        recorded.plan_name.as_deref(),
        Some("UnitTests"),
        "TestPlan.Name reads"
    );
    assert_eq!(recorded.is_default, Some(true), "TestPlan.IsDefault reads");
    assert_eq!(recorded.configurations.len(), 1);
    let configuration = &recorded.configurations[0];
    assert_eq!(configuration.name, "Configuration");
    assert!(configuration.is_enabled);
    assert_eq!(configuration.targets.len(), 2, "unit + UI targets read");
    let unit = &configuration.targets[0];
    assert_eq!(unit.blueprint_name, "UnitTests");
    assert_eq!(
        unit.test_bundle_path.as_deref(),
        Some("__TESTROOT__/UnitTests-Runner.app/PlugIns/UnitTests.xctest"),
        "the __TESTROOT__ expansion rides the recorded path"
    );
    assert_eq!(
        unit.test_host_path.as_deref(),
        Some("__TESTROOT__/UnitTests-Runner.app")
    );
    assert_eq!(
        unit.environment_variables.get("OS_ACTIVITY_DT_MODE"),
        Some(&"YES".to_owned()),
        "EnvironmentVariables reads"
    );
    assert!(
        unit.testing_environment_variables
            .contains_key("XCTestConfigurationFilePath"),
        "the mandatory TestingEnvironmentVariables reads"
    );
    let ui = &configuration.targets[1];
    assert_eq!(ui.blueprint_name, "UITests");
    assert_eq!(
        ui.uitarget_app_path.as_deref(),
        Some("__TESTROOT__/SampleApp.app"),
        "UITargetAppPath reads for the UI target"
    );

    // Generate the document's bytes and read them back: the round trip
    // preserves the model (the deterministic engine, HM-72 A2).
    let bytes = generate_xctestrun(&recorded).expect("the document generates");
    let round_tripped = read_xctestrun_document(&bytes).expect("the generated bytes read");
    assert_eq!(
        recorded, round_tripped,
        "the round trip preserves the model"
    );

    // The generated top level carries exactly the keys the recorded
    // sample carries (structure equality, not encoding equality).
    let generated_top = document_top_keys(&bytes);
    let recorded_top = recorded_top_keys(RECORDED.as_bytes());
    let mut generated_sorted = generated_top.clone();
    generated_sorted.sort();
    let mut recorded_sorted = recorded_top.clone();
    recorded_sorted.sort();
    assert_eq!(
        generated_sorted, recorded_sorted,
        "the generated structure matches the recorded sample"
    );

    // The golden bytes are deterministic (update with
    // HBR_UPDATE_GOLDENS=1).
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm91_xctestrun.bin");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden.parent().expect("the goldens dir has a parent"))
            .expect("the goldens dir creates");
        std::fs::write(&golden, &bytes).expect("the golden writes");
    }
    let expected = std::fs::read(&golden).expect("the checked-in golden reads");
    assert_eq!(
        bytes, expected,
        "the generated bytes are the checked-in deterministic golden"
    );
}

/// **A1** (refusals): the readers refuse typed outside the documented
/// shapes — garbage bytes render `HBR-1701`, a document missing a
/// mandatory key or carrying an unknown `FormatVersion` renders
/// `HBR-1702`, and the generator refuses an invalid target description
/// with `HBR-1703` before any build or run is planned.
#[test]
fn a1_t2_refusals_are_typed_with_the_registered_codes() {
    let error = read_xctestrun_document(b"not a plist at all").expect_err("garbage refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1701");

    let no_bundle_path = document_with_targets(vec![target_with(
        "Hostless",
        None,
        Some("__TESTROOT__/xctest".to_owned()),
        None,
    )]);
    let error = generate_xctestrun(&no_bundle_path).expect_err("the missing key refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1702");
    assert!(
        error.to_string().contains("TestBundlePath"),
        "the refusal names the missing key: {error}"
    );

    let bad_format = XctestrunDocument {
        plan_name: None,
        is_default: None,
        configurations: vec![configuration_with(vec![fully_populated_target("Any")])],
        format_version: 1,
    };
    let error = generate_xctestrun(&bad_format).expect_err("format 1 refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1702");

    let duplicated = XctestrunDocument {
        plan_name: None,
        is_default: None,
        configurations: vec![configuration_named("Same"), configuration_named("Same")],
        format_version: 2,
    };
    let error = generate_xctestrun(&duplicated).expect_err("duplicate names refuse");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1702");

    let error = read_xctestrun_document(b"<plist><dict><key>Broken</key>")
        .expect_err("a broken XML plist refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1701");

    let mut target = unit_target();
    target.bundle_loader = None;
    let error = test_settings(&target).expect_err("a host without a loader refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1703");

    let mut target = unit_target();
    target.bundle_name = "UnitTests.bundle".to_owned();
    let error = test_settings(&target).expect_err("a non-.xctest bundle name refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1703");
    match &error {
        TestError::TargetInvalid { .. } => {}
        other => panic!("the target refusal is typed: {other:?}"),
    }
}

/// **A1** (destination-artifact mode): a target with
/// `UseDestinationArtifacts` carries the trio the man page makes
/// mandatory (`TestHostBundleIdentifier`,
/// `TestBundleDestinationRelativePath`) and omits the path pair — the
/// reader accepts it and the generator writes it.
#[test]
fn a1_t2_destination_artifact_targets_carry_the_mandatory_trio() {
    let mut env = BTreeMap::new();
    env.insert(
        "XCTestConfigurationFilePath".to_owned(),
        "set-on-destination".to_owned(),
    );
    let target = XctestrunTarget {
        blueprint_name: "OnDevice".to_owned(),
        test_bundle_path: None,
        test_host_path: None,
        uitarget_app_path: None,
        testing_environment_variables: env,
        environment_variables: BTreeMap::new(),
        command_line_arguments: Vec::new(),
        only_test_identifiers: Vec::new(),
        skip_test_identifiers: Vec::new(),
        dependent_product_paths: Vec::new(),
        product_module_name: None,
        test_execution_ordering: None,
        use_destination_artifacts: true,
        test_host_bundle_identifier: Some("com.example.app".to_owned()),
        test_bundle_destination_relative_path: Some(
            "__TESTHOST__/PlugIns/OnDevice.xctest".to_owned(),
        ),
    };
    target.validate().expect("the trio satisfies the mode");
    let document = XctestrunDocument {
        plan_name: None,
        is_default: None,
        configurations: vec![XctestrunConfiguration {
            name: "Configuration".to_owned(),
            is_enabled: true,
            targets: vec![target],
        }],
        format_version: 2,
    };
    let bytes = generate_xctestrun(&document).expect("the document generates");
    let read = read_xctestrun_document(&bytes).expect("the bytes read");
    let target = &read.configurations[0].targets[0];
    assert!(target.use_destination_artifacts);
    assert_eq!(
        target.test_host_bundle_identifier.as_deref(),
        Some("com.example.app")
    );
    assert!(
        target.test_bundle_path.is_none(),
        "the path pair stays absent under the destination mode"
    );
}

/// The top-level keys of a generated (binary) document.
fn document_top_keys(bytes: &[u8]) -> Vec<String> {
    match read_top(bytes) {
        PlistValue::Dictionary(dict) => dict.into_keys().collect(),
        _ => panic!("the generated document is a dictionary"),
    }
}

/// The top-level keys of the recorded (XML) sample.
fn recorded_top_keys(bytes: &[u8]) -> Vec<String> {
    let text = std::str::from_utf8(bytes).expect("the sample is text");
    let top = hbr_resources::parse_xml_plist(text, Path::new("recorded.xctestrun"))
        .expect("the sample parses");
    match top {
        PlistValue::Dictionary(dict) => dict.into_keys().collect(),
        _ => panic!("the recorded sample is a dictionary"),
    }
}

/// Parses generated (binary) bytes back to the plist value.
fn read_top(bytes: &[u8]) -> PlistValue {
    hbr_resources::parse_binary_plist(bytes, Path::new("generated.xctestrun"))
        .expect("the generated bytes parse")
}

/// A configuration named `name` with one fully populated target.
fn configuration_named(name: &str) -> XctestrunConfiguration {
    XctestrunConfiguration {
        name: name.to_owned(),
        is_enabled: true,
        targets: vec![fully_populated_target(name)],
    }
}

/// A configuration named "Configuration" carrying `targets` verbatim.
fn configuration_with(targets: Vec<XctestrunTarget>) -> XctestrunConfiguration {
    XctestrunConfiguration {
        name: "Configuration".to_owned(),
        is_enabled: true,
        targets,
    }
}

/// A document with one configuration carrying `targets` verbatim.
fn document_with_targets(targets: Vec<XctestrunTarget>) -> XctestrunDocument {
    XctestrunDocument {
        plan_name: None,
        is_default: None,
        configurations: vec![configuration_with(targets)],
        format_version: 2,
    }
}

/// A target with every collection populated (the valid baseline).
fn fully_populated_target(name: &str) -> XctestrunTarget {
    let mut env = BTreeMap::new();
    env.insert(
        "XCTestConfigurationFilePath".to_owned(),
        "__TESTBUNDLE__/set".to_owned(),
    );
    XctestrunTarget {
        blueprint_name: name.to_owned(),
        test_bundle_path: Some("__TESTROOT__/bundle.xctest".to_owned()),
        test_host_path: Some("__TESTROOT__/host".to_owned()),
        uitarget_app_path: None,
        testing_environment_variables: env,
        environment_variables: BTreeMap::new(),
        command_line_arguments: Vec::new(),
        only_test_identifiers: Vec::new(),
        skip_test_identifiers: Vec::new(),
        dependent_product_paths: Vec::new(),
        product_module_name: None,
        test_execution_ordering: None,
        use_destination_artifacts: false,
        test_host_bundle_identifier: None,
        test_bundle_destination_relative_path: None,
    }
}

/// A target overriding the bundle/host paths (the invalid-shape builder).
fn target_with(
    name: &str,
    bundle: Option<String>,
    host: Option<String>,
    app: Option<String>,
) -> XctestrunTarget {
    let mut target = fully_populated_target(name);
    target.test_bundle_path = bundle;
    target.test_host_path = host;
    target.uitarget_app_path = app;
    target
}

// ---------------------------------------------------------------------------
// Slice b — A2: the UI test runner assembly.
// ---------------------------------------------------------------------------

use hbr_bundle::PlistEntry;
use hbr_fixtures::macho_object;
use hbr_test::{RunnerAssemblyInput, assemble_runner};
use std::collections::BTreeMap as PinMap;

/// Writes a canonical Info.plist (`CFBundleIdentifier` + `CFBundleExecutable`)
/// and returns its bytes: the machine-written canonical XML subset the
/// re-seal reads.
fn info_plist(identifier: &str, executable: &str) -> Vec<u8> {
    let mut entries = PinMap::new();
    entries.insert(
        "CFBundleExecutable".to_owned(),
        PlistEntry::String(executable.to_owned()),
    );
    entries.insert(
        "CFBundleIdentifier".to_owned(),
        PlistEntry::String(identifier.to_owned()),
    );
    hbr_bundle::InfoPlist::from_entries(entries)
        .to_xml()
        .expect("the Info.plist renders")
        .into_bytes()
}

/// Builds the platform's XCTRunner.app source: the macOS Contents layout
/// with a real Mach-O executable, the Info.plist and a Frameworks dylib.
fn platform_runner(root: &Path) -> PathBuf {
    let app = root.join("Agents/XCTRunner.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).expect("the runner dirs create");
    std::fs::create_dir_all(app.join("Contents/Frameworks")).expect("the frameworks dir creates");
    std::fs::write(
        app.join("Contents/Info.plist"),
        info_plist("com.apple.xctrunner", "XCTRunner"),
    )
    .expect("the runner Info.plist writes");
    let image = macho_object(b"let runner = 1\n").expect("the runner image builds");
    std::fs::write(app.join("Contents/MacOS/XCTRunner"), &image).expect("the runner writes");
    let dylib = macho_object(b"let support = 2\n").expect("the dylib builds");
    std::fs::write(
        app.join("Contents/Frameworks/libXCTestSupport.dylib"),
        &dylib,
    )
    .expect("the dylib writes");
    app
}

/// Builds the UI test bundle source: its own Contents layout with a real
/// Mach-O test binary.
fn ui_test_bundle(root: &Path) -> PathBuf {
    let bundle = root.join("UITests.xctest");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).expect("the bundle dirs create");
    std::fs::write(
        bundle.join("Contents/Info.plist"),
        info_plist("com.example.UITests", "UITests"),
    )
    .expect("the bundle Info.plist writes");
    let image = macho_object(b"let ui_tests = 3\n").expect("the test image builds");
    std::fs::write(bundle.join("Contents/MacOS/UITests"), &image).expect("the test binary writes");
    bundle
}

/// The assembly input over the fixture sources.
fn assembly_input(root: &Path, runner: &Path, bundle: &Path) -> RunnerAssemblyInput {
    RunnerAssemblyInput {
        platform_runner_app: runner.to_path_buf(),
        output_root: root.join("out"),
        runner_name: "UITests-Runner.app".to_owned(),
        runner_bundle_identifier: "com.example.UITests.xctrunner".to_owned(),
        test_bundle_dir: bundle.to_path_buf(),
    }
}

/// The runner-bundle-relative paths of the assembled tree, sorted (the
/// golden-tree contract).
fn tree_paths(runner_dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("the runner tree reads")
            .collect::<Result<Vec<_>, _>>()
            .expect("the walk reads");
        entries.sort_by_key(std::fs::DirEntry::path);
        for entry in entries {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .expect("every path lives under the runner")
                .to_string_lossy()
                .to_string();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(runner_dir, runner_dir, &mut out);
    out
}

/// **A2** "A UI test runner app is assembled from the platform's
/// XCTRunner.app with the test bundle embedded and re-signed (golden
/// tree)." (T2): the assembly copies the platform runner's tree (real
/// `hbr-fs` copy seam), rewrites the runner's bundle identifier through
/// the real `hbr-bundle` plist machinery, embeds the test bundle under
/// `Contents/PlugIns/`, re-seals the embedded bundle (the real
/// `hbr-sign` ad-hoc seam) and then the runner itself (the real deep
/// re-seal, HM-82's inside-out order). The assembled tree's relative
/// paths are golden-checked (update with `HBR_UPDATE_GOLDENS=1`).
#[test]
fn a2_t2_ui_runner_assembles_from_the_platform_xctrunner_app() {
    let root = std::env::temp_dir().join("hbr-hm91-pins/runner");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the pin root creates");
    let runner = platform_runner(&root);
    let bundle = ui_test_bundle(&root);

    let report =
        assemble_runner(&assembly_input(&root, &runner, &bundle)).expect("the assembly completes");

    // The assembled layout carries the embedded bundle and the
    // rewritten identifier.
    assert!(report.runner_dir.join("Contents/MacOS/XCTRunner").is_file());
    assert!(
        report
            .runner_dir
            .join("Contents/PlugIns/UITests.xctest/Contents/MacOS/UITests")
            .is_file(),
        "the test bundle embedded under Contents/PlugIns"
    );
    assert!(
        report
            .runner_dir
            .join("Contents/Frameworks/libXCTestSupport.dylib")
            .is_file()
    );
    let plist = std::fs::read(report.runner_dir.join("Contents/Info.plist"))
        .expect("the rewritten plist reads");
    let text = String::from_utf8(plist).expect("the plist is text");
    assert!(
        text.contains("com.example.UITests.xctrunner"),
        "the runner identifier rode the real plist machinery: {text}"
    );

    // The re-sign rode the real seam: the embedded bundle's report and
    // the runner's deep report both carry sealed blobs, and the runner's
    // sealed tree includes the embedded components (inside-out).
    assert!(
        !report.test_bundle_seal.blob_sha256.is_empty(),
        "the embedded bundle re-sealed"
    );
    assert!(
        !report.runner_seal.components.is_empty(),
        "the runner deep-sealed inside-out"
    );
    let sealed_rels: Vec<_> = report
        .runner_seal
        .components
        .iter()
        .map(|component| component.rel.clone())
        .collect();
    assert!(
        sealed_rels.contains(&String::new()),
        "the runner itself is the deep seal's last component: {sealed_rels:?}"
    );

    // The golden tree: the assembled relative paths (update with
    // HBR_UPDATE_GOLDENS=1).
    let paths = tree_paths(&report.runner_dir);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm91_runner_tree.txt");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden.parent().expect("the goldens dir has a parent"))
            .expect("the goldens dir creates");
        std::fs::write(&golden, format!("{}\n", paths.join("\n"))).expect("the golden tree writes");
    }
    let expected = std::fs::read_to_string(&golden).expect("the checked-in golden tree reads");
    let expected_paths: Vec<_> = expected.lines().map(str::to_owned).collect();
    assert_eq!(
        paths, expected_paths,
        "the assembled tree matches the recorded runner layout"
    );

    // Idempotence: re-assembling over the same output refuses typed —
    // the assembly never overwrites a tree.
    let error = assemble_runner(&assembly_input(&root, &runner, &bundle))
        .expect_err("the second assembly refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1708");
}

/// **A2** (refusals): the assembly refuses typed (HBR-1708) when a
/// platform piece is missing — a runner without its executable, a test
/// bundle without its Info.plist, and a bundle name without the
/// `.xctest` extension — before any copy runs.
#[test]
fn a2_t2_runner_assembly_refusals_are_typed() {
    let root = std::env::temp_dir().join("hbr-hm91-pins/runner-refusals");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the pin root creates");
    let runner = platform_runner(&root);
    let bundle = ui_test_bundle(&root);

    // A runner source missing its executable.
    let broken_runner_root = root.join("broken-runner");
    std::fs::create_dir_all(&broken_runner_root).expect("the broken root creates");
    let broken_runner = platform_runner(&broken_runner_root);
    std::fs::remove_file(broken_runner.join("Contents/MacOS/XCTRunner"))
        .expect("the executable removes");
    let error = assemble_runner(&assembly_input(&root, &broken_runner, &bundle))
        .expect_err("the missing executable refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1708");

    // A test bundle missing its Info.plist.
    let broken_bundle_root = root.join("broken-bundle");
    std::fs::create_dir_all(&broken_bundle_root).expect("the broken bundle root creates");
    let broken_bundle = ui_test_bundle(&broken_bundle_root);
    std::fs::remove_file(broken_bundle.join("Contents/Info.plist")).expect("the plist removes");
    let error = assemble_runner(&assembly_input(&root, &runner, &broken_bundle))
        .expect_err("the missing bundle plist refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1708");

    // A bundle name without the .xctest extension.
    let renamed = root.join("UITests.notabundle");
    std::fs::rename(&bundle, &renamed).expect("the bundle renames");
    let error = assemble_runner(&assembly_input(&root, &runner, &renamed))
        .expect_err("the non-.xctest name refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1708");
}

// ---------------------------------------------------------------------------
// Slice c — A3 + A4: selection mapping, execution delegation, results →
// events.
// ---------------------------------------------------------------------------

use hbr_events::Event;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_model::DestinationSpec;
use hbr_test::{
    NullSink, RunSpec, Selection, TestLane, apply_selection, events_for, failure_diagnostic,
    parse_result_lines, run_tests, selection_argv, test_case_key,
};

/// The recorded runner output (see `fixtures/test/provenance.md` for
/// the line-set sources): four cases — pass, pass, fail (with its
/// failure block), skip — over the deterministic durations.
const RUNNER_OUTPUT: &str = include_str!("../../../fixtures/test/xctest-output.txt");

/// **A3** "Test selection maps to xctestrun keys." (T2): applying a
/// selection writes the man page's `OnlyTestIdentifiers`/
/// `SkipTestIdentifiers` keys on the target (deduplicated, sorted —
/// the generated document stays deterministic), the argv spelling
/// rides the xcodebuild lane scoped to the target's `BlueprintName`,
/// and the contradictory form (one identifier in both lists) refuses
/// typed (`HBR-1709`) before any run.
#[test]
fn a3_t2_test_selection_maps_to_the_xctestrun_keys() {
    let mut target = fully_populated_target("UnitTests");
    let selection = Selection::from_cli(
        &[
            "CartTests/testCheckoutRejectsOverdraw".to_owned(),
            "CartTests".to_owned(),
            "CartTests".to_owned(),
        ],
        &["SessionTests".to_owned()],
    )
    .expect("the selection validates");
    apply_selection(&mut target, &selection).expect("the selection applies");
    assert_eq!(
        target.only_test_identifiers,
        vec![
            "CartTests".to_owned(),
            "CartTests/testCheckoutRejectsOverdraw".to_owned()
        ],
        "the keys carry the sorted, deduplicated identifiers"
    );
    assert_eq!(
        target.skip_test_identifiers,
        vec!["SessionTests".to_owned()],
        "the skip key rides SkipTestIdentifiers"
    );
    // The generated document carries the keys (the man page's names).
    let document = XctestrunDocument {
        plan_name: None,
        is_default: None,
        configurations: vec![configuration_with(vec![target])],
        format_version: 2,
    };
    let bytes = generate_xctestrun(&document).expect("the document generates");
    let read = read_xctestrun_document(&bytes).expect("the bytes read");
    let target = &read.configurations[0].targets[0];
    assert_eq!(
        target.only_test_identifiers.first().map(String::as_str),
        Some("CartTests"),
        "OnlyTestIdentifiers round-trips through the document"
    );
    // The argv spelling for the delegation lane.
    let argv = selection_argv(&selection, "UnitTests");
    assert!(
        argv.contains(&"-only-testing:UnitTests/CartTests".to_owned()),
        "the only-identifiers ride -only-testing: scoped to the target: {argv:?}"
    );
    assert!(
        argv.contains(&"-skip-testing:UnitTests/SessionTests".to_owned()),
        "the skip-identifiers ride -skip-testing: scoped to the target: {argv:?}"
    );
    // The contradictory form refuses typed.
    let error = Selection::from_cli(&["CartTests".to_owned()], &["CartTests".to_owned()])
        .expect_err("the contradiction refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1709");
    assert!(
        error.to_string().contains("CartTests"),
        "the refusal names the identifier: {error}"
    );
}

/// **A4** "Results are reported through the events model (pass, fail,
/// skip, durations, failure locations as diagnostics)." (T2, parse
/// half): the recorded output parses into the four outcomes with
/// their durations (the runner's seconds, rounded to milliseconds)
/// and the failure's `file:line` location + message; a failed case
/// without a failure block refuses typed (`HBR-1705`).
#[test]
fn a4_t2_result_lines_parse_into_outcomes_with_durations_and_locations() {
    let cases = parse_result_lines(RUNNER_OUTPUT).expect("the recorded output parses");
    assert_eq!(cases.len(), 4, "four cases parse");
    assert_eq!(
        cases[0].identifier,
        "-[UnitTests.CartTests testEmptyCartTotalsZero]"
    );
    assert_eq!(cases[0].outcome.as_str(), "passed");
    assert_eq!(cases[0].dur_ms, 1, "the seconds round to milliseconds");
    assert_eq!(cases[1].dur_ms, 2);
    assert_eq!(cases[2].outcome.as_str(), "failed");
    assert_eq!(cases[2].dur_ms, 4);
    let failure = cases[2]
        .failure
        .as_ref()
        .expect("the failed case carries its failure block");
    assert_eq!(
        failure.location, "/workspace/checkout/Sources/UnitTests/CartTests.swift:47",
        "the failure location rides verbatim"
    );
    assert!(
        failure.message.contains("did not reject the overdraw"),
        "the failure message rides verbatim: {failure:?}"
    );
    assert_eq!(cases[3].outcome.as_str(), "skipped");
    assert_eq!(cases[3].failure, None);

    // A failed case without a failure block refuses typed.
    let bare = "Test Case '-[M.C testBroken]' started\n\
                Test Case '-[M.C testBroken]' failed (0.001 seconds).\n";
    let error = parse_result_lines(bare).expect_err("the locationless failure refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1705");
}

/// **A4** (events half): the parsed report reports through the events
/// model — pass/fail ride `action_start`/`action_end` in the
/// `xctest` domain with content-derived keys and the case durations;
/// the failure rides a `diagnostic` event carrying the registered
/// `HBR-1704` code with the location in its message; the skip rides
/// the journal's extension mechanism (`test_skipped`, lossless).
#[test]
fn a4_t2_results_report_through_the_events_model() {
    let cases = parse_result_lines(RUNNER_OUTPUT).expect("the recorded output parses");
    let report = hbr_test::TestRunReport { cases, exit: 0 };
    let events = events_for(&report);
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| match event {
            Event::ActionStart { .. } => "action_start",
            Event::ActionEnd { .. } => "action_end",
            Event::Diagnostic { .. } => "diagnostic",
            Event::Extension { kind, .. } => kind.as_str(),
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "action_start",
            "action_end", // case 1 (pass)
            "action_start",
            "action_end", // case 2 (pass)
            "action_start",
            "action_end",
            "diagnostic",   // case 3 (fail)
            "test_skipped", // case 4 (skip)
        ],
        "the events carry pass, fail, skip, durations and the diagnostic: {kinds:?}"
    );

    // The action events: the xctest domain, content-derived keys, the
    // duration.
    let mut action_ends = events.iter().filter_map(|event| match event {
        Event::ActionEnd {
            action_id,
            domain,
            key,
            dur_ms,
        } => Some((action_id.clone(), domain.clone(), key.clone(), *dur_ms)),
        _ => None,
    });
    let (id, domain, key, dur) = action_ends.next().expect("the first action_end rides");
    assert_eq!(id, "-[UnitTests.CartTests testEmptyCartTotalsZero]");
    assert_eq!(domain, hbr_test::TEST_DOMAIN, "the domain is xctest");
    assert_eq!(key, test_case_key(&id), "the key is content-derived");
    assert!(key.starts_with("hbr:v1:xctest:"));
    assert_eq!(dur, 1, "the duration rides the action_end");

    // The failure's diagnostic carries the registered code and the
    // location.
    let diagnostics: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Diagnostic {
                action_id,
                code,
                message,
            } => Some((action_id.clone(), code.clone(), message.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(diagnostics.len(), 1);
    let (action_id, code, message) = &diagnostics[0];
    assert_eq!(
        code,
        hbr_test::TEST_CASE_FAILED_CODE,
        "the registered HBR-1704 code rides"
    );
    assert_eq!(
        action_id, "-[UnitTests.CartTests testCheckoutRejectsOverdraw]",
        "the diagnostic names the failed case"
    );
    assert!(
        message.contains("CartTests.swift:47"),
        "the failure location rides the diagnostic message: {message}"
    );

    // The skip rides the extension mechanism losslessly.
    let skipped: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Extension { kind, fields } if kind == hbr_test::TEST_SKIPPED_KIND => {
                Some(fields.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        skipped[0]
            .get("action_id")
            .and_then(serde_json::Value::as_str),
        Some("-[UnitTests.CartTests testSkippedWithoutFixture]"),
        "the skip names its case"
    );

    // The same events ride the real journal sink (the events model's
    // reader round-trips them losslessly).
    let journal = std::env::temp_dir().join("hbr-hm91-pins/journal");
    let _ = std::fs::remove_dir_all(&journal);
    std::fs::create_dir_all(&journal).expect("the journal dir creates");
    let build_id = hbr_events::BuildId::parse("hm91").expect("the build id parses");
    let sink = hbr_events::Journal::open(&journal, &build_id).expect("the journal opens");
    for event in events_for(&report) {
        hbr_events::EventSink::emit(&sink, event);
    }
    let journal_path = sink.path().to_path_buf();
    sink.close().expect("the journal closes");
    let entries = hbr_events::JournalReader::read_all(&journal_path).expect("the journal reads");
    assert_eq!(
        entries.len(),
        events.len(),
        "every reported event rides the journal"
    );
}

/// **A4** (run half): the suite runs through the sanctioned
/// `ToolDriver` seam — the simulator lane's argv is the documented
/// `xcodebuild test-without-building -xctestrun <path> -destination
/// <spec>` form with the selection's argv elements; the scripted
/// driver records the invocation and replays the recorded output; the
/// report carries the parsed outcomes and the events ride the sink; a
/// spawn refusal maps to the host-lane refusal (`HBR-1706`) and a
/// tool-level failure maps to `HBR-1707`.
#[test]
fn a4_t2_the_suite_runs_through_the_tool_driver_seam() {
    let destination = DestinationSpec {
        platform: Some("iOS Simulator".to_owned()),
        generic: false,
        variant: None,
        arch: None,
        device: None,
        name: Some("iPhone 15".to_owned()),
        id: None,
        os: Some("latest".to_owned()),
    };
    let spec = RunSpec {
        lane: TestLane::SimulatorXcodebuild {
            xctestrun: std::path::PathBuf::from("build/UnitTests-Runner_test_run.xctestrun"),
            destination,
        },
        cwd: std::path::PathBuf::from("/repo"),
    };
    let selection = Selection::default();
    let argv = spec.execution_argv(&selection, "UnitTests");
    assert_eq!(argv[0], "xcodebuild");
    assert_eq!(argv[1], "test-without-building");
    assert_eq!(argv[2], "-xctestrun");
    assert_eq!(argv[3], "build/UnitTests-Runner_test_run.xctestrun");
    assert_eq!(argv[4], "-destination");
    assert!(
        argv[5].starts_with("platform=iOS Simulator"),
        "the destination renders canonically: {}",
        argv[5]
    );

    // The scripted driver replays the recorded output for exactly that
    // argv prefix; the sink captures the reported events.
    let recorded: Vec<&str> = vec!["xcodebuild", "test-without-building", "-xctestrun"];
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &recorded,
        ToolResponse::plain(0, RUNNER_OUTPUT.as_bytes().to_vec(), Vec::new()),
    )]);
    let sink = SinkCapture::default();
    let report = run_tests(&driver, &spec, &selection, "UnitTests", &sink)
        .expect("the replay run completes");
    assert_eq!(report.exit, 0);
    assert!(!report.all_passed(), "the recorded run carries a failure");
    assert_eq!(report.cases.len(), 4);
    assert_eq!(sink.events.lock().expect("the sink reads").len(), 8);
    // The invocation rode the seam exactly once with the planned argv.
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1);
    let recorded_argv: Vec<String> = invocations[0].argv.clone();
    assert_eq!(recorded_argv, argv, "the delegation ran the planned argv");
    assert_eq!(
        invocations[0].tag, "test-execution",
        "the request carries the execution tag"
    );

    // A spawn refusal is the host-lane refusal.
    let refusing = RefusingDriver;
    let error = run_tests(&refusing, &spec, &selection, "UnitTests", &NullSink)
        .expect_err("the spawn refusal maps");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1706");

    // A tool-level failure (non-zero exit, no result lines) is typed.
    let empty = FakeDriver::new(vec![ScriptStep::new(
        &recorded,
        ToolResponse::plain(70, Vec::new(), b"xcodebuild: error: no scheme".to_vec()),
    )]);
    let error = run_tests(&empty, &spec, &selection, "UnitTests", &NullSink)
        .expect_err("the tool-level failure maps");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1707");
    assert!(
        error.to_string().contains("no scheme"),
        "the refusal carries the tool's own output: {error}"
    );

    // The first failure surfaces as its registered diagnostic.
    let cases = parse_result_lines(RUNNER_OUTPUT).expect("the recorded output parses");
    let report = hbr_test::TestRunReport { cases, exit: 1 };
    let diagnostic = failure_diagnostic(&report).expect("the failure diagnostic rides");
    assert_eq!(diagnostic.code().to_string(), "HBR-1704");
    assert!(
        diagnostic.message().contains("CartTests.swift:47"),
        "the diagnostic carries the location: {}",
        diagnostic.message()
    );
}

/// The capture sink the pins assert on.
#[derive(Debug, Default)]
struct SinkCapture {
    events: std::sync::Mutex<Vec<Event>>,
}

impl hbr_events::EventSink for SinkCapture {
    fn emit(&self, event: Event) {
        self.events.lock().expect("the sink locks").push(event);
    }
}

/// The refusing driver: every spawn refuses like a host without the
/// tool (the seam's own `HBR-1006`).
struct RefusingDriver;

impl hbr_exec::ToolDriver for RefusingDriver {
    fn run(
        &self,
        _req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        Err(hbr_diag::Diagnostic::new(
            hbr_diag::Code::new(1006),
            "the tool could not be spawned: xcodebuild does not exist on this host",
            "run the flow on a host that provides the tool",
        ))
    }
}
