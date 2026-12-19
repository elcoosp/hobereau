//! The HM-91 runnable demo: plan an app-hosted `XCTest` bundle target,
//! synthesize its compile argv through the real `hbr-compile` flags
//! catalog, consult the bundle link through the real `hbr-bundle`
//! seam, generate the `.xctestrun` document and read it back — the
//! full A1 lane, end to end, on every host (the execution delegation
//! rides the replay lane on Linux; see the slice-c runner flow).

use std::collections::BTreeMap;

use hbr_test::{
    TestBundleTarget, XctestrunConfiguration, XctestrunDocument, XctestrunTarget,
    generate_xctestrun, read_xctestrun_document, swift_test_compile_argv, test_bundle_link_consult,
    test_settings, xctest_framework_search_paths,
};

fn a1_lane() {
    // The app-hosted unit-test target: testable, the XCTest search
    // paths, the app host as TEST_HOST/BUNDLE_LOADER.
    let target = TestBundleTarget {
        module_name: "UnitTests".to_owned(),
        bundle_name: "UnitTests.xctest".to_owned(),
        sources: vec!["Sources/UnitTests/CartTests.swift".to_owned()],
        triple: "arm64-apple-ios18.0-simulator".to_owned(),
        arch: "arm64".to_owned(),
        min_os: "18.0".to_owned(),
        testability: true,
        framework_search_paths: xctest_framework_search_paths(
            "/platforms/iPhoneSimulator.platform/Developer/SDKs/PhoneSimulator.sdk",
            "/platforms/iPhoneSimulator.platform",
        ),
        test_host: Some("Products/SampleApp.app/SampleApp".to_owned()),
        bundle_loader: Some("Products/SampleApp.app/SampleApp".to_owned()),
    };

    let settings = test_settings(&target).expect("the target validates");
    println!("== settings (the map the flags catalog consumes):");
    for (name, value) in &settings {
        println!("   {name} = {value}");
    }

    let argv = swift_test_compile_argv(std::path::Path::new("/repo"), None, &target)
        .expect("the argv synthesizes through the real catalog");
    println!("== swift argv (through the hbr-compile catalog):");
    println!("   {}", argv.join(" "));
    assert!(
        argv.contains(&"-enable-testing".to_owned()),
        "testability lowers through the catalog row"
    );

    let consult = test_bundle_link_consult(&target).expect("the bundle link consults");
    println!(
        "== bundle link consult (through the hbr-bundle seam): binary_type={:?} bundle_loader={:?}",
        consult.binary_type, consult.bundle_loader
    );

    // The generated .xctestrun: the FormatVersion-2 structure the
    // recorded sample carries (fixtures/test/xctestrun-recorded.plist).
    let mut env = BTreeMap::new();
    env.insert(
        "XCTestConfigurationFilePath".to_owned(),
        "__TESTBUNDLE__/UnitTests.xctestconfiguration".to_owned(),
    );
    env.insert(
        "XCInjectBundleInto".to_owned(),
        "__TESTHOST__/SampleApp".to_owned(),
    );
    let mut host_env = BTreeMap::new();
    host_env.insert("OS_ACTIVITY_DT_MODE".to_owned(), "YES".to_owned());
    let xctestrun_target = XctestrunTarget {
        blueprint_name: target.module_name.clone(),
        test_bundle_path: Some(
            "__TESTROOT__/UnitTests-Runner.app/PlugIns/UnitTests.xctest".to_owned(),
        ),
        test_host_path: Some("__TESTROOT__/UnitTests-Runner.app".to_owned()),
        uitarget_app_path: None,
        testing_environment_variables: env,
        environment_variables: host_env,
        command_line_arguments: Vec::new(),
        only_test_identifiers: Vec::new(),
        skip_test_identifiers: Vec::new(),
        dependent_product_paths: vec!["__TESTROOT__/SampleApp.app".to_owned()],
        product_module_name: Some(target.module_name.clone()),
        test_execution_ordering: None,
        use_destination_artifacts: false,
        test_host_bundle_identifier: None,
        test_bundle_destination_relative_path: None,
    };
    let document = XctestrunDocument {
        plan_name: Some("UnitTests".to_owned()),
        is_default: Some(true),
        configurations: vec![XctestrunConfiguration {
            name: "Configuration".to_owned(),
            is_enabled: true,
            targets: vec![xctestrun_target],
        }],
        format_version: hbr_test::FORMAT_VERSION,
    };
    let bytes = generate_xctestrun(&document).expect("the document generates");
    let read = read_xctestrun_document(&bytes).expect("the bytes read back");
    assert_eq!(read, document, "the round trip preserves the model");
    println!(
        "== generated .xctestrun: {} bytes, configuration {} with {} target(s)",
        bytes.len(),
        read.configurations[0].name,
        read.configurations[0].targets.len()
    );
    println!("ok: the A1 lane runs end to end on this host");
}

// The run lane: the selection maps to the xctestrun keys, the
// delegation's argv plans through the ToolDriver seam, and the parsed
// results report through the events model. On this (Linux) host the
// runner replays through the scripted FakeDriver — the real
// `xcodebuild`/`xctest` spawns ride the macOS lane the same seam.
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_model::DestinationSpec;
use hbr_test::{NullSink, RunSpec, Selection, TestLane, apply_selection, events_for, run_tests};

const RECORDED_RUN: &str = include_str!("../../../fixtures/test/xctest-output.txt");

fn run_lane() {
    let selection = Selection::from_cli(&["CartTests".to_owned()], &["SessionTests".to_owned()])
        .expect("the selection validates");
    let mut xctestrun_target = XctestrunTarget {
        blueprint_name: "UnitTests".to_owned(),
        test_bundle_path: Some(
            "__TESTROOT__/UnitTests-Runner.app/PlugIns/UnitTests.xctest".to_owned(),
        ),
        test_host_path: Some("__TESTROOT__/UnitTests-Runner.app".to_owned()),
        uitarget_app_path: None,
        testing_environment_variables: BTreeMap::new(),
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
    };
    apply_selection(&mut xctestrun_target, &selection).expect("the selection applies");
    println!("== selection mapped to the xctestrun keys:");
    println!(
        "   OnlyTestIdentifiers={:?} SkipTestIdentifiers={:?}",
        xctestrun_target.only_test_identifiers, xctestrun_target.skip_test_identifiers
    );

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
            xctestrun: "build/UnitTests-Runner_test_run.xctestrun".into(),
            destination,
        },
        cwd: "/repo".into(),
    };
    let argv = spec.execution_argv(&selection, "UnitTests");
    println!("== delegation argv (the ToolDriver seam):");
    println!("   {}", argv.join(" "));

    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "test-without-building", "-xctestrun"],
        hbr_exec::ToolResponse::plain(0, RECORDED_RUN.as_bytes().to_vec(), Vec::new()),
    )]);
    let report = run_tests(&driver, &spec, &selection, "UnitTests", &NullSink)
        .expect("the replay run completes");
    println!("== results (exit {}):", report.exit);
    for case in &report.cases {
        println!(
            "   {} {} ({} ms)",
            case.identifier,
            case.outcome.as_str(),
            case.dur_ms
        );
    }
    let events = events_for(&report);
    println!(
        "== events: {} reported through the events model (pass/fail as actions with durations, the failure's location as the HBR-1704 diagnostic, the skip as the test_skipped extension)",
        events.len()
    );
    println!("ok: the A3+A4 lane runs end to end on this host (replay)");
}

fn main() {
    a1_lane();
    run_lane();
}
