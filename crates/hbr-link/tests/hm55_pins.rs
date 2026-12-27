//! HM-55 pin tests (milestones/HM-55.md), the link lane: the executable
//! link of a Swift target needs the Swift runtime search paths and the
//! System libraries — the real swift-nio corpus run failed the link of
//! `NIOTCPEchoClient` with undefined `_strerror`/`_strcmp`-class symbols
//! because the request carried neither.
//!
//! Plan pin quoted verbatim where it applies:
//! - A4: "Corpus gate: at least three pinned real projects build and pass
//!   R0 on macOS CI (T3)." (the T3 real run is recorded in the milestone
//!   Progress log; these are the T1 argv/key halves.)

#![deny(missing_docs)]

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest, OutputKind,
    build_ld64_argv, link_key,
};

/// The canonical base request for the Swift link lane: one object, an
/// execute output, a probed SDK and toolchain root.
fn request(toolchain_root: Option<&str>) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/main.o").expect("token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![
            LinkLibrary::Dylib {
                name: "System".to_owned(),
            },
            LinkLibrary::Dylib {
                name: "objc".to_owned(),
            },
        ],
        search_paths: Vec::new(),
        sdk_root: Some(PathBuf::from("/fake/sdk")),
        toolchain_root: toolchain_root.map(PathBuf::from),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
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

fn key_config(root: &Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "hm55-link-toolchain".to_owned(),
        sdk_fingerprint: Some("hm55-link-sdk".to_owned()),
        backend: BackendConfig::Ld64,
    }
}

/// The real swift-nio link failed with undefined `_strerror`/`_strcmp`
/// symbols: the request carried no Swift runtime search path and no
/// System libraries. The argv must now carry the toolchain's Swift
/// runtime directory, the SDK's Swift stub directory and `-lSystem` /
/// `-lobjc`.
#[test]
fn link_argv_carries_the_swift_runtime_search_paths_and_system_libraries() {
    let req = request(Some("/fake/toolchain"));
    let argv = build_ld64_argv(Path::new("ld"), &req).expect("argv");
    let pairs: Vec<(&str, &str)> = argv
        .windows(2)
        .map(|pair| (pair[0].as_str(), pair[1].as_str()))
        .collect();
    assert!(
        pairs.contains(&("-L", "/fake/toolchain/usr/lib/swift/macosx")),
        "the toolchain Swift runtime search path rides the argv: {argv:?}"
    );
    assert!(
        pairs.contains(&("-L", "/fake/sdk/usr/lib/swift")),
        "the SDK Swift stub search path rides the argv: {argv:?}"
    );
    assert!(argv.contains(&"-lSystem".to_owned()), "{argv:?}");
    assert!(argv.contains(&"-lobjc".to_owned()), "{argv:?}");
}

/// Toolchain paths never enter the action key (§5.2): the Swift runtime
/// `-L` pairs are dropped from the key argv — toolchain identity rides
/// the key's `toolchain_fingerprint`. Two requests differing only in the
/// toolchain root produce the same key.
#[test]
fn toolchain_runtime_paths_stay_out_of_the_link_key() {
    let root = Path::new("/fake/repo");
    let with_toolchain = link_key(&request(Some("/fake/toolchain")), &key_config(root))
        .expect("the key builds");
    let other_toolchain = link_key(&request(Some("/other/toolchain")), &key_config(root))
        .expect("the key builds");
    let without_toolchain =
        link_key(&request(None), &key_config(root)).expect("the key builds");
    assert_eq!(
        with_toolchain, other_toolchain,
        "the toolchain path must not enter the action key"
    );
    assert_eq!(
        with_toolchain, without_toolchain,
        "an absent toolchain root produces the same key"
    );
}
