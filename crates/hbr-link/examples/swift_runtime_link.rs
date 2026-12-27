//! HM-55 link-lane demo: the Swift executable link carries the probed
//! toolchain's Swift runtime search path and the SDK's Swift stub search
//! path (both out-of-root, dropped from the action key) plus the System
//! libraries `-lSystem -lobjc`; the toolchain path never enters the key.
//!
//! Run with: `cargo run -p hbr-link --example swift_runtime_link`

use std::path::{Path, PathBuf};

use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest, OutputKind,
    build_ld64_argv, link_key,
};

/// One Swift executable request over a fake SDK/toolchain root.
fn request(toolchain: &str) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/main.o").expect("valid token"),
            digest: "00".repeat(32),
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
        sdk_root: Some(PathBuf::from("/fake/SDKs/MacOSX.sdk")),
        toolchain_root: Some(PathBuf::from(toolchain)),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/main"),
        flags: LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

fn main() {
    let toolchain = "/fake/XcodeDefault.xctoolchain";
    let argv = build_ld64_argv(Path::new("ld"), &request(toolchain)).expect("argv synthesizes");
    println!("executed argv:\n  {}", argv.join(" "));
    let config = |root: &str| LinkKeyConfig {
        root: PathBuf::from(root),
        toolchain_fingerprint: "demo-toolchain".to_owned(),
        sdk_fingerprint: Some("demo-sdk".to_owned()),
        backend: BackendConfig::Ld64,
    };
    let key_a = link_key(&request(toolchain), &config("/fake/repo")).expect("key");
    let key_b = link_key(&request("/other/toolchain"), &config("/fake/repo")).expect("key");
    println!("key with toolchain A: {key_a}");
    println!("key with toolchain B: {key_b}");
    assert_eq!(key_a, key_b, "the toolchain path stays out of the key");
    println!("the toolchain path is dropped from the action key");
}
