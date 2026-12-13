//! The HM-69 demo (`examples/xcframework.rs`): an `XCFramework` from an iOS
//! device framework slice and an iOS simulator library slice (the fat
//! binary rides the real `hbr_link::lipo_create`), the library-evolution
//! swiftinterface verify, the deterministic store-only zip and the
//! `SwiftPM` SHA-256 checksum — runnable on Linux (no real tools).
//!
//! Run: `cargo run -p hbr-bundle --example xcframework`

use hbr_bundle::{
    XcFrameworkPlan, XcSlice, create_xcframework, select_slice, swiftpm_checksum,
    verify_swiftinterfaces, zip_xcframework,
};
use hbr_fixtures::macho_object;
use hbr_fs::FileCopy;
use hbr_link::{CpuType, FatSlice};

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-xcframework-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("root");

    // The device slice: an assembled framework tree (the demo stages the
    // tree the HM-47 framework stage would produce).
    let framework = root.join("build/HelloKit.framework");
    std::fs::create_dir_all(framework.join("MacOS")).expect("framework dirs");
    std::fs::write(
        framework.join("MacOS/HelloKit"),
        macho_object(b"HelloKit device arm64").expect("fixture"),
    )
    .expect("framework binary");
    std::fs::write(
        framework.join("Info.plist"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict/></plist>\n",
    )
    .expect("framework plist");

    // The simulator slice: a two-arch library whose fat binary rides the
    // real lipo seam (hbr-link, HM-28).
    let arm = FatSlice::from_object(macho_object(b"sim arm64").expect("fixture")).expect("arm");
    let mut x86_bytes = macho_object(b"sim x86_64").expect("fixture");
    x86_bytes[4..8].copy_from_slice(&u32::to_le_bytes(CpuType::X86_64.raw()));
    let x86 = FatSlice::from_object(x86_bytes).expect("x86");
    let fat = hbr_link::lipo_create(&[arm, x86]).expect("fat container");
    std::fs::write(root.join("build/HelloKit-sim.a"), &fat).expect("fat library");

    // The evolution build's emitted interface.
    std::fs::create_dir_all(root.join("build/HelloKit.swiftmodule")).expect("interface dir");
    std::fs::write(
        root.join("build/HelloKit.swiftmodule/HelloKit.swiftinterface"),
        "// swift-module-flags: -module-name HelloKit -enable-library-evolution\npublic struct K {}\n",
    )
    .expect("interface written");

    let device = XcSlice {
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
    let simulator = XcSlice {
        library_identifier: "HelloKit-ios-simulator".to_owned(),
        library_path: "build/HelloKit-sim.a".to_owned(),
        platform: "ios".to_owned(),
        archs: vec!["arm64".to_owned(), "x86_64".to_owned()],
        variant: Some("simulator"),
        headers: None,
        module_map: None,
        debug_symbols: Vec::new(),
        swiftinterface: None,
    };
    let plan = XcFrameworkPlan::new("HelloKit")
        .with_slice(device)
        .expect("device slice")
        .with_slice(simulator)
        .expect("simulator slice");

    verify_swiftinterfaces(&plan, &root).expect("the evolution interface verifies");
    let output = create_xcframework(&plan, &root, &FileCopy::default()).expect("creates");
    println!("xcframework: {}", output.framework_dir.display());

    // A4: the consuming slice selection, per included slot.
    for (platform, arch, simulator) in [
        ("ios", "arm64", false),
        ("ios", "arm64", true),
        ("ios", "x86_64", true),
    ] {
        let slice = select_slice(&plan, platform, arch, simulator).expect("slice selects");
        println!(
            "select {platform}/{arch}/{simulator} -> {}",
            slice.library_identifier
        );
    }

    // A3: the deterministic zip and the SwiftPM checksum.
    let zip = zip_xcframework(&output.framework_dir).expect("zips");
    println!("zip bytes: {} (stored, fixed clock)", zip.len());
    println!("swiftpm checksum: {}", swiftpm_checksum(&zip));

    // The canonical Info.plist (the A1 artifact).
    let info_plist =
        std::fs::read_to_string(output.framework_dir.join("Info.plist")).expect("info plist");
    for line in info_plist.lines().take(14) {
        println!("{line}");
    }
}
