//! HM-68 seam test (milestones/HM-68.md), the link half: the extension
//! link policy's canonical elements — the application-extension-safe
//! flag and the kind's entry point — ride the
//! [`LinkRequest.platform_flags`](hbr_link::LinkRequest) channel into the
//! canonical argv position (element 7.5). The policy consult lives in
//! `hbr-bundle` (`crates/hbr-bundle/src/extension.rs`, HM-68 A3); this
//! test proves the extension binary's link request carries it end to end
//! through the real link seam.
//!
// Plan pin (milestones/HM-68.md, Acceptance pins):
// - A3: "Extension binaries link with application-extension-safe flags
//   and entry point per extension kind." (the argv half; the policy
//   consult half lives in `hbr-bundle`'s pins)

#![deny(missing_docs)]

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;
use hbr_link::{LinkFlags, LinkInput, LinkLibrary, LinkRequest, OutputKind, build_ld64_argv};

/// The canonical extension-binary request: one object input, an
/// `-lSystem` reference and the widget extension's output — the
/// `platform_flags` carry the consult's elements (the caller composes
/// them from `hbr_bundle::extension_link_policy`).
fn extension_request(platform: &str, platform_flags: Vec<String>) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/widget.o").expect("token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: Vec::new(),
        sdk_root: Some(PathBuf::from("/fake/sdk")),
        toolchain_root: None,
        platform: platform.to_owned(),
        min_os: "18.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/HelloWidget"),
        flags: LinkFlags::empty(),
        platform_flags,
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

// A3 (the argv half): "Extension binaries link with
// application-extension-safe flags and entry point per extension kind."
/// The `WidgetKit` consult's `-application_extension` element lands in the
/// argv; the `NSExtension` principal-class model adds the `-e
/// _NSExtensionMain` pair — both ride the per-platform policy channel in
/// canonical order.
#[test]
fn a3_extension_flags_ride_the_link_request_to_the_argv() {
    // The hbr-bundle consult spellings (the canonical elements).
    let widget_flags = vec!["-application_extension".to_owned()];
    let intents_flags = ["-application_extension", "-e", "_NSExtensionMain"]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();

    let widget_argv = build_ld64_argv(
        Path::new("/fake/ld"),
        &extension_request("ios", widget_flags),
    )
    .expect("argv");
    let intents_argv = build_ld64_argv(
        Path::new("/fake/ld"),
        &extension_request("ios", intents_flags),
    )
    .expect("argv");

    let position_of = |argv: &[String], element: &str| -> Option<usize> {
        argv.iter().position(|candidate| candidate == element)
    };
    // The policy flags ride after the typed flags and before the inputs
    // (element 7.5 of the canonical order — the output kind, the platform
    // version and the SDK root precede, the object inputs follow).
    let widget_safe =
        position_of(&widget_argv, "-application_extension").expect("the safe flag rides the argv");
    let widget_input =
        position_of(&widget_argv, "build/obj/widget.o").expect("the object input rides");
    assert!(
        widget_safe < widget_input,
        "the safe flag rides at the policy position (7.5)"
    );

    // The entry point rides per kind: the SwiftUI @main model carries no
    // -e element; the principal-class model links -e _NSExtensionMain.
    assert!(
        position_of(&widget_argv, "-e").is_none(),
        "the default _main entry needs no -e element: {widget_argv:?}"
    );
    let intents_safe =
        position_of(&intents_argv, "-application_extension").expect("the safe flag rides the argv");
    let entry_at = position_of(&intents_argv, "-e").expect("the -e pair rides");
    assert_eq!(intents_argv[entry_at + 1], "_NSExtensionMain");
    assert!(entry_at > intents_safe, "the entry follows the safe flag");
}
