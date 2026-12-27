//! HM-67 pin tests (milestones/HM-67.md), the link half: the
//! per-platform link policy — the chained-fixups floors, the Frameworks
//! rpath derivations and the `LinkRequest` platform flags the argv
//! carries in canonical position (goldens).
//!
//! Plan pins (milestones/HM-67.md, Acceptance pins):
//! - A1: "An iOS device and an iOS simulator app of the same sources
//!   produce distinct, platform-correct Info.plist DT keys, triples and
//!   linker platform flags (goldens)." (the linker-platform-flags half;
//!   the plist half lives in `hbr-bundle`'s pins)
//! - A3: "tvOS, watchOS and visionOS fixtures build through the fake
//!   driver with correct triples, SDKs and bundle layouts." (the argv
//!   shape each family's linker flags produce)
//! - A2: "R0 holds for device and simulator outputs built from two roots
//!   (T2 fake and T3)." (the argv root-invariance half — the flags derive
//!   from content, never from a path)

#![deny(missing_docs)]

use std::path::{Path, PathBuf};

use hbr_fixtures::golden_check_str;
use hbr_fs::PathToken;
use hbr_link::{LinkFlags, LinkInput, LinkLibrary, LinkRequest, build_ld64_argv, platform_flags};

/// The canonical base request: one object input, the platform's
/// `-lSystem`, an execute output — the policy flags ride on top.
fn request(platform: &str, min_os: &str) -> LinkRequest {
    LinkRequest {
        output_kind: hbr_link::OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/main.o").expect("token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: Vec::new(),
        sdk_root: Some(PathBuf::from("/fake/sdk")),
        toolchain_root: None,
        platform: platform.to_owned(),
        min_os: min_os.to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/HelloApp"),
        flags: LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// A1 (the linker-flags half): "An iOS device and an iOS simulator app of
/// the same sources produce distinct, platform-correct … linker platform
/// flags (goldens)." The device and simulator argvs carry their
/// destination's `-platform_version` name and the policy's chained-fixups
/// flag — golden-pinned, distinct, and the simulator's SDK floor element
/// rides the simulator spelling.
#[test]
fn a1_device_and_simulator_link_argv_is_distinct_and_golden() {
    let device_req = request("ios", "18.0");
    let simulator_req = request("ios-simulator", "18.0");
    let mut device = device_req;
    device.platform_flags = platform_flags("ios", "18.0", "arm64").expect("the iOS device policy");
    let mut simulator = simulator_req;
    simulator.platform_flags =
        platform_flags("ios-simulator", "18.0", "arm64").expect("the iOS simulator policy");
    let device_argv = build_ld64_argv(Path::new("/fake/ld"), &device).expect("argv");
    let simulator_argv = build_ld64_argv(Path::new("/fake/ld"), &simulator).expect("argv");
    assert_ne!(
        device_argv, simulator_argv,
        "distinct linker platform flags"
    );
    // The platform_version name follows the destination.
    let find = |argv: &[String], flag: &str| -> String {
        let at = argv
            .iter()
            .position(|element| element == flag)
            .expect("flag present");
        argv[at + 1..at + 4].join(" ")
    };
    let device_platform = find(&device_argv, "-platform_version");
    let simulator_platform = find(&simulator_argv, "-platform_version");
    assert_eq!(device_platform, "ios 18.0 18.0");
    assert_eq!(simulator_platform, "ios-simulator 18.0 18.0");
    // Both carry the chained-fixups flag (18.0 is above every floor).
    assert!(device_argv.contains(&"-fixup_chains".to_owned()));
    assert!(simulator_argv.contains(&"-fixup_chains".to_owned()));
    // The goldens pin both canonical argvs.
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm67_ios_device_argv_v1.txt");
    golden_check_str(&golden, &format!("{}\n", device_argv.join("\n")))
        .expect("the device argv matches the golden");
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens/hm67_ios_simulator_argv_v1.txt");
    golden_check_str(&golden, &format!("{}\n", simulator_argv.join("\n")))
        .expect("the simulator argv matches the golden");
}

/// The chained-fixups floors (HM-67 scope: "per-platform link flags,
/// chained-fixups floors"): `-fixup_chains` applies at-or-above the
/// platform's floor (macos 11.0, ios/tvos 14.0, watchos 7.0, xros from
/// the first release) and for `arm64e` regardless of the deployment
/// target; below the floor the flag is absent.
#[test]
fn chained_fixups_follow_the_platform_floors() {
    let floor_cases = [
        ("macos", "10.15", false),
        ("macos", "11.0", true),
        ("ios", "13.7", false),
        ("ios", "14.0", true),
        ("tvos", "13.0", false),
        ("tvos", "14.0", true),
        ("watchos", "6.0", false),
        ("watchos", "7.0", true),
        ("xros", "1.0", true),
        ("xros-simulator", "1.0", true),
    ];
    for (platform, min_os, expected) in floor_cases {
        let flags = platform_flags(platform, min_os, "arm64").expect("policy");
        assert_eq!(
            flags.contains(&"-fixup_chains".to_owned()),
            expected,
            "{platform} at {min_os}"
        );
    }
    let flags = platform_flags("ios", "13.7", "arm64e").expect("policy");
    assert!(
        flags.contains(&"-fixup_chains".to_owned()),
        "arm64e requires chained fixups at any deployment target"
    );
    // An unparsable deployment target fails closed — never a silent skip.
    let error = platform_flags("ios", "fourteen", "arm64").expect_err("typed refusal");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0734");
}

/// The Frameworks rpath derivation (HM-67 scope: "Frameworks rpaths"):
/// the flat iOS-family app installs frameworks at `Name.app/Frameworks/`
/// so its executable resolves `@executable_path/Frameworks`; the macOS
/// Contents tree resolves `@executable_path/../Frameworks`; other
/// product shapes carry no app-framework rpath.
#[test]
fn frameworks_rpaths_follow_the_layout() {
    assert_eq!(
        hbr_link::app_frameworks_rpath("ios"),
        Some("@executable_path/Frameworks"),
        "flat: the executable sits at the bundle root"
    );
    assert_eq!(
        hbr_link::app_frameworks_rpath("ios-simulator"),
        Some("@executable_path/Frameworks")
    );
    assert_eq!(
        hbr_link::app_frameworks_rpath("watchos"),
        Some("@executable_path/Frameworks")
    );
    assert_eq!(
        hbr_link::app_frameworks_rpath("macos"),
        Some("@executable_path/../Frameworks"),
        "Contents tree: the executable sits in Contents/MacOS"
    );
    assert_eq!(
        hbr_link::app_frameworks_rpath("xros"),
        Some("@executable_path/Frameworks")
    );
}

/// A3 (the argv-shape half): "tvOS, watchOS and visionOS fixtures build
/// through the fake driver with correct triples, SDKs and bundle
/// layouts." Each family's linker request carries its
/// `-platform_version` spelling and its chained-fixups decision — the
/// layout bundle half lives in the compile crate's pins.
#[test]
fn a3_tvos_watchos_visionos_requests_carry_their_platform_policy() {
    let cases = [
        ("tvos", "tvos 18.0 18.0", true),
        ("tvos-simulator", "tvos-simulator 18.0 18.0", true),
        ("watchos", "watchos 10.0 10.0", true),
        ("watchos-simulator", "watchos-simulator 10.0 10.0", true),
        ("xros", "xros 1.0 1.0", true),
        ("xros-simulator", "xros-simulator 1.0 1.0", true),
    ];
    for (platform, platform_version, fixups) in cases {
        let mut req = request(platform, "18.0");
        if platform.starts_with("watchos") {
            req.min_os = "10.0".to_owned();
        } else if platform.starts_with("xros") {
            req.min_os = "1.0".to_owned();
        }
        req.platform_flags = platform_flags(platform, &req.min_os, "arm64").expect("policy");
        let argv = build_ld64_argv(Path::new("/fake/ld"), &req).expect("argv");
        let at = argv
            .iter()
            .position(|element| element == "-platform_version")
            .expect("platform_version present");
        assert_eq!(
            argv[at + 1..at + 4].join(" "),
            platform_version,
            "{platform} spells its own -platform_version"
        );
        assert_eq!(
            argv.contains(&"-fixup_chains".to_owned()),
            fixups,
            "{platform} chained-fixups decision"
        );
    }
}

/// The policy refusal pin: every unknown platform name refuses typed
/// (`HBR-0734`) — never a macOS-shaped guess, never a silent skip. The
/// Mac Catalyst row was deferred to HM-71, which admitted it (the
/// Catalyst pins live in `hm71_pins.rs`); the refusal contract keeps
/// holding for genuinely unowned names.
#[test]
fn the_policy_refuses_unowned_platforms_typed() {
    // HM-71's row is owned now: the Catalyst policy resolves with the
    // macOS chained-fixups floor.
    assert_eq!(
        platform_flags("ios-macabi", "13.0", "arm64").expect("the HM-71 row"),
        ["-fixup_chains"]
    );
    let error = platform_flags("haiku", "1.0", "arm64").expect_err("unknown refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0734");
}

/// A2 (the argv root-invariance half): "R0 holds for device and
/// simulator outputs built from two roots" — the policy flags are
/// content-derived (platform, `min_os`, arch), so two roots' requests
/// carry identical argvs and the same key preimage.
#[test]
fn a2_policy_flags_are_root_invariant() {
    let argv_at = |root: &str| {
        let mut req = request("ios", "18.0");
        req.output = PathBuf::from(root).join("build/bin/HelloApp");
        req.platform_flags = platform_flags("ios", "18.0", "arm64").expect("policy");
        build_ld64_argv(Path::new("/fake/ld"), &req).expect("argv")
    };
    let first = argv_at("root-one");
    let second = argv_at("root-two");
    assert_ne!(first, second, "the output path differs across roots");
    // Everything except the -o value pair is identical: the flags derive
    // from content.
    let strip_output = |argv: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        let mut skip = false;
        for (index, element) in argv.iter().enumerate() {
            if skip {
                skip = false;
                continue;
            }
            if index == 1 {
                skip = true;
                continue;
            }
            out.push(element.clone());
        }
        out
    };
    assert_eq!(
        strip_output(&first),
        strip_output(&second),
        "the policy argv is root-invariant (R0)"
    );
    let request = request("ios", "18.0");
    request.validate().expect("the request validates");
}
