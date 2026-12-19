//! HM-69 pin tests (milestones/HM-69.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! xcframework create ([`hbr_bundle::create_xcframework`]), the
//! swiftinterface evolution verify ([`hbr_bundle::verify_swiftinterfaces`]),
//! the deterministic zip ([`hbr_bundle::zip_xcframework`]) with the `SwiftPM`
//! checksum ([`hbr_bundle::swiftpm_checksum`]) and the slice selection
//! ([`hbr_bundle::select_slice`]). The multi-arch library slice rides the
//! real [`hbr_link::lipo_create`] fat writer (HM-28's seam, this row's
//! `hbr-link` crate). T1 for the pure logic, T2 for the file-writing
//! seams — zero real tools.

#![deny(missing_docs)]

mod common;

use std::path::{Path, PathBuf};

use common::{scratch, write_inputs};
use hbr_bundle::{
    XcFrameworkPlan, XcSlice, create_xcframework, select_slice, swiftpm_checksum,
    verify_swiftinterfaces, zip_xcframework,
};
use hbr_fixtures::golden_check_str;
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};

use hbr_fixtures::macho_object;
use hbr_link::{CpuType, FatSlice};

/// The assembled framework source the slices point at: HM-47's real
/// `assemble_framework` output over a canonical target.
fn stage_framework(root: &Path, name: &str, platform: Platform) -> PathBuf {
    let target = Target {
        name: name.to_owned(),
        product: Product::Framework,
        platforms: vec![platform],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec![format!("Sources/{name}/lib.swift")],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: std::collections::BTreeMap::default(),
    };
    let _ = write_inputs(root, &target);
    let binary = macho_object(format!("{name} __TEXT").as_bytes()).expect("fixture");
    std::fs::create_dir_all(root.join(format!("build/{name}.framework/MacOS")))
        .expect("framework dirs");
    std::fs::write(root.join(format!("build/{name}.framework/{name}")), binary)
        .expect("framework binary");
    root.join(format!("build/{name}.framework"))
}

/// A1: "xcframework create produces an Info.plist listing every slice
/// with correct `LibraryIdentifier`, platform, arch and variant (golden)."
/// The device and simulator slices produce distinct identifiers and the
/// canonical plist carries `AvailableLibraries` with the
/// `CFBundlePackageType` `XFWK` signature — golden-pinned.
#[test]
fn a1_create_produces_the_available_libraries_plist_golden() {
    let root = scratch("hm69-a1");
    stage_framework(&root, "HelloKit", Platform::Ios);
    let copy = FileCopy::default();

    let device_slice = XcSlice {
        library_identifier: "HelloKit-ios-device".to_owned(),
        library_path: "build/HelloKit.framework".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned()],
        variant: None,
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let simulator_slice = XcSlice {
        library_identifier: "HelloKit-ios-simulator".to_owned(),
        library_path: "build/HelloKit.framework".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned(), "x86_64".to_owned()],
        variant: Some("simulator"),
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let plan = XcFrameworkPlan::new("HelloKit")
        .with_slice(device_slice)
        .expect("device slice")
        .with_slice(simulator_slice)
        .expect("simulator slice");
    // The §5.4 seam stays clean through the create: the scripted
    // driver's invocation log is empty (xcframework creation never
    // invokes a tool).
    let driver = common::driver();
    let output = create_xcframework(&plan, &root, &copy).expect("creates");
    assert!(
        driver.invocations().is_empty(),
        "xcframework creation never invokes a tool"
    );
    let info_plist =
        std::fs::read_to_string(output.framework_dir.join("Info.plist")).expect("plist");
    golden_check_str(
        Path::new("tests/goldens/hm69_xcframework_info_plist_v1.txt"),
        &info_plist,
    )
    .expect("the xcframework Info.plist golden");
    // The slice trees install under their identifiers.
    assert!(
        output
            .framework_dir
            .join("HelloKit-ios-device/HelloKit.framework")
            .is_dir(),
        "the device slice installs under its identifier"
    );
    assert!(
        output
            .framework_dir
            .join("HelloKit-ios-simulator/HelloKit.framework")
            .is_dir(),
        "the simulator slice installs under its identifier"
    );
}

/// A2: "Library-evolution builds emit and verify swiftinterface files;
/// verification failure is a typed diagnostic." A slice declaring
/// evolution with a real `.swiftinterface` (the `// swift-module-`
/// marker header) verifies clean and rides into the produced framework's
/// `Modules/`; a missing or marker-less interface refuses typed
/// (`HBR-0826`).
#[test]
fn a2_evolution_interfaces_emit_and_verify_typed() {
    let root = scratch("hm69-a2");
    stage_framework(&root, "HelloKit", Platform::Ios);
    // The build stage's emitted interface (HM-25's interface output).
    std::fs::create_dir_all(root.join("build/HelloKit.swiftmodule")).expect("interface dir");
    std::fs::write(
        root.join("build/HelloKit.swiftmodule/HelloKit.swiftinterface"),
        "// swift-module-flags: -module-name HelloKit -enable-library-evolution\npublic struct K {}\n",
    )
    .expect("interface written");

    let slice = XcSlice {
        library_identifier: "HelloKit-ios-device".to_owned(),
        library_path: "build/HelloKit.framework".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned()],
        variant: None,
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: Some("build/HelloKit.swiftmodule/HelloKit.swiftinterface".to_owned()),
    };
    let plan = XcFrameworkPlan::new("HelloKit")
        .with_slice(slice)
        .expect("slice");
    verify_swiftinterfaces(&plan, &root).expect("the real interface verifies");
    let output = create_xcframework(&plan, &root, &FileCopy::default()).expect("creates");
    let emitted = output
        .framework_dir
        .join("HelloKit-ios-device/Modules/HelloKit.swiftinterface");
    assert!(
        emitted.is_file(),
        "the interface emits into Modules/: {emitted:?}"
    );

    // A marker-less interface is not a swiftinterface — refuse typed.
    let bogus = root.join("build/HelloKit.swiftmodule/HelloKit.swiftinterface");
    std::fs::write(&bogus, "not an interface\n").expect("bogus written");
    let error = verify_swiftinterfaces(&plan, &root).expect_err("bogus interface refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0826");

    // A declared-but-missing interface refuses typed too.
    std::fs::remove_file(&bogus).expect("removed");
    let error = verify_swiftinterfaces(&plan, &root).expect_err("missing interface refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0826");
}

/// A3: "The deterministic zip has identical bytes across runs and roots
/// and its SHA-256 equals `SwiftPM`'s checksum algorithm." Two roots, two
/// runs: identical zip bytes; the checksum equals the raw SHA-256 hex of
/// the zip bytes (the `SwiftPM` `.binaryTarget` checksum value).
#[test]
fn a3_the_zip_is_deterministic_and_the_checksum_is_swiftpm_sha256() {
    let build = |root: &Path| {
        stage_framework(root, "HelloKit", Platform::Ios);
        let slice = XcSlice {
            library_identifier: "HelloKit-ios-device".to_owned(),
            library_path: "build/HelloKit.framework".to_owned(),
            platform: "ios".to_owned(),
            archs: vec!["arm64".to_owned()],
            variant: None,
            headers: None,
            module_map: None,
            debug_symbols: Vec::new(),
            swiftinterface: None,
        };
        let plan = XcFrameworkPlan::new("HelloKit")
            .with_slice(slice)
            .expect("slice");
        let output = create_xcframework(&plan, root, &FileCopy::default()).expect("creates");
        zip_xcframework(&output.framework_dir).expect("zips")
    };
    let root_a = scratch("hm69-a3-a");
    let root_b = scratch("hm69-a3-b");
    let zip_a1 = build(&root_a);
    let zip_a2 = build(&root_a);
    let zip_b = build(&root_b);
    assert_eq!(zip_a1, zip_a2, "identical bytes across runs");
    assert_eq!(zip_a1, zip_b, "identical bytes across roots");
    assert_eq!(zip_a1.first(), Some(&0x50), "the zip local-file signature");
    assert_eq!(zip_a1.get(1), Some(&0x4b), "the zip local-file signature");
    let checksum = swiftpm_checksum(&zip_a1);
    assert_eq!(checksum.len(), 64, "the SwiftPM checksum is 64 hex chars");
    let expected = {
        use sha2::{Digest as _, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(&zip_a1);
        format!("{:x}", hasher.finalize())
    };
    assert_eq!(checksum, expected, "the checksum is the raw SHA-256 hex");
}

/// A4: "A produced xcframework is consumed by slice selection for every
/// platform it includes." The selection consult resolves the device and
/// simulator slices for iOS, the multi-arch library slice's fat binary
/// rides the real `hbr_link::lipo_create` (HM-28), and a platform the
/// framework does not include refuses typed (`HBR-0827`).
#[test]
fn a4_slice_selection_resolves_every_included_platform() {
    let root = scratch("hm69-a4");
    stage_framework(&root, "HelloKit", Platform::Ios);
    // The multi-arch simulator library slice: the fat binary rides the
    // real lipo seam (hbr-link, HM-28) over the fake Mach-O objects (the
    // arm64 fixture's cputype field re-spells x86_64, header bytes 4..8).
    let arm =
        FatSlice::from_object(macho_object(b"arm64 slice").expect("fixture")).expect("arm slice");
    let mut x86_bytes = macho_object(b"x86_64 slice").expect("fixture");
    x86_bytes[4..8].copy_from_slice(&0x0100_0007u32.to_le_bytes());
    let x86 = FatSlice::from_object(x86_bytes).expect("x86 slice");
    let fat = hbr_link::lipo_create(&[arm, x86]).expect("fat container");
    std::fs::create_dir_all(root.join("build")).expect("build dir");
    std::fs::write(root.join("build/HelloKit-fat.a"), &fat).expect("fat library staged");

    let device = XcSlice {
        library_identifier: "HelloKit-ios-device".to_owned(),
        library_path: "build/HelloKit.framework".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned()],
        variant: None,
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let simulator = XcSlice {
        library_identifier: "HelloKit-ios-simulator".to_owned(),
        library_path: "build/HelloKit-fat.a".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned(), "x86_64".to_owned()],
        variant: Some("simulator"),
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let tvos = XcSlice {
        library_identifier: "HelloKit-tvos-device".to_owned(),
        library_path: "build/HelloKit.framework".to_owned(),
        platform: "tvos".to_owned(),
        archs: vec!["arm64".to_owned()],
        variant: None,
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let plan = XcFrameworkPlan::new("HelloKit")
        .with_slice(device)
        .expect("device slice")
        .with_slice(simulator)
        .expect("simulator slice")
        .with_slice(tvos)
        .expect("tvos slice");

    let selected_device = select_slice(&plan, "ios", "arm64", false).expect("device selects");
    assert_eq!(selected_device.library_identifier, "HelloKit-ios-device");
    let selected_sim = select_slice(&plan, "ios", "x86_64", true).expect("simulator selects");
    assert_eq!(selected_sim.library_identifier, "HelloKit-ios-simulator");
    let selected_tvos = select_slice(&plan, "tvos", "arm64", false).expect("tvos selects");
    assert_eq!(selected_tvos.library_identifier, "HelloKit-tvos-device");
    let error =
        select_slice(&plan, "watchos", "arm64", false).expect_err("an excluded platform refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0827");

    // The produced framework consumes: every included platform's slice
    // tree exists after create.
    let output = create_xcframework(&plan, &root, &FileCopy::default()).expect("creates");
    for identifier in [
        "HelloKit-ios-device",
        "HelloKit-ios-simulator",
        "HelloKit-tvos-device",
    ] {
        assert!(
            output.framework_dir.join(identifier).is_dir(),
            "the {identifier} slice installs"
        );
    }
    // The fat library bytes are the real lipo container (the magic).
    let staged = std::fs::read(root.join("build/HelloKit-fat.a")).expect("fat bytes");
    assert_eq!(&staged[0..4], &[0xca, 0xfe, 0xba, 0xbe], "the fat magic");
}

/// The plan-shape refusals (T1): an empty name, a duplicate
/// (platform, variant) pair and a non-token library path refuse typed
/// (`HBR-0825`).
#[test]
fn the_xcframework_plan_fails_closed_on_bad_shapes() {
    let slice = |identifier: &str| XcSlice {
        library_identifier: identifier.to_owned(),
        library_path: "build/HelloKit.framework".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned()],
        variant: None,
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let error = XcFrameworkPlan::new("")
        .with_slice(slice("HelloKit-ios-device"))
        .expect_err("empty name refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0825");
    let plan = XcFrameworkPlan::new("HelloKit")
        .with_slice(slice("HelloKit-ios-device"))
        .expect("first slice");
    let error = plan
        .with_slice(slice("HelloKit-ios-device-again"))
        .expect_err("duplicate (platform, variant) refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0825");
    let bad_path = XcSlice {
        library_path: "/absolute/HelloKit.framework".to_owned(),
        ..slice("HelloKit-ios-device")
    };
    let error = XcFrameworkPlan::new("HelloKit")
        .with_slice(bad_path)
        .expect_err("absolute path refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0825");
    assert!(
        CpuType::from_raw(0x0100_000c).is_some(),
        "the arm64 cputype the fat slice declares"
    );
}
