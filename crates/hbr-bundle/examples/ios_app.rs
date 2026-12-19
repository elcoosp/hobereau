//! The HM-67 demo (`examples/ios_app.rs`): the iOS-family device and
//! simulator builds of the same sources — the destination bundle policy
//! (flat layout, platform plist keys), the watch companion embedding and
//! the back-deployment dylib install, runnable on Linux (no real tools —
//! bundle assembly is pure file orchestration).
//!
//! Run: `cargo run -p hbr-bundle --example ios_app`

use std::collections::BTreeMap;

use hbr_bundle::{BundlePlan, PlatformBundlePolicy, assemble};
use hbr_fs::FileCopy;
use hbr_model::{Destination, Environment, Platform, Product, Target};

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-ios-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("root");

    // The demo target: an iOS app with one resource, the launch-screen
    // generation setting and the iPad+iPhone device family.
    let target = Target {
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
    };

    // Stage the executable and the resource (the link's product rides the
    // compile/link stages; the demo stages the artifact directly).
    std::fs::create_dir_all(root.join("build/bin")).expect("bin");
    std::fs::write(root.join("build/bin/HelloApp"), b"HelloApp Mach-O").expect("exe");
    std::fs::create_dir_all(root.join("Sources/HelloApp/Assets")).expect("assets");
    std::fs::write(root.join("Sources/HelloApp/Assets/carrot.txt"), b"carrot").expect("res");
    // The back-deployment dylib the compile-side table names for iOS 14.x
    // targets (the demo stages it; the pipeline wires the real table).
    std::fs::write(
        root.join("build/libswift_Concurrency.dylib"),
        b"swift concurrency dylib",
    )
    .expect("dylib");

    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let simulator = Destination::new(Platform::Ios, Environment::Simulator).expect("admitted");

    for destination in [device, simulator] {
        let policy = PlatformBundlePolicy::new(destination, "18.0", Some("1,2")).expect("policy");
        let plan =
            BundlePlan::for_destination(&target, destination, "build/bin/HelloApp", &root, None)
                .expect("plan")
                .with_backdeploy_dylibs(vec!["build/libswift_Concurrency.dylib".to_owned()])
                .expect("dylibs");
        let output = assemble(&plan, &root, &FileCopy::default()).expect("assembles");
        println!(
            "{} ({}): {}",
            plan.app_dir_name(),
            match policy.layout() {
                hbr_bundle::BundleLayout::Flat => "flat",
                hbr_bundle::BundleLayout::ContentsTree => "Contents",
            },
            output.app_dir.display()
        );
        let plist = std::fs::read_to_string(output.app_dir.join("Info.plist")).expect("plist");
        let platform_key = plist
            .split("CFBundleSupportedPlatforms")
            .nth(1)
            .and_then(|rest| rest.split('<').nth(3).and_then(|s| s.split('<').next()))
            .unwrap_or("?");
        println!("  CFBundleSupportedPlatforms: {platform_key}");
    }

    // The watch companion: an iOS app embedding a watchOS app at
    // Watch/<app>.
    let watch_target = Target {
        name: "HelloWatch".to_owned(),
        platforms: vec![Platform::WatchOs],
        min_os: "10.0".to_owned(),
        ..target.clone()
    };
    std::fs::write(root.join("build/bin/HelloWatch"), b"Watch Mach-O").expect("watch exe");
    let companion = BundlePlan::for_target(&watch_target, "build/bin/HelloWatch").expect("watch");
    let device_plan =
        BundlePlan::for_destination(&target, device, "build/bin/HelloApp", &root, None)
            .expect("plan")
            .with_companion(companion)
            .expect("an iOS host embeds a watchOS app");
    let output = assemble(&device_plan, &root, &FileCopy::default()).expect("assembles");
    println!(
        "companion: {}/Watch/HelloWatch.app",
        output.app_dir.display()
    );
    let _ = std::fs::remove_dir_all(&root);
}
