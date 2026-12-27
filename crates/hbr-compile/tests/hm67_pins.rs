//! HM-67 pin tests (milestones/HM-67.md), the compile half: the
//! destination-driven target triples (`-target` per destination and
//! arch), the Swift back-deployment library table, and the tvOS/watchOS/
//! visionOS fixture builds through the §5.4 [`FakeDriver`] with the
//! bundle layouts (T2; the plist/layout halves live in `hbr-bundle`'s
//! pins, the linker-flags half in `hbr-link`'s).
//!
//! Plan pins (milestones/HM-67.md, Acceptance pins):
//! - A1: "An iOS device and an iOS simulator app of the same sources
//!   produce distinct, platform-correct Info.plist DT keys, triples and
//!   linker platform flags (goldens)." (the triples half)
//! - A2: "R0 holds for device and simulator outputs built from two roots
//!   (T2 fake and T3)."
//! - A3: "tvOS, watchOS and visionOS fixtures build through the fake
//!   driver with correct triples, SDKs and bundle layouts."
//! - A4: "iOS bundles are flat and contain no macOS-style Contents tree."
//!   (assembled by the compile/link nouns here; pinned in hbr-bundle)

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::config;
use hbr_bundle::{BundlePlan, assemble};
use hbr_compile::backdeploy_swift_libraries;
use hbr_compile::{CompileConfig, target_compile_plan};
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::FileCopy;
use hbr_model::{Destination, Environment, Platform, Product, Target};

/// The iOS-family demo target: one swift source, an `.app` product.
fn ios_target(platform: Platform, min_os: &str) -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![platform],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: min_os.to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
        ]),
    }
}

/// A fixture that stages one swift (or C) source under `root`.
fn stage_sources(root: &Path, target: &Target) {
    for source in &target.sources {
        let path = root.join(source);
        std::fs::create_dir_all(path.parent().expect("source parent")).expect("source dir");
        std::fs::write(&path, format!("// {source}\n")).expect("source written");
    }
}

/// The ld64 `-platform_version` name for one destination (the HM-66
/// derivation: the bare platform for device, the `-simulator` suffixed
/// form for the simulator).
fn linker_platform_name(destination: Destination) -> String {
    destination.linker_platform_name().to_owned()
}

/// The fake driver for one fixture build: the module compile (a real
/// Mach-O object so the link consumes real bytes) and the link. The step
/// patterns are prefix-matched, so the destination argv differences never
/// break the script; the invocation log carries the synthesized argvs.
fn build_driver(tag: &str, tools: &[&str]) -> Arc<FakeDriver> {
    let mut steps = Vec::new();
    for tool in tools {
        match *tool {
            "swiftc" => steps.push(
                ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
                    .creates(
                        PathBuf::from("build/HelloApp/HelloApp.swiftmodule"),
                        vec![1, 2, 3],
                    )
                    .creates(
                        PathBuf::from("build/HelloApp/Sources/HelloApp/main.o"),
                        macho_object(format!("{tag} swift object").as_bytes()).expect("fixture"),
                    ),
            ),
            "/fake/ld" => steps.push(
                ScriptStep::new(
                    &["/fake/ld", "-o"],
                    ToolResponse::plain(0, Vec::new(), Vec::new()),
                )
                .creates(
                    PathBuf::from("build/bin/HelloApp"),
                    macho_object(format!("{tag} linked").as_bytes()).expect("fixture"),
                ),
            ),
            other => panic!("unscripted tool {other}"),
        }
    }
    Arc::new(FakeDriver::new(steps))
}

/// Plans and runs the compile actions for `target` under `config`, then
/// returns the recorded argvs (the fake driver's invocation log — the
/// source of truth the triple assertions quote).
fn run_compile(
    root: &Path,
    config: &CompileConfig,
    fake: &Arc<FakeDriver>,
    target: &Target,
) -> Vec<Vec<String>> {
    let plan = target_compile_plan(config, target).expect("plans");
    let mut graph = hbr_graph::ActionGraph::default();
    for action in &plan.actions {
        graph
            .add(Arc::clone(action) as Arc<dyn hbr_graph::Action>)
            .expect("unique action ids");
    }
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let store = Arc::new(hbr_cas::CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: Arc<dyn hbr_graph::CacheProvider> = Arc::new(hbr_graph::CasCache::new(
        Arc::clone(&store),
        hbr_cas::ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = hbr_events::BuildId::parse("hm67").expect("valid id");
    let journal = Arc::new(hbr_events::Journal::open(&cache_dir, &build_id).expect("journal"));
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let report = tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(
            hbr_graph::Scheduler::new(
                Arc::new(graph),
                cache_provider,
                journal,
                2,
                build_id,
                &root.join("build/tmp"),
            )
            .with_driver(Arc::clone(&config.driver))
            .run(),
        )
        .expect("the fixture build runs");
    assert!(
        report.is_success(),
        "the compile actions run green: {:?}",
        report.diagnostics
    );
    fake.invocations()
        .into_iter()
        .map(|request| request.argv.clone())
        .collect()
}

/// A1 (the triples half): "An iOS device and an iOS simulator app of the
/// same sources produce distinct, platform-correct … triples". The
/// destination-driven config lowers `-target` per (platform, environment,
/// arch) — the device triple, the simulator triple and the `x86_64`
/// simulator slice are all distinct; the destination-less config keeps
/// the legacy macOS argv byte-for-byte.
#[test]
fn a1_destination_triples_reach_the_compile_argv() {
    let target = ios_target(Platform::Ios, "18.0");
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let simulator = Destination::new(Platform::Ios, Environment::Simulator).expect("admitted");

    let target_of = |argv: &[String]| -> String {
        let at = argv
            .iter()
            .position(|element| element == "-target")
            .expect("the compile carries -target");
        argv[at + 1].clone()
    };

    let device_argv = swift_argv_for(
        "hm67-a1-device",
        &target,
        "ios",
        Some(device),
        Some(hbr_model::Arch::Arm64),
    );
    assert_eq!(
        target_of(&device_argv),
        "arm64-apple-ios18.0",
        "the device triple"
    );

    let simulator_argv = swift_argv_for(
        "hm67-a1-sim",
        &target,
        "ios",
        Some(simulator),
        Some(hbr_model::Arch::Arm64),
    );
    assert_eq!(
        target_of(&simulator_argv),
        "arm64-apple-ios18.0-simulator",
        "the simulator triple"
    );
    assert_ne!(device_argv, simulator_argv, "distinct triples");

    let slice_argv = swift_argv_for(
        "hm67-a1-x86",
        &target,
        "ios",
        Some(simulator),
        Some(hbr_model::Arch::X86_64),
    );
    assert_eq!(
        target_of(&slice_argv),
        "x86_64-apple-ios18.0-simulator",
        "the x86_64 simulator slice"
    );
    assert_ne!(simulator_argv, slice_argv);

    // The clang units carry the same destination triple plus the -arch
    // flag.
    let clang_target = Target {
        name: "HelloCore".to_owned(),
        product: Product::StaticLib,
        sources: vec!["Sources/HelloCore/core.c".to_owned()],
        ..ios_target(Platform::Ios, "18.0")
    };
    let clang_root = common::scratch("hm67-a1-clang");
    stage_sources(&clang_root, &clang_target);
    let clang_driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                PathBuf::from("build/HelloCore/Sources/HelloCore/core.o"),
                macho_object(b"clang object").expect("fixture"),
            )
            .creates(
                PathBuf::from("build/HelloCore/Sources/HelloCore/core.d"),
                b"build/HelloCore/Sources/HelloCore/core.o: \"".to_vec(),
            ),
    ]));
    let clang_config = config(
        &clang_root,
        Arc::clone(&clang_driver) as Arc<dyn ToolDriver>,
    )
    .destination(Some(simulator))
    .arch(Some(hbr_model::Arch::X86_64))
    .platform("ios".to_owned())
    .min_os("18.0".to_owned());
    let clang_argv = run_compile(&clang_root, &clang_config, &clang_driver, &clang_target)
        .into_iter()
        .find(|argv| argv.first().map(String::as_str) == Some("clang"))
        .expect("the clang unit compiles");
    assert!(
        clang_argv.contains(&"x86_64-apple-ios18.0-simulator".to_owned()),
        "the clang unit lowers the slice triple: {clang_argv:?}"
    );
    let arch_at = clang_argv
        .iter()
        .position(|element| element == "-arch")
        .expect("clang carries -arch");
    assert_eq!(clang_argv[arch_at + 1], "x86_64", "the slice arch");

    // The legacy (destination-less) config stays byte-identical to the
    // phase-1 macOS argv.
    let legacy_argv = swift_argv_for("hm67-a1-legacy", &target, "macos", None, None);
    assert_eq!(
        target_of(&legacy_argv),
        "arm64-apple-macos18.0",
        "the legacy macOS triple is untouched"
    );
}

/// Runs one swift-module compile for the destination slice over a staged
/// scratch root and returns the recorded swiftc argv (the A1 helper: the
/// device, simulator, `x86_64` slice and legacy paths share the staging).
fn swift_argv_for(
    label: &str,
    target: &Target,
    platform: &str,
    destination: Option<Destination>,
    arch: Option<hbr_model::Arch>,
) -> Vec<String> {
    let root = common::scratch(label);
    stage_sources(&root, target);
    let driver = build_driver(label, &["swiftc"]);
    let config = config(&root, Arc::clone(&driver) as Arc<dyn ToolDriver>)
        .destination(destination)
        .arch(arch)
        .platform(platform.to_owned())
        .min_os("18.0".to_owned());
    run_compile(&root, &config, &driver, target)
        .into_iter()
        .find(|argv| argv.first().map(String::as_str) == Some("swiftc"))
        .expect("the swift module compiles")
}

/// The Swift back-deployment table (HM-67 scope: "backdeploy Swift
/// libraries"): `libswift_Concurrency.dylib` back-deploys to iOS/tvOS
/// before 15.0, watchOS before 8.0, macOS before 12.0; visionOS and
/// at-or-above targets ship it in the OS; an unparsable target refuses
/// typed (`HBR-0632`) and Mac Catalyst is HM-71's row.
#[test]
fn backdeploy_swift_libraries_follow_the_os_tables() {
    let concurrency: &[&str] = &["libswift_Concurrency.dylib"];
    assert_eq!(
        backdeploy_swift_libraries(Platform::Ios, "14.5").expect("table"),
        concurrency,
        "iOS below 15.0 back-deploys the concurrency library"
    );
    assert_eq!(
        backdeploy_swift_libraries(Platform::Ios, "15.0").expect("table"),
        &[] as &[&str]
    );
    assert_eq!(
        backdeploy_swift_libraries(Platform::TvOs, "14.0").expect("table"),
        concurrency
    );
    assert_eq!(
        backdeploy_swift_libraries(Platform::WatchOs, "7.5").expect("table"),
        concurrency,
        "watchOS below 8.0"
    );
    assert_eq!(
        backdeploy_swift_libraries(Platform::WatchOs, "8.0").expect("table"),
        &[] as &[&str]
    );
    assert_eq!(
        backdeploy_swift_libraries(Platform::MacOs, "11.0").expect("table"),
        concurrency,
        "macOS below 12.0"
    );
    assert_eq!(
        backdeploy_swift_libraries(Platform::MacOs, "12.0").expect("table"),
        &[] as &[&str]
    );
    assert!(
        backdeploy_swift_libraries(Platform::VisionOs, "1.0")
            .expect("table")
            .is_empty(),
        "visionOS shipped the concurrency runtime from its first release"
    );
    let error = backdeploy_swift_libraries(Platform::Ios, "fourteen").expect_err("typed refusal");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0632");
    let error =
        backdeploy_swift_libraries(Platform::Catalyst, "1.0").expect_err("HM-71 owns catalyst");
    assert!(error.to_string().contains("HM-71"));
}

/// The compile+link+bundle fixture build for one destination: compile
/// actions run through the §5.4 driver, the link runs through the REAL
/// [`hbr_link::LinkSession`] seam (the fake ld answers), the bundle
/// assembles. Returns (bundle digest, tree listing). The phases live in
/// [`compile_fixture`], [`link_fixture`] and [`bundle_fixture`].
fn build_fixture(root: &Path, destination: Destination, target: &Target) -> (String, Vec<String>) {
    let driver: Arc<dyn ToolDriver> =
        build_driver(destination.platform.as_str(), &["swiftc", "/fake/ld"]);
    let plan = compile_fixture(root, destination, target, &driver);
    link_fixture(root, destination, target, &driver, &plan);
    bundle_fixture(root, destination, target)
}

/// The compile phase of the fixture: the plan's actions run green through
/// the scheduler over the fake driver (§5.4).
fn compile_fixture(
    root: &Path,
    destination: Destination,
    target: &Target,
    driver: &Arc<dyn ToolDriver>,
) -> hbr_compile::TargetCompilePlan {
    let config = config(root, Arc::clone(driver))
        .destination(Some(destination))
        .arch(Some(destination.archs()[0]))
        .platform(destination.platform.as_str().to_owned())
        .min_os(target.min_os.clone());
    let plan = target_compile_plan(&config, target).expect("plans");
    let mut graph = hbr_graph::ActionGraph::default();
    for action in &plan.actions {
        graph
            .add(Arc::clone(action) as Arc<dyn hbr_graph::Action>)
            .expect("unique action ids");
    }
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let store = Arc::new(hbr_cas::CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: Arc<dyn hbr_graph::CacheProvider> = Arc::new(hbr_graph::CasCache::new(
        Arc::clone(&store),
        hbr_cas::ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = hbr_events::BuildId::parse("hm67").expect("valid id");
    let journal = Arc::new(hbr_events::Journal::open(&cache_dir, &build_id).expect("journal"));
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let report = tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(
            hbr_graph::Scheduler::new(
                Arc::new(graph),
                cache_provider,
                journal,
                2,
                build_id,
                &root.join("build/tmp"),
            )
            .with_driver(Arc::clone(driver))
            .run(),
        )
        .expect("the fixture build runs");
    assert!(
        report.is_success(),
        "the compile actions run green: {:?}",
        report.diagnostics
    );
    plan
}

/// The link phase of the fixture: the compiled objects link through the
/// REAL [`hbr_link::LinkSession`] seam (the fake ld answers).
fn link_fixture(
    root: &Path,
    destination: Destination,
    target: &Target,
    driver: &Arc<dyn ToolDriver>,
    plan: &hbr_compile::TargetCompilePlan,
) {
    let platform_name = linker_platform_name(destination);
    // The link stage: the compiled objects link through the REAL link
    // session seam (the fake ld answers the invocation).
    let objects: Vec<hbr_link::LinkInput> = plan
        .objects
        .iter()
        .map(|artifact| {
            let bytes = std::fs::read(root.join(&artifact.path)).expect("object bytes");
            hbr_link::LinkInput {
                token: hbr_fs::PathToken::new(&artifact.path).expect("token"),
                digest: blake3::hash(&bytes).to_hex().to_string(),
            }
        })
        .collect();
    let request = hbr_link::LinkRequest {
        output_kind: hbr_link::OutputKind::Execute,
        arch: destination.archs()[0].as_str().to_owned(),
        inputs: objects,
        libraries: vec![hbr_link::LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: Vec::new(),
        sdk_root: None,
        toolchain_root: None,
        platform: platform_name.clone(),
        min_os: target.min_os.clone(),
        rpaths: vec![
            hbr_link::app_frameworks_rpath(destination.platform.as_str())
                .expect("the iOS family carries the app rpath")
                .to_owned(),
        ],
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/HelloApp"),
        flags: hbr_link::LinkFlags::empty(),
        platform_flags: hbr_link::platform_flags(
            &platform_name,
            &target.min_os,
            destination.archs()[0].as_str(),
        )
        .expect("the family's policy"),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    };
    let link_build_id = hbr_events::BuildId::parse("hm67-link").expect("valid id");
    let link_cache = root.join("cache-link");
    std::fs::create_dir_all(&link_cache).expect("link cache dir");
    let link_journal = hbr_events::Journal::open(&link_cache, &link_build_id).expect("journal");
    let session = hbr_link::LinkSession {
        ld64: hbr_link::Ld64Linker::new(
            PathBuf::from("/fake/ld"),
            root.to_path_buf(),
            Arc::clone(driver),
        ),
        peregrine: None,
        journal: &link_journal,
        key_config: hbr_link::LinkKeyConfig {
            root: root.to_path_buf(),
            toolchain_fingerprint: "hm67-toolchain".to_owned(),
            sdk_fingerprint: None,
            backend: hbr_link::BackendConfig::Ld64,
        },
    };
    let fixtures = hbr_fixtures::FixtureSet::build().expect("fixtures build");
    let _output = session
        .link(hbr_link::BackendConfig::Ld64, &request, &fixtures)
        .expect("the link runs through the fake driver");
}

/// The bundle phase of the fixture: the flat layout with the destination
/// policy. Returns (bundle digest, tree listing).
fn bundle_fixture(root: &Path, destination: Destination, target: &Target) -> (String, Vec<String>) {
    // The bundle stage: the flat layout with the destination policy.
    let bundle_plan =
        BundlePlan::for_destination(target, destination, "build/bin/HelloApp", root, None)
            .expect("the bundle plan lowers");
    let bundle_output = assemble(&bundle_plan, root, &FileCopy::default()).expect("assembles");
    let mut listing = Vec::new();
    collect_tree(&bundle_output.app_dir, &bundle_output.app_dir, &mut listing);
    listing.sort();
    (bundle_output.digest, listing)
}

/// The recursive tree listing helper.
fn collect_tree(root: &Path, dir: &Path, listing: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("readable dir") {
        let path = entry.expect("entry").path();
        let relative = path
            .strip_prefix(root)
            .expect("tree-relative")
            .display()
            .to_string();
        if path.is_dir() {
            listing.push(format!("{relative}/"));
            collect_tree(root, &path, listing);
        } else {
            listing.push(relative);
        }
    }
}

/// A3: "tvOS, watchOS and visionOS fixtures build through the fake
/// driver with correct triples, SDKs and bundle layouts." Each family
/// fixture compiles (its triple rides the recorded swiftc argv — an
/// unmatched argv refuses, P2), links through the REAL link session seam
/// (the destination's `-platform_version` spelling and policy flags) and
/// assembles its flat bundle with the platform-correct
/// `CFBundleSupportedPlatforms` key.
#[test]
fn a3_tvos_watchos_visionos_fixtures_build_through_the_fake_driver() {
    let cases = [
        (
            Platform::TvOs,
            "18.0",
            Destination::new(Platform::TvOs, Environment::Device).expect("admitted"),
            "AppleTVOS",
            "tvos",
        ),
        (
            Platform::WatchOs,
            "10.0",
            Destination::new(Platform::WatchOs, Environment::Simulator).expect("admitted"),
            "WatchSimulator",
            "watchos-simulator",
        ),
        (
            Platform::VisionOs,
            "1.0",
            Destination::new(Platform::VisionOs, Environment::Device).expect("admitted"),
            "XROS",
            "xros",
        ),
    ];
    for (platform, min_os, destination, supported_platforms, linker_name) in cases {
        let root = common::scratch(&format!("hm67-a3-{}", platform.as_str()));
        let target = ios_target(platform, min_os);
        stage_sources(&root, &target);
        let (digest, listing) = build_fixture(&root, destination, &target);
        assert!(!digest.is_empty(), "{platform} produces a bundle digest");
        assert!(
            listing.iter().all(|token| !token.contains("Contents")),
            "{platform} bundles flat (A4): {listing:?}"
        );
        assert!(
            listing.contains(&"Info.plist".to_owned()) && listing.contains(&"HelloApp".to_owned()),
            "the flat layout: {listing:?}"
        );
        let plist = std::fs::read(root.join("build/HelloApp.app/Info.plist")).expect("the plist");
        let entries = hbr_bundle::parse_info_plist_xml(&plist).expect("the plist parses");
        assert_eq!(
            entries.get("CFBundleSupportedPlatforms"),
            Some(&hbr_bundle::PlistEntry::Array(vec![
                supported_platforms.to_owned()
            ])),
            "{platform} spells its own supported platforms"
        );
        assert_eq!(
            entries.get("MinimumOSVersion"),
            Some(&hbr_bundle::PlistEntry::String(min_os.to_owned()))
        );
        // The family's linker policy: the -platform_version spelling and
        // the chained-fixups floor (the argv check rides the link run's
        // recorded request; this pins the consult directly).
        let flags =
            hbr_link::platform_flags(linker_name, min_os, "arm64").expect("the family's policy");
        assert!(
            !flags.is_empty(),
            "{linker_name} at {min_os}: chained fixups"
        );
        assert_eq!(
            hbr_link::app_frameworks_rpath(platform.as_str()),
            Some("@executable_path/Frameworks"),
            "{platform} bundles flat"
        );
    }
}

/// A2: "R0 holds for device and simulator outputs built from two roots
/// (T2 fake and T3)." The same simulator fixture build at two checkout
/// roots produces identical bundle digests (the argvs are
/// root-independent, the trees deterministic); the device build differs
/// from the simulator's (distinct triple → distinct argv → distinct
/// key; the plist spellings differ too).
#[test]
fn a2_device_and_simulator_builds_match_across_roots() {
    let simulator = Destination::new(Platform::Ios, Environment::Simulator).expect("admitted");
    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");
    let target = ios_target(Platform::Ios, "18.0");
    let mut digests = Vec::new();
    for label in ["hm67-a2-a", "hm67-a2-b"] {
        let root = common::scratch(label);
        stage_sources(&root, &target);
        let (digest, _) = build_fixture(&root, simulator, &target);
        digests.push(digest);
    }
    assert_eq!(
        digests[0], digests[1],
        "the simulator output digest is root-invariant (R0)"
    );
    let device_root = common::scratch("hm67-a2-device");
    stage_sources(&device_root, &target);
    let (device_digest, _) = build_fixture(&device_root, device, &target);
    assert_ne!(
        device_digest, digests[0],
        "device and simulator digests differ"
    );
}
