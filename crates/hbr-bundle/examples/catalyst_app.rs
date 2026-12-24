//! HM-71 demo (milestones/HM-71.md): the multi-platform Catalyst
//! pipeline — the compile planner lowers a `SUPPORTS_MACCATALYST` target
//! into one compile plan per supported platform (each slice its own
//! destination-derived triple and `build/<platform>` output prefix), the
//! bundle planner lowers the same target into one product per platform
//! (the Catalyst product through the SDK-supplied `CatalystVersionMap`:
//! `LSMinimumSystemVersion` mapped from the iOS deployment minimum,
//! `MinimumOSVersion` kept as recorded), and every product assembles
//! into its own build dir with zero tool invocations (A2).
//!
//! Run with: `cargo run -p hbr-bundle --example catalyst_app`

use std::path::Path;
use std::sync::Arc;

use hbr_compile::{CompileConfig, multi_platform_compile_plans};
use hbr_fixtures::{FakeDriver, macho_object};
use hbr_fs::FileCopy;
use hbr_model::{Arch, CatalystVersionMap, Destination, Platform, Product, Target};

use hbr_bundle::{PlistEntry, assemble, bundle_plans_per_platform, parse_info_plist_xml};

/// The demo target: an iOS+macOS app with `SUPPORTS_MACCATALYST=YES`,
/// so the supported set is iOS, macOS and the Catalyst product (A2).
fn demo_target() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::Ios, Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "14.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: vec!["Sources/HelloApp/Assets/carrot.txt".to_owned()],
        deps: Vec::new(),
        settings: [
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
            ("CURRENT_PROJECT_VERSION".to_owned(), "1".to_owned()),
            ("SUPPORTS_MACCATALYST".to_owned(), "YES".to_owned()),
        ]
        .into_iter()
        .collect(),
    }
}

/// The demo workspace: the source and resource files plus the
/// per-platform linked executables the bundle plans consume (tiny
/// Mach-O fixtures standing in for the link stage outputs — the demo
/// uses fakes on Linux by design).
fn write_inputs(root: &Path, target: &Target, platforms: &[Platform]) {
    for source in &target.sources {
        let path = root.join(source);
        std::fs::create_dir_all(path.parent().expect("source parent")).expect("source dir");
        std::fs::write(&path, format!("// {source}\n")).expect("source written");
    }
    for resource in &target.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource parent")).expect("resource dir");
        std::fs::write(&path, "carrot").expect("resource written");
    }
    for platform in platforms {
        let executable = root.join(format!("build/{}/bin/{}", platform.as_str(), target.name));
        std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
        std::fs::write(
            &executable,
            macho_object(format!("HelloApp {} __TEXT", platform.as_str()).as_bytes())
                .expect("fixture fits"),
        )
        .expect("exe written");
    }
}

/// The demo's compile config: the driver seam stays unscripted — the
/// demo plans (argv + declared outputs) and assembles (pure
/// filesystem), it never executes a compile action.
fn plan_config(root: &Path) -> CompileConfig {
    CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        root: root.to_path_buf(),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        toolchain_fingerprint: "catalyst-demo-toolchain".to_owned(),
        sdk_fingerprint: Some("catalyst-demo-sdk".to_owned()),
        sdk_root: None,
        sdk: None,
        settings_stack: None,
        toolchain_plugins: Vec::new(),
        link_backend: hbr_compile::LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "14.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
    }
}

/// The recorded `(macos, ios)` rows of a probed macOS SDK — the map the
/// Catalyst consult reads (A3: SDK data, never a constant).
fn sdk_version_map() -> CatalystVersionMap {
    CatalystVersionMap::from_pairs(vec![
        ("15.0".to_owned(), "14.0".to_owned()),
        ("26.2".to_owned(), "26.2".to_owned()),
    ])
}

/// The plist string value of one assembled product's `Info.plist` (the
/// read-back of the assembled artifact).
fn plist_value(app_dir: &Path, key: &str) -> String {
    let bytes =
        std::fs::read(app_dir.join("Contents/Info.plist")).expect("the assembled Info.plist reads");
    let entries = parse_info_plist_xml(&bytes).expect("the assembled plist parses");
    match entries.get(key) {
        Some(PlistEntry::String(value)) => value.clone(),
        other => panic!("{key} is a string plist entry: {other:?}"),
    }
}

fn main() {
    let target = demo_target();
    let set = target.multi_platform_set();
    println!(
        "target {} (product {}) supports {:?} — min_os {}",
        target.name,
        target.product.as_str(),
        set,
        target.min_os
    );

    // The demo workspace: sources, resources and the per-platform
    // linked executables the plans consume (the demo uses fakes on
    // Linux by design — the executables are Mach-O fixtures standing in
    // for the link stage outputs).
    let workspace = std::env::temp_dir().join("hbr-catalyst-demo");
    let _ = std::fs::remove_dir_all(&workspace);
    std::fs::create_dir_all(&workspace).expect("scratch workspace");
    write_inputs(&workspace, &target, &set);

    // The compile half: one plan per supported platform, each slice with
    // its own destination-derived triple and build/<platform> outputs.
    let plans = multi_platform_compile_plans(&plan_config(&workspace), &target)
        .expect("the supported set plans");
    for slice in &plans {
        let triple = Destination::for_platform(slice.platform).triple(Arch::Arm64, &target.min_os);
        println!(
            "  compile [{}] triple {} build_dir {} objects {}",
            slice.platform.as_str(),
            triple,
            slice.build_dir,
            slice
                .plan
                .objects
                .iter()
                .map(|object| object.path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    // The bundle half: one product per platform, the Catalyst product
    // through the SDK-supplied map (A3), each assembled into its own
    // build dir with zero tool invocations (A2).
    let map = sdk_version_map();
    let bundle_plans = bundle_plans_per_platform(&target, Some(&map), &workspace)
        .expect("the supported set bundles");
    for plan in &bundle_plans {
        let output =
            assemble(&plan.plan, &workspace, &FileCopy::default()).expect("the product assembles");
        println!(
            "  bundle  [{}] {}",
            plan.platform.as_str(),
            output.app_dir.display()
        );
    }

    // The Catalyst product's plist shows the SDK-mapped floor (A3):
    // `LSMinimumSystemVersion` is the map's macOS row of the iOS
    // minimum, `MinimumOSVersion` keeps the iOS value.
    let catalyst = bundle_plans
        .iter()
        .find(|plan| plan.platform == Platform::Catalyst)
        .expect("the Catalyst product plans");
    let output = assemble(&catalyst.plan, &workspace, &FileCopy::default())
        .expect("the Catalyst product assembles");
    println!("  catalyst plist:");
    for key in [
        "LSMinimumSystemVersion",
        "MinimumOSVersion",
        "CFBundleIdentifier",
    ] {
        println!("    {key} = {}", plist_value(&output.app_dir, key));
    }
    println!("catalyst demo: every product assembled, zero tools invoked");
}
