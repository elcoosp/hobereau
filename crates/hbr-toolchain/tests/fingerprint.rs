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

// --- the identity stamp (the 24-module corpus's per-command walk) --------

/// A fake developer-dir layout carrying all three identity files an Xcode
/// install rewrites, under both trees the stamp reads.
fn stamped_layout(label: &str, sdk_body: &str) -> PathBuf {
    let root = scratch(label);
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    std::fs::write(bin.join("ld"), b"ld fake binary").expect("ld written");
    let toolchain_plist = root.join("Toolchains/XcodeDefault.xctoolchain/Info.plist");
    std::fs::write(&toolchain_plist, b"toolchain identity v1").expect("Info.plist written");
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk");
    std::fs::create_dir_all(&sdk).expect("sdk is creatable");
    std::fs::write(sdk.join("SDKSettings.plist"), sdk_body).expect("SDKSettings.plist written");
    std::fs::write(sdk.join("version.plist"), b"sdk version v1").expect("version.plist written");
    root
}

// HM-16 A2, quoted verbatim: "The toolchain fingerprint is stable across
// probes of an identical fake layout and changes when any tool binary
// digest changes."
//
// The stamp is the cache key the warm probe rides: it is stable across
// probes of an identical layout (the same install answers the same stamp),
// so a matching stamp can reuse the previous tree fingerprint instead of
// re-walking tens of thousands of SDK files per command.
#[test]
fn a2_the_layout_stamp_is_stable_across_identical_probes() {
    let driver = FakeDriver::new(Vec::new());
    let root = stamped_layout("stamp-stable", "plist bytes 1");

    let first = hbr_toolchain::layout_stamp(&probe(&env_with(&root), &driver).expect("probe"));
    let second = hbr_toolchain::layout_stamp(&probe(&env_with(&root), &driver).expect("probe"));
    assert_eq!(first, second, "an identical layout answers the same stamp");
    assert_eq!(first.len(), 64, "the stamp is a BLAKE3 hex digest");

    // A different install (different identity content) answers a
    // different stamp.
    let other = stamped_layout("stamp-other", "plist bytes 2");
    let other_stamp =
        hbr_toolchain::layout_stamp(&probe(&env_with(&other), &driver).expect("probe"));
    assert_ne!(
        first, other_stamp,
        "a different install is a different stamp"
    );
}

// HM-16 A2, quoted verbatim: "The toolchain fingerprint is stable across
// probes of an identical fake layout and changes when any tool binary
// digest changes."
//
// The identity files are CONTENT-hashed, not stat-ed: a rewritten version
// file busts the stamp even when its size and mtime did not move (the
// stat-only stamp an earlier draft trusted would have answered the old
// install's fingerprint forever).
#[test]
fn a2_a_rewritten_identity_file_busts_the_stamp_even_when_its_stat_does_not_move() {
    let driver = FakeDriver::new(Vec::new());
    let root = stamped_layout("stamp-content", "plist bytes 1");
    let before = hbr_toolchain::layout_stamp(&probe(&env_with(&root), &driver).expect("probe"));

    // Rewrite the SDK's identity content to a SAME-LENGTH body and restore
    // the file's mtime, so its stat signature is byte-for-byte the old one.
    let plist =
        root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk/SDKSettings.plist");
    let meta = std::fs::metadata(&plist).expect("plist metadata");
    let mtime = meta.modified().expect("plist mtime");
    std::fs::write(&plist, "plist bytes 9").expect("plist rewritten");
    let times = std::fs::FileTimes::new().set_modified(mtime);
    let _ = std::fs::File::open(&plist).and_then(|f| f.set_times(times));

    let after = hbr_toolchain::layout_stamp(&probe(&env_with(&root), &driver).expect("probe"));
    assert_ne!(
        before, after,
        "a same-stat content rewrite still busts the stamp"
    );
}
