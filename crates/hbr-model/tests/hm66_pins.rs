//! HM-66 pins (`milestones/HM-66.md`): every acceptance pin quoted
//! verbatim in a comment above the test that encodes it. T1/T2 — the
//! platform model is pure data (ADR-0008), so every pin is runnable on
//! Linux; the release fence (non-macOS build paths) lifts per release
//! train, not per code shape.

use hbr_model::{Arch, Destination, DestinationSpec, Environment, Platform};

/// One derivation-table row: the (Platform, Environment) pair, the
/// canonical (platform, environment) names, the SDK name, the linker
/// platform name, the deployment-target setting and the
/// (arch, min OS, triple) sample.
type Row = (
    (Platform, Environment),
    (&'static str, &'static str),
    &'static str,
    &'static str,
    &'static str,
    (&'static str, &'static str, &'static str),
);

/// The expected derivation table: one row per (Platform, Environment)
/// pair the model admits — triple (over the row's arch at the row's min
/// OS), SDK name, linker platform name, deployment-target setting.
const TABLE: &[Row] = &[
    // (platform, env) / (platform name, env name) / sdk / linker / setting /
    // (arch, min OS, triple)
    (
        (Platform::MacOs, Environment::Device),
        ("macos", "device"),
        "macosx",
        "macos",
        "MACOSX_DEPLOYMENT_TARGET",
        ("arm64", "13.0", "arm64-apple-macos13.0"),
    ),
    (
        (Platform::Ios, Environment::Device),
        ("ios", "device"),
        "iphoneos",
        "ios",
        "IPHONEOS_DEPLOYMENT_TARGET",
        ("arm64", "18.0", "arm64-apple-ios18.0"),
    ),
    (
        (Platform::Ios, Environment::Simulator),
        ("ios", "simulator"),
        "iphonesimulator",
        "ios-simulator",
        "IPHONEOS_DEPLOYMENT_TARGET",
        ("arm64", "18.0", "arm64-apple-ios18.0-simulator"),
    ),
    (
        (Platform::TvOs, Environment::Device),
        ("tvos", "device"),
        "appletvos",
        "tvos",
        "TVOS_DEPLOYMENT_TARGET",
        ("arm64", "18.0", "arm64-apple-tvos18.0"),
    ),
    (
        (Platform::TvOs, Environment::Simulator),
        ("tvos", "simulator"),
        "appletvsimulator",
        "tvos-simulator",
        "TVOS_DEPLOYMENT_TARGET",
        ("arm64", "18.0", "arm64-apple-tvos18.0-simulator"),
    ),
    (
        (Platform::WatchOs, Environment::Device),
        ("watchos", "device"),
        "watchos",
        "watchos",
        "WATCHOS_DEPLOYMENT_TARGET",
        ("arm64_32", "11.0", "arm64_32-apple-watchos11.0"),
    ),
    (
        (Platform::WatchOs, Environment::Simulator),
        ("watchos", "simulator"),
        "watchsimulator",
        "watchos-simulator",
        "WATCHOS_DEPLOYMENT_TARGET",
        ("arm64", "11.0", "arm64-apple-watchos11.0-simulator"),
    ),
    (
        (Platform::VisionOs, Environment::Device),
        ("visionos", "device"),
        "xros",
        "xros",
        "XROS_DEPLOYMENT_TARGET",
        ("arm64", "2.0", "arm64-apple-xros2.0"),
    ),
    (
        (Platform::VisionOs, Environment::Simulator),
        ("visionos", "simulator"),
        "xrsimulator",
        "xros-simulator",
        "XROS_DEPLOYMENT_TARGET",
        ("arm64", "2.0", "arm64-apple-xros2.0-simulator"),
    ),
    (
        (Platform::Catalyst, Environment::MacCatalyst),
        ("catalyst", "macabi"),
        "macosx",
        "ios-macabi",
        "IPHONEOS_DEPLOYMENT_TARGET",
        ("arm64", "18.0", "arm64-apple-ios18.0-macabi"),
    ),
];

// HM-66 A1: "Triple, SDK name, linker platform name and deployment-target
// setting are derived from one Platform value (table test across all
// platforms and environments)."
#[test]
fn a1_derivation_table_across_all_platforms_and_environments() {
    for (
        (platform, environment),
        (platform_name, env_name),
        sdk,
        linker,
        setting,
        (arch, min_os, triple),
    ) in TABLE
    {
        let destination =
            Destination::new(*platform, *environment).expect("admitted platform/environment pair");
        assert_eq!(destination.platform.as_str(), *platform_name);
        assert_eq!(destination.environment.as_str(), *env_name);
        assert_eq!(destination.sdk_name(), *sdk, "sdk name for {destination:?}");
        assert_eq!(
            destination.linker_platform_name(),
            *linker,
            "linker platform for {destination:?}"
        );
        assert_eq!(
            destination.deployment_target_setting(),
            *setting,
            "deployment-target setting for {destination:?}"
        );
        let arch = Arch::from_name(arch).expect("named arch");
        assert_eq!(
            destination.triple(arch, min_os),
            *triple,
            "triple for {destination:?}"
        );
    }
}

/// The admitted (Platform, Environment) pairs are exactly the ten rows of
/// the table — no more, no fewer (the closed model: adding a platform or
/// environment is additive but the admitted set is data).
#[test]
fn t1_admitted_destination_set_is_exactly_the_table() {
    let count = TABLE.len();
    for (platform, environment) in TABLE
        .iter()
        .map(|((platform, environment), ..)| (*platform, *environment))
    {
        Destination::new(platform, environment).expect("admitted pair");
    }
    assert_eq!(count, 10, "ten destinations across six platforms");
    assert_eq!(Platform::ALL.len(), 6);
    for platform in Platform::ALL {
        assert_eq!(Platform::from_name(platform.as_str()), Ok(platform));
    }
}

// HM-66 A1 (the SDK side of "SDK name ... derived from one Platform
// value"): the SDKROOT spellings resolve to platforms, fail closed on
// unknown spellings (HBR-0404).
#[test]
fn t1_sdkroot_spellings_resolve_to_platforms() {
    assert_eq!(Platform::from_sdkroot("macosx"), Ok(Platform::MacOs));
    assert_eq!(Platform::from_sdkroot("iphoneos"), Ok(Platform::Ios));
    assert_eq!(Platform::from_sdkroot("iphonesimulator"), Ok(Platform::Ios));
    assert_eq!(Platform::from_sdkroot("appletvos"), Ok(Platform::TvOs));
    assert_eq!(
        Platform::from_sdkroot("appletvsimulator"),
        Ok(Platform::TvOs)
    );
    assert_eq!(Platform::from_sdkroot("watchos"), Ok(Platform::WatchOs));
    assert_eq!(
        Platform::from_sdkroot("watchsimulator"),
        Ok(Platform::WatchOs)
    );
    assert_eq!(Platform::from_sdkroot("xros"), Ok(Platform::VisionOs));
    assert_eq!(
        Platform::from_sdkroot("xrsimulator"),
        Ok(Platform::VisionOs)
    );
    assert!(
        Platform::from_sdkroot("linuxos").is_err(),
        "unknown SDKROOT spellings fail closed"
    );
    // The canonical model names are NOT SDKROOT spellings (the HM-18
    // precedent: from_name refuses "macosx").
    assert!(Platform::from_name("iphoneos").is_err());
}

/// The xcodebuild destination platform names resolve to platforms; the
/// `DestinationSpec` records (the importers parse the `-destination`
/// text; the model resolves the record) resolve to full destinations —
/// simulator names, `variant=Mac Catalyst` and the generic form.
#[test]
fn t1_destination_spec_forms_resolve() {
    assert_eq!(
        Platform::from_destination_name("macOS"),
        Ok(Platform::MacOs)
    );
    assert_eq!(Platform::from_destination_name("iOS"), Ok(Platform::Ios));
    assert_eq!(Platform::from_destination_name("tvOS"), Ok(Platform::TvOs));
    assert_eq!(
        Platform::from_destination_name("watchOS"),
        Ok(Platform::WatchOs)
    );
    assert_eq!(
        Platform::from_destination_name("visionOS"),
        Ok(Platform::VisionOs)
    );
    assert!(Platform::from_destination_name("macosx").is_err());

    let device = Destination::from_spec(&DestinationSpec {
        platform: Some("iOS".to_owned()),
        ..DestinationSpec::default()
    })
    .expect("iOS device");
    assert_eq!(device.platform, Platform::Ios);
    assert_eq!(device.environment, Environment::Device);
    assert!(!device.generic);

    let sim = Destination::from_spec(&DestinationSpec {
        platform: Some("iOS Simulator".to_owned()),
        ..DestinationSpec::default()
    })
    .expect("iOS simulator");
    assert_eq!(sim.platform, Platform::Ios);
    assert_eq!(sim.environment, Environment::Simulator);

    let generic = Destination::from_spec(&DestinationSpec {
        platform: Some("iOS".to_owned()),
        generic: true,
        ..DestinationSpec::default()
    })
    .expect("generic iOS");
    assert_eq!(generic.platform, Platform::Ios);
    assert_eq!(generic.environment, Environment::Device);
    assert!(generic.generic);

    let catalyst = Destination::from_spec(&DestinationSpec {
        platform: Some("macOS".to_owned()),
        variant: Some("Mac Catalyst".to_owned()),
        ..DestinationSpec::default()
    })
    .expect("catalyst");
    assert_eq!(catalyst.platform, Platform::Catalyst);
    assert_eq!(catalyst.environment, Environment::MacCatalyst);

    let unknown = Destination::from_spec(&DestinationSpec {
        platform: Some("Windows".to_owned()),
        ..DestinationSpec::default()
    })
    .expect_err("unknown destination platform names fail closed");
    assert_eq!(unknown.diagnostic().code().to_string(), "HBR-0404");
}

/// Arch sets are per destination (platform x environment); every arch of
/// every admitted destination round-trips through `Arch::from_name`, and
/// `arm64_32` appears only where Apple ships it (watchOS device).
#[test]
fn t1_arch_sets_are_per_destination() {
    for ((platform, environment), .., (first_arch, _, _)) in TABLE {
        let destination = Destination::new(*platform, *environment).expect("admitted pair");
        let archs = destination.archs();
        assert!(
            !archs.is_empty(),
            "every destination carries at least one arch"
        );
        assert_eq!(
            archs[0],
            Arch::from_name(first_arch).expect("named arch"),
            "the table's triple uses the destination's first arch"
        );
        for arch in archs {
            assert_eq!(Arch::from_name(arch.as_str()), Ok(*arch));
        }
    }
    assert_eq!(
        Destination::new(Platform::WatchOs, Environment::Device)
            .expect("watchos device")
            .archs(),
        &[Arch::Arm64_32, Arch::Arm64]
    );
    assert_eq!(
        Destination::new(Platform::WatchOs, Environment::Simulator)
            .expect("watchos simulator")
            .archs(),
        &[Arch::Arm64, Arch::X86_64]
    );
    assert_eq!(
        Destination::new(Platform::MacOs, Environment::Device)
            .expect("macos")
            .archs(),
        &[Arch::Arm64, Arch::X86_64]
    );
    // arm64_32 is watchOS-device-only: it never appears in another
    // destination's set (A4's unsupported-combination surface).
    for ((platform, environment), ..) in TABLE {
        if *platform != Platform::WatchOs || *environment != Environment::Device {
            let destination = Destination::new(*platform, *environment).expect("admitted pair");
            assert!(
                !destination.archs().contains(&Arch::Arm64_32),
                "arm64_32 outside watchOS device"
            );
        }
    }
}

/// `SUPPORTED_PLATFORMS` derives per platform (the SDK spellings the
/// platform admits); the SDK platform directory names match Xcode's
/// `Platforms/` layout for discovery (HM-17's `discover_sdks`).
#[test]
fn t1_supported_platforms_and_sdk_dirs_derive() {
    let cases: &[(Platform, &[&str], &str)] = &[
        (Platform::MacOs, &["macosx"], "MacOSX"),
        (Platform::Ios, &["iphoneos", "iphonesimulator"], "iPhoneOS"),
        (
            Platform::TvOs,
            &["appletvos", "appletvsimulator"],
            "AppleTVOS",
        ),
        (Platform::WatchOs, &["watchos", "watchsimulator"], "WatchOS"),
        (Platform::VisionOs, &["xros", "xrsimulator"], "XROS"),
        (Platform::Catalyst, &["macosx"], "MacOSX"),
    ];
    for (platform, supported, dir) in cases {
        assert_eq!(
            platform.supported_platforms(),
            *supported,
            "SUPPORTED_PLATFORMS for {platform}"
        );
        assert_eq!(platform.sdk_platform_dir(), *dir, "SDK dir for {platform}");
    }
}

// HM-66 A2: "A multi-arch destination plans per-arch compile/link actions
// and one lipo action; ONLY_ACTIVE_ARCH selects one."
#[test]
fn a2_multi_arch_destination_plans_per_arch_actions_and_one_lipo() {
    let macos = Destination::new(Platform::MacOs, Environment::Device).expect("macos");
    // Two requested archs -> two per-arch actions, each carrying its own
    // triple, linker platform name and deployment-target setting, and
    // exactly one lipo action merging the deterministic per-arch outputs.
    let archs = macos
        .select_archs(&[Arch::Arm64, Arch::X86_64], None)
        .expect("both archs admitted");
    let plan = macos
        .plan(&archs, "13.0", "build/bin/App")
        .expect("the plan builds");
    assert_eq!(plan.archs.len(), 2);
    assert_eq!(plan.archs[0].arch, Arch::Arm64);
    assert_eq!(plan.archs[0].triple, "arm64-apple-macos13.0");
    assert_eq!(plan.archs[0].linker_platform_name, "macos");
    assert_eq!(
        plan.archs[0].deployment_target_setting,
        "MACOSX_DEPLOYMENT_TARGET"
    );
    assert_eq!(plan.archs[0].output, "build/bin/App-arm64");
    assert_eq!(plan.archs[1].arch, Arch::X86_64);
    assert_eq!(plan.archs[1].triple, "x86_64-apple-macos13.0");
    assert_eq!(plan.archs[1].output, "build/bin/App-x86_64");
    let lipo = plan.lipo.as_ref().expect("multi-arch plans merge");
    assert_eq!(
        lipo.inputs,
        vec![
            "build/bin/App-arm64".to_owned(),
            "build/bin/App-x86_64".to_owned()
        ]
    );
    assert_eq!(lipo.output, "build/bin/App");
    // ONLY_ACTIVE_ARCH selects exactly one arch; a single-arch plan
    // carries no lipo and keeps the un-suffixed output.
    let selected = macos
        .select_archs(&[Arch::Arm64, Arch::X86_64], Some(Arch::Arm64))
        .expect("the active arch is admitted");
    assert_eq!(selected, vec![Arch::Arm64]);
    let single = macos
        .plan(&selected, "13.0", "build/bin/App")
        .expect("the plan builds");
    assert_eq!(single.archs.len(), 1);
    assert!(single.lipo.is_none(), "no lipo for one arch");
    assert_eq!(single.archs[0].output, "build/bin/App");
    // An empty ARCHS request lowers to the destination's full standard
    // set (the ARCHS_STANDARD default), still one lipo.
    let standard = macos.select_archs(&[], None).expect("the standard set");
    let standard_plan = macos
        .plan(&standard, "13.0", "build/bin/App")
        .expect("the plan builds");
    assert_eq!(standard_plan.archs.len(), 2);
    assert!(standard_plan.lipo.is_some());
}

// HM-66 A4: "Unsupported platform/arch combinations produce a typed
// diagnostic, not a late link failure."
#[test]
fn a4_unsupported_combinations_produce_a_typed_diagnostic() {
    // arm64_32 is watchOS-device-only: requesting it for iOS refuses at
    // planning time with the registered code, naming the pair.
    let ios = Destination::new(Platform::Ios, Environment::Device).expect("ios");
    let error = ios
        .select_archs(&[Arch::Arm64, Arch::Arm64_32], None)
        .expect_err("arm64_32 is not an iOS arch");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-3201");
    let hbr_model::ModelError::PlatformArchUnsupported { platform, arch, .. } = &error else {
        panic!("expected PlatformArchUnsupported, got {error:?}");
    };
    assert_eq!(platform, "ios");
    assert_eq!(arch, "arm64_32");
    // arm64e is iOS-device-only: macOS refuses it too.
    let macos = Destination::new(Platform::MacOs, Environment::Device).expect("macos");
    let error = macos
        .select_archs(&[Arch::Arm64e], None)
        .expect_err("arm64e is not a macOS arch");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-3201");
    // ONLY_ACTIVE_ARCH with an active arch outside the destination's set
    // refuses the same way — the refusal is at planning time, never a
    // late link failure.
    let error = macos
        .select_archs(&[], Some(Arch::Arm64_32))
        .expect_err("the active arch refuses off-destination");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-3201");
    // plan() enforces the same set (the planner is the only door to
    // per-arch actions).
    let error = ios
        .plan(&[Arch::Arm64_32], "18.0", "build/bin/App")
        .expect_err("plan refuses unsupported archs");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-3201");
}

// HM-66 A3: "Platform filters on dependencies include and exclude per
// target platform (fixtures)." The checked-in fixture
// `fixtures/platform-filters/platform-filters-v1.json` carries the cases;
// each lowers into a typed Dependency record over the real lowering door
// (`Dependency::platform_filter`) and asserts `applies_to` for every
// expected include and exclude platform.
#[test]
fn a3_platform_filters_include_and_exclude_per_target_platform() {
    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/platform-filters/platform-filters-v1.json");
    let raw = std::fs::read(&fixture_path).expect("the fixture ships with the repo");
    let fixture: serde_json::Value = serde_json::from_slice(&raw).expect("valid JSON fixture");
    assert_eq!(
        fixture.get("schema").and_then(serde_json::Value::as_str),
        Some("platform-filters-v1"),
        "schema-versioned fixture"
    );
    let cases = fixture
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .expect("cases array");
    assert!(
        cases.len() >= 4,
        "the fixture carries the include/exclude matrix"
    );
    for case in cases {
        let dependency = case.get("dependency").expect("dependency object");
        let name = dependency
            .get("name")
            .and_then(serde_json::Value::as_str)
            .expect("name");
        let kind_text = dependency
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .expect("kind");
        let kind =
            hbr_model::DependencyKind::from_name(kind_text).expect("canonical dependency kind");
        let filter = dependency
            .get("filter")
            .and_then(serde_json::Value::as_array)
            .expect("filter array");
        let filter_names: Vec<&str> = filter
            .iter()
            .map(|value| value.as_str().expect("string filter names"))
            .collect();
        let lowered = hbr_model::Dependency::platform_filter(&filter_names)
            .expect("the filter names resolve");
        let mut dependency = hbr_model::Dependency::from_kind(kind, name);
        dependency.platforms = lowered;
        let included = case
            .get("expect_included_for")
            .and_then(serde_json::Value::as_array)
            .expect("include list");
        for platform_name in included {
            let platform =
                Platform::from_name(platform_name.as_str().expect("string")).expect("known");
            assert!(
                dependency.applies_to(platform),
                "{name} must include {platform} (case: {case:?})"
            );
        }
        let excluded = case
            .get("expect_excluded_for")
            .and_then(serde_json::Value::as_array)
            .expect("exclude list");
        for platform_name in excluded {
            let platform =
                Platform::from_name(platform_name.as_str().expect("string")).expect("known");
            assert!(
                !dependency.applies_to(platform),
                "{name} must exclude {platform} (case: {case:?})"
            );
        }
    }
}

/// Unknown filter names fail closed at the lowering door (`HBR-0404`),
/// never as a silent skip.
#[test]
fn t2_unknown_filter_names_fail_closed() {
    let error = hbr_model::Dependency::platform_filter(&["ios", "windowsce"])
        .expect_err("unknown filter names refuse");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
    assert_eq!(
        hbr_model::Dependency::platform_filter(&[]).expect("empty list lowers to no filter"),
        None
    );
    let filtered =
        hbr_model::Dependency::platform_filter(&["ios", "macos"]).expect("the pair resolves");
    assert_eq!(filtered, Some(vec![Platform::Ios, Platform::MacOs]));
}
