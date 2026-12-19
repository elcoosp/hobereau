//! HM-67 pin tests (milestones/HM-67.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! platform bundle policy ([`PlatformBundlePolicy`]), the flat vs
//! `Contents` layouts, the destination-aware Info.plist merge (device vs
//! simulator goldens), the watch companion embedding, the back-deployment
//! dylib install and the cached-action consult with the companion key
//! inputs (T1 for the pure policy logic, T2 for the file-writing seams —
//! zero real tools).
//!
//! Plan pins (milestones/HM-67.md, Acceptance pins):
//! - A1: "An iOS device and an iOS simulator app of the same sources
//!   produce distinct, platform-correct Info.plist DT keys, triples and
//!   linker platform flags (goldens)."
//! - A2: "R0 holds for device and simulator outputs built from two roots
//!   (T2 fake and T3)." (the assemble-level half: root-invariant digests)
//! - A4: "iOS bundles are flat and contain no macOS-style Contents tree."
//!
//! (A3's fake-driver fixture build lives in `crates/hbr-compile/tests/
//! hm67_pins.rs` — the row's compile/link nouns.)

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{scratch, write_inputs};
use hbr_bundle::{
    BundleIdentity, BundleKeyInput, BundlePlan, CompanionKeyInput, PlatformBundlePolicy, assemble,
    parse_device_family, parse_info_plist_xml,
};
use hbr_fixtures::golden_check_str;
use hbr_fs::FileCopy;
use hbr_model::{Destination, Environment, Platform, Product, Target};

/// The iOS demo target: an `.app` application with one resource and the
/// launch-screen/scene-manifest generation settings.
fn ios_target() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::Ios],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: vec!["Sources/HelloApp/Assets/carrot.txt".to_owned()],
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
            ("TARGETED_DEVICE_FAMILY".to_owned(), "1,2".to_owned()),
            (
                "INFOPLIST_KEY_UILaunchScreen_Generation".to_owned(),
                "YES".to_owned(),
            ),
        ]),
    }
}

/// The identity a fingerprinted iOS probe hands the bundle stage (the
/// DTPlatformName/DTSDKName spellings are the destination's).
fn ios_identity(device: bool) -> BundleIdentity {
    BundleIdentity {
        platform_name: if device {
            "iphoneos"
        } else {
            "iphonesimulator"
        }
        .to_owned(),
        platform_build: "23A339".to_owned(),
        sdk_name: if device {
            "iphoneos18.0"
        } else {
            "iphonesimulator18.0"
        }
        .to_owned(),
        sdk_build: "23A339".to_owned(),
        xcode_build: "15A240d".to_owned(),
        compiler: "com.apple.compilers.llvm.clang.1_0".to_owned(),
    }
}

/// Plans the demo app for one iOS destination over a workspace root with
/// the staged inputs written.
fn plan_for(
    root: &Path,
    target: &Target,
    destination: Destination,
    executable: &str,
) -> BundlePlan {
    BundlePlan::for_destination(
        target,
        destination,
        executable,
        root,
        Some(&ios_identity(
            destination.environment == Environment::Device,
        )),
    )
    .expect("the destination plan lowers")
}

/// The tree listing (sorted, `a/b` slash paths) of an assembled bundle.
fn tree_listing(app_dir: &Path) -> Vec<String> {
    let mut listing = Vec::new();
    walk(app_dir, app_dir, &mut listing);
    listing.sort();
    listing
}

/// The recursive listing helper (relative slash paths, files only).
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

/// A1 (bundle half): "An iOS device and an iOS simulator app of the same
/// sources produce distinct, platform-correct Info.plist DT keys, triples
/// and linker platform flags (goldens)." The device and simulator plans
/// of the same target carry distinct DT spellings — the golden pins both
/// canonical renders.
#[test]
fn a1_device_and_simulator_plists_are_distinct_and_golden() {
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let simulator = Destination::new(Platform::Ios, Environment::Simulator).expect("admitted");
    let target = ios_target();
    let device_plist = plan_for(Path::new("/"), &target, device, "build/bin/HelloApp")
        .info_plist
        .to_xml()
        .expect("device plist renders");
    let simulator_plist = plan_for(Path::new("/"), &target, simulator, "build/bin/HelloApp")
        .info_plist
        .to_xml()
        .expect("simulator plist renders");
    assert_ne!(
        device_plist, simulator_plist,
        "the device and simulator apps of the same sources produce distinct plists"
    );
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens/hm67_ios_device_info_plist_v1.txt");
    golden_check_str(&golden, &device_plist).expect("the device plist matches the golden");
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens/hm67_ios_simulator_info_plist_v1.txt");
    golden_check_str(&golden, &simulator_plist).expect("the simulator plist matches the golden");
    // The platform-correct DT keys, spelled per destination.
    let device_entries = parse_info_plist_xml(device_plist.as_bytes()).expect("parses");
    let simulator_entries = parse_info_plist_xml(simulator_plist.as_bytes()).expect("parses");
    assert_eq!(
        device_entries.get("DTPlatformName"),
        Some(&hbr_bundle::PlistEntry::String("iphoneos".to_owned()))
    );
    assert_eq!(
        simulator_entries.get("DTPlatformName"),
        Some(&hbr_bundle::PlistEntry::String(
            "iphonesimulator".to_owned()
        ))
    );
    assert_eq!(
        device_entries.get("CFBundleSupportedPlatforms"),
        Some(&hbr_bundle::PlistEntry::Array(vec!["iPhoneOS".to_owned()]))
    );
    assert_eq!(
        simulator_entries.get("CFBundleSupportedPlatforms"),
        Some(&hbr_bundle::PlistEntry::Array(vec![
            "iPhoneSimulator".to_owned()
        ]))
    );
    assert_eq!(
        device_entries.get("MinimumOSVersion"),
        Some(&hbr_bundle::PlistEntry::String("18.0".to_owned())),
        "the iOS family carries MinimumOSVersion, not LSMinimumSystemVersion"
    );
    assert!(
        !device_entries.contains_key("LSMinimumSystemVersion"),
        "LSMinimumSystemVersion is the macOS spelling"
    );
    assert_eq!(
        device_entries.get("UIDeviceFamily"),
        Some(&hbr_bundle::PlistEntry::IntegerArray(vec![1, 2])),
        "TARGETED_DEVICE_FAMILY rides the plist"
    );
    assert_eq!(
        device_entries.get("UIRequiredDeviceCapabilities"),
        Some(&hbr_bundle::PlistEntry::Array(vec!["arm64".to_owned()])),
        "the device build requires the destination's primary arch"
    );
    assert!(
        !simulator_entries.contains_key("UIRequiredDeviceCapabilities"),
        "the simulator build carries no device-capabilities key"
    );
    assert_eq!(
        device_entries.get("UILaunchScreen"),
        Some(&hbr_bundle::PlistEntry::Dictionary(BTreeMap::new())),
        "the launch-screen generation setting synthesizes the dict"
    );
}

/// A4: "iOS bundles are flat and contain no macOS-style Contents tree."
/// The assembled iOS app carries the executable, `Info.plist` and `PkgInfo`
/// at the bundle root, resources at their source-relative paths, and no
/// `Contents` entry anywhere.
#[test]
fn a4_ios_bundles_assemble_flat_without_a_contents_tree() {
    let root = scratch("hm67-flat");
    let target = ios_target();
    let _ = write_inputs(&root, &target);
    // The §5.4 seam stays clean through the flat assembly: the scripted
    // driver's invocation log is empty after assembly (no tool runs).
    let driver = common::driver();
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let plan = plan_for(&root, &target, device, "build/bin/HelloApp");
    let output = assemble(&plan, &root, &FileCopy::default()).expect("assembles");
    assert!(
        driver.invocations().is_empty(),
        "bundle assembly never invokes a tool"
    );
    let listing = tree_listing(&output.app_dir);
    for token in &listing {
        assert!(
            !token.contains("Contents"),
            "the flat bundle carries no macOS-style Contents entry: {token}"
        );
    }
    let tokens: Vec<&String> = listing.iter().collect();
    assert!(tokens.contains(&&"Info.plist".to_owned()), "{listing:?}");
    assert!(tokens.contains(&&"PkgInfo".to_owned()), "{listing:?}");
    assert!(tokens.contains(&&"HelloApp".to_owned()), "{listing:?}");
    assert!(
        tokens.contains(&&"Sources/HelloApp/Assets/carrot.txt".to_owned()),
        "resources keep their source-relative path at the bundle root (the folder-\
         reference semantics the macOS layout already carries): {listing:?}"
    );
    // The executable is mode-normalized to 0755 (the flat token).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(output.app_dir.join("HelloApp"))
            .expect("exe metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755, "the flat executable is 0755");
    }
    // The macOS plan of the same demo target keeps the Contents tree.
    let macos_target = Target {
        platforms: vec![Platform::MacOs],
        min_os: "13.0".to_owned(),
        ..target.clone()
    };
    let macos_plan =
        BundlePlan::for_target(&macos_target, "build/bin/HelloApp").expect("macos plan");
    let macos_output = assemble(&macos_plan, &root, &FileCopy::default()).expect("assembles");
    let macos_listing = tree_listing(&macos_output.app_dir);
    assert!(
        macos_listing
            .iter()
            .any(|token| token == "Contents/Info.plist"),
        "the macOS app keeps the Contents tree: {macos_listing:?}"
    );
    assert!(
        macos_listing
            .iter()
            .any(|token| token == "Contents/MacOS/HelloApp"),
        "{macos_listing:?}"
    );
}

/// A2 (the assemble-level half): "R0 holds for device and simulator
/// outputs built from two roots (T2 fake and T3)." The same device and
/// simulator bundles assembled at two checkout roots digest identically —
/// root-invariance at the bundle stage. (The fake-driver build half and
/// the T3 real-toolchain run live in the compile crate's pins.)
#[test]
fn a2_device_and_simulator_outputs_digest_identically_across_roots() {
    let target = ios_target();
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let simulator = Destination::new(Platform::Ios, Environment::Simulator).expect("admitted");
    let mut digests = Vec::new();
    for root_label in ["hm67-r0-a", "hm67-r0-b"] {
        let root = scratch(root_label);
        let _ = write_inputs(&root, &target);
        for destination in [device, simulator] {
            let plan = plan_for(&root, &target, destination, "build/bin/HelloApp");
            let output = assemble(&plan, &root, &FileCopy::default()).expect("assembles");
            digests.push(output.digest);
        }
    }
    assert_eq!(
        digests[0], digests[2],
        "the device digest is root-invariant"
    );
    assert_eq!(
        digests[1], digests[3],
        "the simulator digest is root-invariant"
    );
    assert_ne!(
        digests[0], digests[1],
        "device and simulator digests differ"
    );
}

/// The companion pin (HM-67 scope: "watchOS companion layout"): a
/// watchOS companion app embeds at `Watch/<companion>.app` inside the
/// flat iOS bundle, the companion tree itself flat; the refusals cover a
/// non-iOS host, a non-watchOS companion and a nested companion
/// (`HBR-0817`).
#[test]
fn the_watch_companion_embeds_at_watch_and_refuses_wrong_shapes() {
    let root = scratch("hm67-companion");
    let ios = ios_target();
    let _ = write_inputs(&root, &ios);
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let host = plan_for(&root, &ios, device, "build/bin/HelloApp");
    let watch_target = Target {
        name: "HelloWatch".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::WatchOs],
        min_os: "10.0".to_owned(),
        sources: vec!["Sources/HelloWatch/main.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([(
            "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
            "dev.elcoosp.hello.watchkitapp".to_owned(),
        )]),
        ..ios_target()
    };
    std::fs::create_dir_all(root.join("build/bin")).expect("bin dir");
    std::fs::write(
        root.join("build/bin/HelloWatch"),
        hbr_fixtures::macho_object(b"HelloWatch __TEXT").expect("fixture"),
    )
    .expect("watch exe written");
    let companion = BundlePlan::for_target(&watch_target, "build/bin/HelloWatch")
        .expect("the watch plan lowers")
        .with_backdeploy_dylibs(Vec::new())
        .expect("no dylibs");
    let hosted = host
        .clone()
        .with_companion(companion.clone())
        .expect("an iOS host embeds a watchOS app companion");
    let output = assemble(&hosted, &root, &FileCopy::default()).expect("assembles");
    let listing = tree_listing(&output.app_dir);
    assert!(
        listing
            .iter()
            .any(|token| token == "Watch/HelloWatch.app/HelloWatch"),
        "the companion executable sits at Watch/<app>/<exe>: {listing:?}"
    );
    assert!(
        listing
            .iter()
            .any(|token| token == "Watch/HelloWatch.app/Info.plist"),
        "the companion plist sits inside the companion bundle: {listing:?}"
    );
    assert!(
        !listing.iter().any(|token| token.contains("Contents")),
        "the companion is flat too: {listing:?}"
    );
    // The refusals: non-iOS host, non-watchOS companion, nested companion.
    let macos_plan = BundlePlan::for_target(
        &Target {
            platforms: vec![Platform::MacOs],
            ..ios_target()
        },
        "build/bin/HelloApp",
    )
    .expect("macos plan");
    let error = macos_plan
        .with_companion(companion.clone())
        .expect_err("a macOS host carries no companion slot");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0817");
    let tvos_companion = BundlePlan::for_target(
        &Target {
            name: "HelloTV".to_owned(),
            platforms: vec![Platform::TvOs],
            min_os: "18.0".to_owned(),
            ..ios_target()
        },
        "build/bin/HelloApp",
    )
    .expect("tvos plan");
    let error = host
        .clone()
        .with_companion(tvos_companion)
        .expect_err("a companion is a watchOS app");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0817");
    let error = hosted
        .clone()
        .with_companion(companion)
        .expect_err("companions do not nest");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0817");
    let _ = host;
}

/// The device-family pin: the `TARGETED_DEVICE_FAMILY` setting rides the
/// plist; an unparsable value refuses typed (`HBR-0818`), the platform
/// default lowers when the setting is absent.
#[test]
fn targeted_device_family_rides_and_refuses_typed() {
    let family = parse_device_family("1,2").expect("parses");
    assert_eq!(family, hbr_bundle::PlistEntry::IntegerArray(vec![1, 2]));
    let error = parse_device_family("1,two").expect_err("non-numeric refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0818");
    // The platform default when the setting is absent: tvOS lowers [3].
    let tvos_target = Target {
        name: "HelloTV".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::TvOs],
        min_os: "18.0".to_owned(),
        settings: BTreeMap::new(),
        ..ios_target()
    };
    let tvos = Destination::new(Platform::TvOs, Environment::Device).expect("admitted");
    let plan = BundlePlan::for_target(&tvos_target, "build/bin/HelloApp").expect("plan");
    let entries = plan.info_plist.entries();
    assert_eq!(
        entries.get("UIDeviceFamily"),
        Some(&hbr_bundle::PlistEntry::IntegerArray(vec![3])),
        "the tvOS platform default"
    );
    assert_eq!(
        entries.get("CFBundleSupportedPlatforms"),
        Some(&hbr_bundle::PlistEntry::Array(vec!["AppleTVOS".to_owned()]))
    );
    let _ = tvos;
    // A tvOS destination plan (the destination-aware path) spells the
    // simulator correctly when asked.
    let tvos_sim = Destination::new(Platform::TvOs, Environment::Simulator).expect("admitted");
    let simulator_plan = BundlePlan::for_destination(
        &tvos_target,
        tvos_sim,
        "build/bin/HelloApp",
        Path::new("/"),
        None,
    )
    .expect("plan");
    let entries = simulator_plan.info_plist.entries();
    assert_eq!(
        entries.get("CFBundleSupportedPlatforms"),
        Some(&hbr_bundle::PlistEntry::Array(vec![
            "AppleTVSimulator".to_owned()
        ])),
        "the simulator spelling"
    );
}

/// The scene-manifest generation pin (HM-67 scope: "`INFOPLIST_KEY_*`
/// generation (launch screen, scene manifest)"): the
/// `UIApplicationSceneManifest_Generation` setting synthesizes the dict
/// with `UIApplicationSupportsMultipleScenes` false, and the generation
/// switches do not ALSO ride through as raw string keys.
#[test]
fn the_scene_manifest_generation_synthesizes_the_dict() {
    let target = Target {
        settings: BTreeMap::from([
            (
                "INFOPLIST_KEY_UIApplicationSceneManifest_Generation".to_owned(),
                "YES".to_owned(),
            ),
            (
                "INFOPLIST_KEY_UILaunchScreen_Generation".to_owned(),
                "YES".to_owned(),
            ),
            (
                "INFOPLIST_KEY_UISupportedInterfaceOrientations".to_owned(),
                "UIInterfaceOrientationPortrait".to_owned(),
            ),
        ]),
        ..ios_target()
    };
    let plan = BundlePlan::for_target(&target, "build/bin/HelloApp").expect("plan");
    let entries = plan.info_plist.entries();
    assert_eq!(
        entries.get("UIApplicationSceneManifest"),
        Some(&hbr_bundle::PlistEntry::Dictionary(BTreeMap::from([(
            "UIApplicationSupportsMultipleScenes".to_owned(),
            hbr_bundle::PlistEntry::Boolean(false),
        )]))),
        "the generated scene manifest"
    );
    assert!(
        !entries.contains_key("UIApplicationSceneManifest_Generation"),
        "the generation switch is consumed, never ridden through as a string"
    );
    assert!(
        !entries.contains_key("UILaunchScreen_Generation"),
        "the launch-screen switch is consumed too"
    );
    assert_eq!(
        entries.get("UISupportedInterfaceOrientations"),
        Some(&hbr_bundle::PlistEntry::String(
            "UIInterfaceOrientationPortrait".to_owned()
        )),
        "ordinary INFOPLIST_KEY_* settings still ride through"
    );
}

/// The back-deployment dylib pin (HM-67 scope: "backdeploy Swift
/// libraries"): the staged dylib installs by basename into the layout's
/// frameworks directory (`Frameworks/` flat, `Contents/Frameworks/` in
/// the macOS tree); a non-token or non-`.dylib` path refuses typed
/// (`HBR-0819`).
#[test]
fn backdeploy_dylibs_install_into_the_frameworks_directory() {
    let root = scratch("hm67-backdeploy");
    let target = ios_target();
    let _ = write_inputs(&root, &target);
    std::fs::create_dir_all(root.join("build")).expect("build dir");
    std::fs::write(
        root.join("build/libswift_Concurrency.dylib"),
        b"fake swift concurrency dylib",
    )
    .expect("dylib staged");
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let plan = plan_for(&root, &target, device, "build/bin/HelloApp")
        .with_backdeploy_dylibs(vec!["build/libswift_Concurrency.dylib".to_owned()])
        .expect("dylibs accepted");
    // The §5.4 seam stays clean through the back-deploy install (no tool
    // runs in assembly).
    let driver = common::driver();
    let output = assemble(&plan, &root, &FileCopy::default()).expect("assembles");
    assert!(
        driver.invocations().is_empty(),
        "bundle assembly never invokes a tool"
    );
    let listing = tree_listing(&output.app_dir);
    assert!(
        listing
            .iter()
            .any(|token| token == "Frameworks/libswift_Concurrency.dylib"),
        "the flat layout installs into Frameworks/: {listing:?}"
    );
    // The macOS tree layout installs into Contents/Frameworks/.
    let macos_target = Target {
        platforms: vec![Platform::MacOs],
        min_os: "13.0".to_owned(),
        ..target.clone()
    };
    std::fs::write(
        root.join("build/libswiftCore.dylib"),
        b"fake swift core dylib",
    )
    .expect("dylib staged");
    let macos_plan = BundlePlan::for_target(&macos_target, "build/bin/HelloApp")
        .expect("plan")
        .with_backdeploy_dylibs(vec!["build/libswiftCore.dylib".to_owned()])
        .expect("dylibs accepted");
    let macos_output = assemble(&macos_plan, &root, &FileCopy::default()).expect("assembles");
    let macos_listing = tree_listing(&macos_output.app_dir);
    assert!(
        macos_listing
            .iter()
            .any(|token| token == "Contents/Frameworks/libswiftCore.dylib"),
        "the Contents tree installs into Contents/Frameworks/: {macos_listing:?}"
    );
    // The refusals.
    let error = plan
        .clone()
        .with_backdeploy_dylibs(vec!["/absolute/libswift.dylib".to_owned()])
        .expect_err("absolute path refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0819");
    let error = plan
        .with_backdeploy_dylibs(vec!["build/libswift.a".to_owned()])
        .expect_err("non-dylib suffix refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0819");
}

/// The companion cache pin (HM-67): a companion edit (its plist digest)
/// changes the outer bundle state key, so the cached consult cannot
/// replay a stale companion.
#[test]
fn the_companion_edit_changes_the_bundle_state_key() {
    let companion_exe = Path::new("Watch/HelloWatch.app/HelloWatch");
    let key_input = |plist_digest: &str| BundleKeyInput {
        toolchain_fingerprint: "fp".to_owned(),
        sdk_fingerprint: String::new(),
        executable: (
            hbr_fs::PathToken::new("build/bin/HelloApp").expect("token"),
            "a".repeat(64),
        ),
        resources: BTreeMap::new(),
        resource_bundles: BTreeMap::new(),
        info_plist_digest: "b".repeat(64),
        product: "Application".to_owned(),
        platform: "ios".to_owned(),
        min_os: "18.0".to_owned(),
        companion: Some(CompanionKeyInput {
            executable: (
                hbr_fs::PathToken::new(companion_exe.to_str().expect("ascii")).expect("token"),
                "c".repeat(64),
            ),
            resources: BTreeMap::new(),
            info_plist_digest: plist_digest.to_owned(),
            product: "Application".to_owned(),
            platform: "watchos".to_owned(),
        }),
        embeds: Vec::new(),
    };
    let first = hbr_bundle::state_key(&key_input("d".repeat(64).as_str())).expect("key");
    let second = hbr_bundle::state_key(&key_input("e".repeat(64).as_str())).expect("key");
    assert_ne!(first, second, "a companion plist edit invalidates the key");
}

/// The policy consult refuses the unowned inputs typed: a Catalyst
/// destination (`HBR-0817` family — HM-71 owns the catalyst policy) and
/// an unknown platform name.
#[test]
fn the_policy_refuses_unowned_inputs_typed() {
    let catalyst =
        Destination::new(Platform::Catalyst, Environment::MacCatalyst).expect("admitted");
    let error = PlatformBundlePolicy::new(catalyst, "13.0", None)
        .expect_err("HM-71 owns the catalyst policy");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0817");
    let error = hbr_bundle::BundleLayout::for_platform_name("macosx")
        .expect_err("an SDKROOT spelling is not a canonical name");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0801");
}
