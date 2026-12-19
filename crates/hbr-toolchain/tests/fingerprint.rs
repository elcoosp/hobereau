// HM-16 fingerprint contract tests (re-anchored from the archived v1
// §12/HM-06 pins).
//
// Plan pin (milestones/HM-16.md A2): "The toolchain fingerprint is stable
// across probes of an identical fake layout and changes when any tool
// binary digest changes."

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fixtures::FakeDriver;
use hbr_toolchain::{fingerprint, probe};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-fingerprint-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A fake developer-dir layout with distinct tool bytes per seed.
fn fake_developer_dir(label: &str, tool_seed: u8, sdk_seed: u8) -> PathBuf {
    let root = scratch(label);
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(
            bin.join(tool),
            format!("{tool} fake binary seed {tool_seed}"),
        )
        .expect("tool written");
    }
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/include")).expect("sdk is creatable");
    std::fs::write(
        sdk.join("SDKSettings.plist"),
        format!("plist bytes {sdk_seed}"),
    )
    .expect("sdk settings written");
    std::fs::write(
        sdk.join("usr/include/stdio.h"),
        format!("header {sdk_seed}"),
    )
    .expect("sdk header written");
    root
}

fn env_with(developer_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    env
}

#[test]
fn a2_fingerprint_is_stable_across_identical_probes() {
    let root = fake_developer_dir("stable", 1, 1);
    let driver = FakeDriver::new(Vec::new());

    let first =
        fingerprint(&probe(&env_with(&root), &driver).expect("probe")).expect("fingerprints");
    let second =
        fingerprint(&probe(&env_with(&root), &driver).expect("probe")).expect("fingerprints");
    assert_eq!(
        first.toolchain, second.toolchain,
        "identical layouts fingerprint identically"
    );
    assert_eq!(
        first.sdk, second.sdk,
        "identical SDKs fingerprint identically"
    );
    assert_eq!(first.toolchain.len(), 64, "BLAKE3 hex digest");
    assert!(first.sdk.is_some(), "the fake layout carries an SDK");
}

#[test]
fn a2_tool_binary_change_changes_the_fingerprint() {
    let before_root = fake_developer_dir("before", 1, 1);
    let after_root = fake_developer_dir("after", 2, 1); // only tool bytes differ
    let driver = FakeDriver::new(Vec::new());

    let before = fingerprint(&probe(&env_with(&before_root), &driver).expect("probe"))
        .expect("fingerprints");
    let after =
        fingerprint(&probe(&env_with(&after_root), &driver).expect("probe")).expect("fingerprints");
    assert_ne!(
        before.toolchain, after.toolchain,
        "a tool binary digest change changes the toolchain fingerprint"
    );
    assert_eq!(before.sdk, after.sdk, "the SDK is untouched");
}

#[test]
fn a2_sdk_content_change_changes_the_sdk_fingerprint() {
    let before_root = fake_developer_dir("sdk-before", 1, 1);
    let after_root = fake_developer_dir("sdk-after", 1, 2); // only SDK bytes differ
    let driver = FakeDriver::new(Vec::new());

    let before = fingerprint(&probe(&env_with(&before_root), &driver).expect("probe"))
        .expect("fingerprints");
    let after =
        fingerprint(&probe(&env_with(&after_root), &driver).expect("probe")).expect("fingerprints");
    assert_eq!(before.toolchain, after.toolchain, "the tools are untouched");
    assert_ne!(
        before.sdk, after.sdk,
        "an SDK content change changes the SDK fingerprint"
    );
}

#[test]
fn fingerprint_of_layout_without_sdk_reports_none() {
    let root = scratch("no-sdk");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    std::fs::write(bin.join("ld"), b"ld fake binary").expect("ld written");
    let driver = FakeDriver::new(Vec::new());

    let layout = probe(&env_with(&root), &driver).expect("probe resolves");
    assert!(layout.sdk_root.is_none(), "no SDK under the fake layout");
    let digests = fingerprint(&layout).expect("toolchain fingerprint still computes");
    assert!(digests.sdk.is_none(), "absent SDK yields no fingerprint");
    assert_eq!(digests.toolchain.len(), 64);
}
