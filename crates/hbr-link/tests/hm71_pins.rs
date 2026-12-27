//! HM-71 seam tests (milestones/HM-71.md), the link half: the Catalyst
//! link policy — the `ios-macabi` linker platform (the HM-66 derivation
//! table's linker name) admitted into the per-platform flag policy with
//! the macOS chained-fixups floor, the iOSSupport SDK search paths the
//! macOS SDK carries for Catalyst frameworks/libs, and the canonical
//! argv (golden). The consults ride the real link request; the compile
//! half rides `CompileConfig::triple_for` (the HM-66 table pins
//! `arm64-apple-ios18.0-macabi`).
//!
// Plan pin (milestones/HM-71.md, Acceptance pins):
// - A1: "A Catalyst build uses the macabi triple, the macOS SDK with
//   iOSSupport search paths and the Mac Catalyst linker platform (golden
//   argv)."

#![deny(missing_docs)]

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;
use hbr_link::{
    LinkFlags, LinkInput, LinkLibrary, LinkRequest, OutputKind, build_ld64_argv, key_argv,
    platform_flags,
};

/// The canonical Catalyst link request: one object input, `-lSystem`,
/// the macOS SDK probed and the HM-66 linker platform name.
fn catalyst_request() -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/ios/Hello.o").expect("token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: Vec::new(),
        sdk_root: Some(PathBuf::from("/fake/SDKs/MacOSX15.0.sdk")),
        toolchain_root: None,
        platform: "ios-macabi".to_owned(),
        min_os: "14.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/macos/Hello"),
        flags: LinkFlags::empty(),
        platform_flags: Vec::new(),
        bundle_loader: None,
        sectcreate_plist: None,
        mergeable_libraries: false,
    }
}

// A1 (the linker-platform half): "A Catalyst build uses ... the Mac
// Catalyst linker platform."
/// The `ios-macabi` linker platform (the HM-66 derivation table's linker
/// name) is a known linker platform: the per-platform flag policy
/// admits it with the macOS chained-fixups floor (11.0), so a Catalyst
/// link at 14.0 carries `-fixup_chains` — never the `HBR-0734` refusal
/// the pre-HM-71 table gave it.
#[test]
fn a1_the_catalyst_linker_platform_admits_the_policy() {
    let flags = platform_flags("ios-macabi", "14.0", "arm64").expect("the Catalyst policy");
    assert_eq!(
        flags,
        ["-fixup_chains"],
        "18.0-equivalent Catalyst targets sit at or \
                                           above the macOS 11.0 chained-fixups floor"
    );
    let below = platform_flags("ios-macabi", "10.5", "arm64").expect("the Catalyst policy");
    assert!(
        below.is_empty(),
        "below the macOS floor the flag is absent, never guessed"
    );
}

// A1 (the iOSSupport search-path half): "the macOS SDK with iOSSupport
// search paths".
/// A Catalyst link over the macOS SDK carries the iOSSupport framework
/// and lib search paths as SDK-absolute argv pairs directly after
/// `-syslibroot` — and they stay OUT of the key argv (SDK identity rides
/// the fingerprint, the same contract `-syslibroot` carries).
#[test]
fn a1_the_iossupport_search_paths_ride_the_sdk_and_stay_out_of_the_key() {
    let request = catalyst_request();
    request.validate().expect("valid request");
    let argv = build_ld64_argv(Path::new("/fake/ld"), &request).expect("argv");
    let syslibroot = argv
        .iter()
        .position(|element| element == "-syslibroot")
        .expect("the macOS SDK");
    assert_eq!(
        argv.get(syslibroot + 2..syslibroot + 6)
            .map(|window| window.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec![
            "-F",
            "/fake/SDKs/MacOSX15.0.sdk/System/iOSSupport/System/Library/Frameworks",
            "-L",
            "/fake/SDKs/MacOSX15.0.sdk/System/iOSSupport/usr/lib",
        ]),
        "the iOSSupport pairs follow -syslibroot directly: {:?}",
        &argv[syslibroot - 1..syslibroot + 10.min(argv.len())]
    );
    // The pairs are key-argv drops (named value pairs), like -syslibroot.
    let tokens = key_argv(&argv, &["-syslibroot", "-F", "-L"]);
    assert!(
        !tokens.iter().any(|element| element.contains("iOSSupport")),
        "SDK-absolute paths never enter the keyed preimage: {tokens:?}"
    );
    assert!(
        tokens
            .windows(2)
            .any(|pair| pair == ["-platform_version", "ios-macabi"]),
        "the Mac Catalyst linker platform is the -platform_version name: {tokens:?}"
    );
    // A non-Catalyst request carries no iOSSupport elements.
    let macos = LinkRequest {
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        output: PathBuf::from("build/bin/macos/Hello"),
        ..catalyst_request()
    };
    let argv = build_ld64_argv(Path::new("/fake/ld"), &macos).expect("argv");
    assert!(
        !argv.iter().any(|element| element.contains("iOSSupport")),
        "macOS links search the plain SDK"
    );
}

// A1 (the golden half): "A Catalyst build uses the macabi triple ... and
// the Mac Catalyst linker platform (golden argv)."
/// The committed golden pins the full canonical Catalyst argv — the
/// macabi triple's `-arch`/`-platform_version` shape over the macOS SDK
/// with the iOSSupport search paths — across refactors.
#[test]
fn a1_the_catalyst_argv_matches_the_committed_golden() {
    let request = catalyst_request();
    let argv = build_ld64_argv(Path::new("/fake/ld"), &request).expect("argv");
    let rendered = format!("{}\n", argv.join("\n"));
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/ld64_argv_catalyst_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &rendered).expect("the golden matches");
}
