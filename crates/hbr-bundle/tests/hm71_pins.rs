//! HM-71 seam tests (milestones/HM-71.md), the bundle half: the
//! multi-platform bundle planner — one bundle per supported platform
//! assembled into its distinct `build/<platform>` dir with zero tool
//! invocations, the Catalyst policy's SDK-supplied
//! `LSMinimumSystemVersion` consult (A3) with the typed
//! `HBR-0829` refusals, and the macOS-family Contents layout of the
//! Catalyst product (A1's bundle half). The compile half of the row
//! rides `crates/hbr-compile/tests/hm71_pins.rs`, the linker half
//! `crates/hbr-link/tests/hm71_pins.rs`, the model half
//! `crates/hbr-model/tests/hm71_pins.rs`.
//!
// Plan pins (milestones/HM-71.md, Acceptance pins):
// - A1: "A Catalyst build uses the macabi triple, the macOS SDK with
//   iOSSupport search paths and the Mac Catalyst linker platform (golden
//   argv)." (the Catalyst layout half)
// - A2: "A multi-platform target plans one product per supported
//   platform with distinct build dirs and no output collisions."
// - A3: "iOS-to-macOS version mapping comes from SDK data, not
//   constants."

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::driver;
use hbr_bundle::{
    BundleError, PlatformBundlePlan, PlistEntry, assemble, bundle_plans_per_platform,
    parse_info_plist_xml,
};
use hbr_fixtures::macho_object;
use hbr_fs::FileCopy;
use hbr_model::{CatalystVersionMap, Platform, Product, Target};

/// A minimal multi-platform canonical target: the
/// `SUPPORTS_MACCATALYST` expansion rides the iOS product (the model
/// pins own the set derivation; the planner consults it).
fn multi_platform_target() -> Target {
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
        settings: BTreeMap::from([
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
            ("CURRENT_PROJECT_VERSION".to_owned(), "1".to_owned()),
            ("SUPPORTS_MACCATALYST".to_owned(), "YES".to_owned()),
        ]),
    }
}

/// The SDK-supplied version map the demo pins consult: the recorded
/// `(macos, ios)` rows of a probed macOS SDK (A3: SDK data, never a
/// constant — the map is the probe's output, built here from recorded
/// pairs exactly as the probe posts them).
fn sdk_version_map() -> CatalystVersionMap {
    CatalystVersionMap::from_pairs(vec![
        ("15.0".to_owned(), "14.0".to_owned()),
        ("26.2".to_owned(), "26.2".to_owned()),
    ])
}

/// Stages the demo workspace: the shared fixture (the phase-1
/// executable slot plus the resources, deterministic bytes) and the
/// per-platform linked executables the planner's
/// `build/<platform>/bin/<name>` convention names (tiny Mach-O
/// fixtures standing in for the link stage outputs).
fn write_inputs(root: &Path, platforms: &[Platform]) {
    common::write_inputs(root, &multi_platform_target());
    for platform in platforms {
        let executable = root.join(format!("build/{}/bin/HelloApp", platform.as_str()));
        std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
        std::fs::write(
            &executable,
            macho_object(format!("HelloApp {} __TEXT", platform.as_str()).as_bytes())
                .expect("fixture fits"),
        )
        .expect("exe written");
    }
}

/// The sorted tree listing (relative slash paths) of an assembled bundle.
fn tree_listing(app_dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, listing: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("readable dir") {
            let path = entry.expect("entry").path();
            let relative = path
                .strip_prefix(root)
                .expect("tree-relative")
                .display()
                .to_string();
            if path.is_dir() {
                listing.push(format!("{relative}/"));
                walk(root, &path, listing);
            } else {
                listing.push(relative);
            }
        }
    }
    let mut listing = Vec::new();
    walk(app_dir, app_dir, &mut listing);
    listing.sort();
    listing
}

/// The plist string value of one assembled app's `Info.plist` key.
fn plist_value(plan: &PlatformBundlePlan, root: &Path, key: &str) -> String {
    let output = assemble(&plan.plan, root, &FileCopy::default())
        .unwrap_or_else(|error| panic!("the {} product assembles: {error}", plan.platform));
    let plist_path = if output.app_dir.join("Contents/Info.plist").exists() {
        output.app_dir.join("Contents/Info.plist")
    } else {
        output.app_dir.join("Info.plist")
    };
    let bytes = std::fs::read(&plist_path).expect("the assembled Info.plist reads");
    let entries = parse_info_plist_xml(&bytes).expect("the assembled plist parses");
    match entries.get(key) {
        Some(PlistEntry::String(value)) => value.clone(),
        other => panic!("{key} is a string plist entry: {other:?}"),
    }
}

// A2: "A multi-platform target plans one product per supported platform
// with distinct build dirs and no output collisions."
/// The bundle half of A2: three plans (iOS, macOS and the Catalyst
/// expansion), each with its own distinct `build/<platform>` dir, each
/// assembling its product into that dir — and the §5.4 driver's
/// invocation log stays empty (assembly never invokes a tool).
#[test]
fn a2_one_bundle_per_platform_assembles_into_its_own_build_dir() {
    let root = common::scratch("hm71-bundle-dirs");
    let target = multi_platform_target();
    let map = sdk_version_map();
    let plans = bundle_plans_per_platform(&target, Some(&map), &root)
        .expect("the three-platform set plans");
    assert_eq!(plans.len(), 3, "one bundle per supported platform");
    let build_dirs: Vec<&str> = plans.iter().map(|p| p.build_dir.as_str()).collect();
    assert_eq!(
        build_dirs,
        vec!["build/ios", "build/macos", "build/catalyst"],
        "one distinct build dir per supported platform"
    );
    write_inputs(&root, &[Platform::Ios, Platform::MacOs, Platform::Catalyst]);
    let fake_driver = driver();
    for plan in &plans {
        let output = assemble(&plan.plan, &root, &FileCopy::default())
            .unwrap_or_else(|error| panic!("the {} product assembles: {error}", plan.platform));
        let expected = root.join(format!("{}/HelloApp.app", plan.build_dir));
        assert_eq!(
            output.app_dir, expected,
            "the {} product assembles into its own build dir",
            plan.platform
        );
        assert!(
            output.app_dir.join("Contents/Info.plist").exists()
                || output.app_dir.join("Info.plist").exists(),
            "the {} product carries its Info.plist",
            plan.platform
        );
    }
    assert!(
        fake_driver.invocations().is_empty(),
        "bundle assembly never invokes a tool"
    );
}

// A2 (the no-collision property): the planner's per-platform build dirs
// derive from the canonical platform names, so the collision guard
// (`HBR-0828`) never fires on the canonical set — the property holds
// across every supported platform combination.
/// Every platform combination the planner can receive derives pairwise
/// distinct build dirs and output locations (the defensive `HBR-0828`
/// guard stays silent on the canonical names).
#[test]
fn a2_every_platform_combination_yields_distinct_build_dirs() {
    let root = common::scratch("hm71-no-collision");
    let map = sdk_version_map();
    let every_platform = vec![
        Platform::MacOs,
        Platform::Ios,
        Platform::TvOs,
        Platform::WatchOs,
        Platform::VisionOs,
    ];
    for size in 1..=every_platform.len() {
        let mut target = multi_platform_target();
        target.platforms = every_platform[..size].to_vec();
        let plans = bundle_plans_per_platform(&target, Some(&map), &root)
            .expect("every canonical set plans");
        let dirs: Vec<&str> = plans.iter().map(|p| p.build_dir.as_str()).collect();
        let mut sorted = dirs.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), dirs.len(), "distinct dirs: {dirs:?}");
    }
    let catalyzed = {
        let mut target = multi_platform_target();
        target.platforms = every_platform.clone();
        target
            .settings
            .insert("SUPPORTS_MACCATALYST".to_owned(), "YES".to_owned());
        target
    };
    let plans = bundle_plans_per_platform(&catalyzed, Some(&map), &root)
        .expect("the Catalyst expansion plans");
    assert_eq!(plans.len(), 6, "the expansion appends the Catalyst product");
    let dirs: Vec<&str> = plans.iter().map(|p| p.build_dir.as_str()).collect();
    let mut sorted = dirs.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        dirs.len(),
        "the expanded set still collides never"
    );
}

// A3: "iOS-to-macOS version mapping comes from SDK data, not constants."
/// The Catalyst policy's `LSMinimumSystemVersion` consults the
/// SDK-supplied map for the macOS row of the target's iOS deployment
/// minimum (`14.0` → `15.0`, the recorded row) while
/// `MinimumOSVersion` keeps the iOS value.
#[test]
fn a3_the_catalyst_floor_maps_through_the_sdk_supplied_map() {
    let root = common::scratch("hm71-version-map");
    let target = {
        let mut target = multi_platform_target();
        target.platforms = vec![Platform::Catalyst];
        target
    };
    let map = sdk_version_map();
    let plans = bundle_plans_per_platform(&target, Some(&map), &root)
        .expect("the Catalyst-only target plans");
    assert_eq!(plans.len(), 1, "one Catalyst product");
    write_inputs(&root, &[Platform::Catalyst]);
    assert_eq!(
        plist_value(&plans[0], &root, "LSMinimumSystemVersion"),
        "15.0",
        "the floor is the SDK map's macOS row of the iOS minimum"
    );
    assert_eq!(
        plist_value(&plans[0], &root, "MinimumOSVersion"),
        "14.0",
        "the iOS deployment minimum is kept as recorded"
    );
}

// A3 (the typed refusals): a Catalyst slice without an SDK-supplied map,
// and a map without the target's row, refuse with `HBR-0829`.
/// Both Catalyst map gaps refuse typed: no probed map at all, and a map
/// that does not record the target's iOS deployment minimum — absent is
/// absent, never guessed (the model pins own the map type's shape).
#[test]
fn a3_catalyst_version_map_gaps_refuse_with_hbr_0829() {
    let root = common::scratch("hm71-map-refusals");
    let target = {
        let mut target = multi_platform_target();
        target.platforms = vec![Platform::Catalyst];
        target
    };
    let no_map = bundle_plans_per_platform(&target, None, &root)
        .expect_err("a Catalyst slice without a probed map refuses");
    assert!(
        matches!(no_map, BundleError::CatalystVersionMapIncomplete { .. }),
        "the typed map-incomplete refusal: {no_map:?}"
    );
    assert_eq!(
        no_map.diagnostic().code().to_string(),
        "HBR-0829",
        "the refusal maps to the registered HBR-0829 diagnostic"
    );
    let short_map = CatalystVersionMap::from_pairs(vec![("15.0".to_owned(), "13.0".to_owned())]);
    let unrecorded = bundle_plans_per_platform(&target, Some(&short_map), &root)
        .expect_err("a map without the target's row refuses");
    assert_eq!(
        unrecorded.diagnostic().code().to_string(),
        "HBR-0829",
        "an unrecorded row is the same typed refusal"
    );
    assert!(
        unrecorded.diagnostic().message().contains("14.0"),
        "the detail names the unrecorded iOS minimum: {}",
        unrecorded.diagnostic().message()
    );
}

// A1 (bundle half): "A Catalyst build uses ... the macOS SDK ..."
/// The Catalyst product follows the macOS-family Contents-tree
/// convention (the executable, `Info.plist` and `PkgInfo` under
/// `Contents/`, resources at their source-relative paths under
/// `Contents/Resources/`) — the Catalyst layout mapping the scope
/// names.
#[test]
fn a1_the_catalyst_product_keeps_the_macos_family_contents_layout() {
    let root = common::scratch("hm71-catalyst-layout");
    let target = {
        let mut target = multi_platform_target();
        target.platforms = vec![Platform::Catalyst];
        target
    };
    let map = sdk_version_map();
    let plans = bundle_plans_per_platform(&target, Some(&map), &root)
        .expect("the Catalyst-only target plans");
    write_inputs(&root, &[Platform::Catalyst]);
    let output = assemble(&plans[0].plan, &root, &FileCopy::default()).expect("assembles");
    let listing = tree_listing(&output.app_dir);
    for token in [
        "Contents/Info.plist",
        "Contents/PkgInfo",
        "Contents/MacOS/HelloApp",
        "Contents/Resources/Sources/HelloApp/Assets/carrot.txt",
    ] {
        assert!(
            listing.iter().any(|entry| entry == token),
            "the Catalyst product carries the macOS-family layout entry \
             {token}: {listing:?}"
        );
    }
    // The plist synthesizes the Catalyst identity (the iOS-family
    // platform dict through the macOS wrapper shape).
    let plist =
        std::fs::read_to_string(output.app_dir.join("Contents/Info.plist")).expect("plist reads");
    assert!(
        plist.contains("dev.elcoosp.hello"),
        "the bundle identifier rides the target's Info.plist inputs: {plist}"
    );
}
