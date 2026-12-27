//! HM-70 seam tests (milestones/HM-70.md), the link half: the
//! product-type consults' canonical argv elements ride the real link
//! request — the loadable-bundle shape (`MH_BUNDLE`, `-bundle_loader`)
//! and the command-line tool's Info.plist section (`-sectcreate`). The
//! policy consults live in `hbr-bundle`
//! (`crates/hbr-bundle/src/product.rs`, HM-70 A2/A4); these tests prove
//! the consults' elements land in the canonical argv and the key
//! preimage end to end through the real link seam.
//!
// Plan pin (milestones/HM-70.md, Acceptance pins):
// - A2: "Loadable bundles link with MH_BUNDLE and -bundle_loader when a
//   host is declared." (the argv half; the consult half lives in
//   `hbr-bundle`'s pins)
// - A4: "Command-line tools embed an Info.plist section only when
//   requested." (the argv half; the consult half lives in `hbr-bundle`'s
//   pins)

#![deny(missing_docs)]

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;
use hbr_link::BackendConfig;
use hbr_link::{
    LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest, OutputKind, build_ld64_argv,
    key_argv, link_key,
};

/// One object input plus an `-lSystem` reference — the smallest real
/// request shape.
fn request(
    output_kind: OutputKind,
    bundle_loader: Option<PathBuf>,
    plist: Option<PathBuf>,
) -> LinkRequest {
    LinkRequest {
        output_kind,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/plug.o").expect("token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: Vec::new(),
        sdk_root: Some(PathBuf::from("/fake/sdk")),
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/PlugIn.bundle/Contents/MacOS/PlugIn"),
        flags: LinkFlags::empty(),
        platform_flags: Vec::new(),
        bundle_loader,
        sectcreate_plist: plist,
        mergeable_libraries: false,
    }
}

// A2 (the argv half): "Loadable bundles link with MH_BUNDLE and
// -bundle_loader when a host is declared."
/// A loadable-bundle request links with the `-bundle` output-kind flag
/// (ld64's `MH_BUNDLE` producer); the declared host rides
/// `-bundle_loader <path>` directly after it — the canonical element
/// pair — and a request with no declared host carries no
/// `-bundle_loader` at all.
#[test]
fn a2_bundle_requests_link_with_bundle_loader_when_a_host_is_declared() {
    let with_host = request(
        OutputKind::Bundle,
        Some(PathBuf::from("build/bin/Host.app/Contents/MacOS/Host")),
        None,
    );
    with_host.validate().expect("valid request");
    let argv = build_ld64_argv(Path::new("/fake/ld"), &with_host).expect("argv");
    let bundle = argv
        .iter()
        .position(|element| element == "-bundle")
        .expect("the MH_BUNDLE output-kind flag");
    assert_eq!(
        argv.get(bundle + 1..=bundle + 2)
            .map(|pair| pair.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec![
            "-bundle_loader",
            "build/bin/Host.app/Contents/MacOS/Host"
        ]),
        "the loader pair follows the -bundle flag directly: {:?}",
        &argv[bundle - 1..=bundle + 2]
    );
    let without_host = request(OutputKind::Bundle, None, None);
    let argv = build_ld64_argv(Path::new("/fake/ld"), &without_host).expect("argv");
    assert!(
        !argv.iter().any(|element| element == "-bundle_loader"),
        "no declared host, no loader element"
    );
    assert!(argv.contains(&"-bundle".to_owned()));
}

// A2 (the key half): the loader path is repo-relative and key-affecting.
/// Two requests differing only in the declared host produce different
/// link keys (the loader rides the tokenized argv, so the pair is part
/// of the preimage), and the pair survives `key_argv` (only the
/// `-syslibroot` pair drops).
#[test]
fn a2_the_declared_host_is_part_of_the_link_key() {
    let root = PathBuf::from("/worktree");
    let config = |backend: BackendConfig| LinkKeyConfig {
        root: root.clone(),
        toolchain_fingerprint: "toolchain".to_owned(),
        sdk_fingerprint: Some("sdk".to_owned()),
        backend,
    };
    let host_a = request(
        OutputKind::Bundle,
        Some(PathBuf::from("build/bin/HostA")),
        None,
    );
    let host_b = request(
        OutputKind::Bundle,
        Some(PathBuf::from("build/bin/HostB")),
        None,
    );
    let key_a = link_key(&host_a, &config(BackendConfig::Ld64)).expect("key");
    let key_b = link_key(&host_b, &config(BackendConfig::Ld64)).expect("key");
    assert_ne!(key_a, key_b, "the declared host is key-affecting");
    let argv = build_ld64_argv(Path::new("ld"), &host_a).expect("argv");
    let tokens = key_argv(&argv, &["-syslibroot"]);
    assert!(
        tokens
            .windows(2)
            .any(|pair| pair == ["-bundle_loader", "build/bin/HostA"]),
        "the loader pair stays in the key argv: {tokens:?}"
    );
}

// A4 (the argv half): "Command-line tools embed an Info.plist section
// only when requested."
/// A request with a requested plist carries the canonical
/// `-sectcreate __TEXT __info_plist <path>` triplet; an unrequested one
/// carries no `-sectcreate` at all — the section never appears by
/// default.
#[test]
fn a4_the_plist_section_is_embedded_only_when_requested() {
    let requested = request(
        OutputKind::Execute,
        None,
        Some(PathBuf::from("build/obj/tool_Info.plist")),
    );
    requested.validate().expect("valid request");
    let argv = build_ld64_argv(Path::new("/fake/ld"), &requested).expect("argv");
    let sect = argv
        .iter()
        .position(|element| element == "-sectcreate")
        .expect("the requested section embed");
    assert_eq!(
        argv.get(sect..sect + 4)
            .map(|triplet| triplet.iter().map(String::as_str).collect::<Vec<_>>()),
        Some(vec![
            "-sectcreate",
            "__TEXT",
            "__info_plist",
            "build/obj/tool_Info.plist"
        ]),
        "the canonical -sectcreate triplet, repo-relative"
    );
    let unrequested = request(OutputKind::Execute, None, None);
    let argv = build_ld64_argv(Path::new("/fake/ld"), &unrequested).expect("argv");
    assert!(
        !argv.iter().any(|element| element == "-sectcreate"),
        "unrequested: no section embed"
    );
}

// A4 (the key half): the requested plist is key-affecting.
/// Two requests differing only in the requested plist produce different
/// link keys.
#[test]
fn a4_the_requested_plist_is_part_of_the_link_key() {
    let root = PathBuf::from("/worktree");
    let config = LinkKeyConfig {
        root,
        toolchain_fingerprint: "toolchain".to_owned(),
        sdk_fingerprint: Some("sdk".to_owned()),
        backend: BackendConfig::Ld64,
    };
    let with_plist = request(
        OutputKind::Execute,
        None,
        Some(PathBuf::from("build/obj/tool_Info.plist")),
    );
    let without = request(OutputKind::Execute, None, None);
    assert_ne!(
        link_key(&with_plist, &config).expect("key"),
        link_key(&without, &config).expect("key"),
        "the requested section is key-affecting"
    );
}
