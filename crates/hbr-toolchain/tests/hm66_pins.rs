//! HM-66 toolchain pins (`milestones/HM-66.md`): `SDKROOT=auto` and the
//! minimum versions from SDK data, over a fake developer dir (T2 — the
//! real probe rides macOS; HM-17's `discover_sdks` seam is re-used).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hbr_toolchain::{ToolchainError, resolve_sdk_auto};

/// Process-local serial: two tests may build their fake developer dirs in
/// the same microsecond, and a shared temp root would bleed one test's
/// fixture into the other's assertions (the pid+serial pattern of
/// `hbr-remote`'s `fresh_dir`).
static FIXTURE_SERIAL: AtomicU64 = AtomicU64::new(0);

/// Builds the fake developer dir: two macOS SDKs (the newest must win)
/// and one iPhoneOS SDK, each carrying a minimal `SDKSettings.json` with
/// a `DefaultDeploymentTarget` map.
fn fake_developer_dir() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "hm66-sdkauto-{}-{}",
        std::process::id(),
        FIXTURE_SERIAL.fetch_add(1, Ordering::Relaxed),
    ));
    let sdk = |platform: &str, name: &str, settings: &str| {
        let dir = root
            .join("Platforms")
            .join(format!("{platform}.platform"))
            .join("Developer/SDKs")
            .join(format!("{name}.sdk"));
        fs::create_dir_all(&dir).expect("fake sdk dir");
        fs::write(dir.join("SDKSettings.json"), settings).expect("fake settings");
    };
    sdk(
        "MacOSX",
        "MacOSX14.0",
        r#"{"CanonicalName":"macosx14.0","Version":"14.0","DefaultDeploymentTarget":{"macosx":"12.0"}}"#,
    );
    sdk(
        "MacOSX",
        "MacOSX15.0",
        r#"{"CanonicalName":"macosx15.0","Version":"15.0","DefaultDeploymentTarget":{"macosx":"13.0","iphoneos":"12.0"}}"#,
    );
    sdk(
        "iPhoneOS",
        "iPhoneOS18.0",
        r#"{"CanonicalName":"iphoneos18.0","Version":"18.0","DefaultDeploymentTarget":{"iphoneos":"12.0"}}"#,
    );
    root
}

/// `SDKROOT=auto` resolves the newest installed SDK of the requested
/// platform directory — macOS picks MacOSX15.0 over MacOSX14.0, and the
/// iPhoneOS request stays inside its own platform.
#[test]
fn t2_sdkroot_auto_resolves_the_newest_sdk_of_the_platform() {
    let developer_dir = fake_developer_dir();
    let macos = resolve_sdk_auto(&developer_dir, "MacOSX").expect("macOS SDK resolves");
    assert_eq!(macos.platform, "MacOSX");
    assert!(
        macos.root.ends_with("MacOSX15.0.sdk"),
        "the newest SDK wins, got {}",
        macos.root.display()
    );
    let ios = resolve_sdk_auto(&developer_dir, "iPhoneOS").expect("iOS SDK resolves");
    assert_eq!(ios.platform, "iPhoneOS");
    assert!(ios.root.ends_with("iPhoneOS18.0.sdk"));

    // A platform with no installed SDK refuses typed (HBR-0314), naming
    // the platform and the developer dir — never a silent fall-through.
    let error = resolve_sdk_auto(&developer_dir, "WatchOS").expect_err("no watchOS SDK");
    let ToolchainError::SdkUnresolved {
        platform,
        developer_dir: searched,
    } = &error
    else {
        panic!("expected SdkUnresolved, got {error:?}");
    };
    assert_eq!(platform, "WatchOS");
    assert_eq!(searched.as_path(), developer_dir.as_path());
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0314");
    assert!(
        !error.diagnostic().remediation().is_empty(),
        "remediation present for HBR-0314"
    );
    cleanup(&developer_dir);
}

/// The minimum versions come from SDK data: `DefaultDeploymentTarget`
/// keyed by the SDK spelling (HM-66 scope). The macOS SDK records the
/// macosx floor; a name the SDK does not record returns `None` (the
/// caller keeps the target's own minimum); a broken-settings SDK fails
/// closed.
#[test]
fn t2_minimum_versions_come_from_sdk_data() {
    let developer_dir = fake_developer_dir();
    let macos = resolve_sdk_auto(&developer_dir, "MacOSX").expect("macOS SDK resolves");
    let floor = macos
        .default_deployment_target("macosx")
        .expect("settings parse");
    assert_eq!(floor.as_deref(), Some("13.0"), "the SDK's recorded floor");
    assert_eq!(
        macos
            .default_deployment_target("appletvos")
            .expect("settings parse"),
        None,
        "a platform the SDK does not record returns None"
    );

    // Fail-closed honesty: an SDK whose settings cannot parse refuses
    // typed instead of reporting a floor it cannot know.
    let broken_dir = developer_dir.join("Platforms/WatchOS.platform/Developer/SDKs");
    fs::create_dir_all(broken_dir.join("WatchOS11.0.sdk")).expect("broken sdk dir");
    fs::write(
        broken_dir.join("WatchOS11.0.sdk/SDKSettings.json"),
        "{broken",
    )
    .expect("junk");
    let watch = resolve_sdk_auto(&developer_dir, "WatchOS").expect("the SDK dir is discovered");
    let error = watch
        .default_deployment_target("watchos")
        .expect_err("broken settings refuse");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0309");
    cleanup(&developer_dir);
}

fn cleanup(root: &Path) {
    let _ = fs::remove_dir_all(root);
}
