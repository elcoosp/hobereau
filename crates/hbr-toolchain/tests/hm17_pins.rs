// HM-17 acceptance pins (milestones/HM-17.md), each quoted verbatim in a
// comment above the test that encodes it (ARCHITECTURE testing-tiers
// convention).
//
// HM-17 replaces the archived v1 doctor (docs/archive/ARCHITECTURE-v1.md
// §12 HM-06, four checks) with the v2 SDK model + doctor: the SDKSettings
// model (`CanonicalName`, `Version`, `ProductBuildVersion`,
// `SupportedTargets`, `DefaultDeploymentTarget`, `DefaultProperties`),
// discovery under `Platforms/*.platform/Developer/SDKs`, the cheap
// SDKSettings-based fingerprint (deep as opt-in), and the v2 check list
// (Xcode present, license accepted, first-launch components, SDK present,
// command line tools, disk space, cache dir writable, APFS reflink,
// peregrine presence and version).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, fake_sdk, fake_toolchain};
use hbr_fs::{VolumeCache, VolumeCaps};
use hbr_toolchain::doctor::{DoctorContext, DoctorReport, MIN_FREE_BYTES};
use hbr_toolchain::sdk::{SdkFingerprintDepth, discover_sdks, sdk_fingerprint};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-hm17-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A valid SDKSettings.json payload (the five modeled fields).
pub(crate) fn sdk_settings_json(canonical: &str, version: &str, build: &str) -> String {
    format!(
        r#"{{"CanonicalName":"{canonical}","Version":"{version}","ProductBuildVersion":"{build}","SupportedTargets":{{"macosx":{{"TargetArchitecture":"arm64","TargetPlatform":"macosx"}}}},"DefaultDeploymentTarget":{{"macosx":"13.0"}},"DefaultProperties":{{"PLATFORM_NAME":"macosx","AD_HOC_CODE_SIGNING_ALLOWED":"YES"}}}}"#
    )
}

/// A fake developer dir with tools, a full-Xcode marker
/// (`usr/bin/xcodebuild` — `DEVELOPER_DIR` points at `Contents/Developer`)
/// and one parsed macOS SDK.
fn full_xcode_layout(label: &str) -> PathBuf {
    let root = scratch(label);
    let fake = fake_toolchain(&root, b"fake tool bytes").expect("fake layout");
    std::fs::create_dir_all(root.join("usr/bin")).expect("developer usr/bin");
    std::fs::write(root.join("usr/bin/xcodebuild"), b"xcodebuild fake binary")
        .expect("xcodebuild marker written");
    fake_sdk(
        &fake.developer_dir,
        "MacOSX.platform",
        "MacOSX15.0.sdk",
        &sdk_settings_json("macosx15.0", "15.0", "24A335"),
    )
    .expect("fake sdk written");
    fake.developer_dir
}

fn env_with(developer_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_owned(),
        developer_dir.display().to_string(),
    );
    env
}

/// The scripted doctor driver: license + first-launch accepted, peregrine
/// present, Metal toolchain present, the security CLI present, and the
/// HM-127 `xcode_version` probe reading a validated-range version line.
/// Zero real processes: everything rides the `FakeDriver`.
fn doctor_driver() -> FakeDriver {
    FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-checkFirstLaunchStatus"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["metal", "--version"],
            ToolResponse::plain(0, b"metal toolchain 26.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["security", "--version"],
            ToolResponse::plain(0, b"security 5.9\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["xcodebuild", "-version"],
            ToolResponse::plain(0, b"Xcode 26.2\nBuild version 20C75\n".to_vec(), Vec::new()),
        ),
    ])
}

/// A deterministic reflink probe: the committed golden and the assertions
/// must not depend on the host filesystem.
fn fixed_reflink_cache(reflink: bool) -> VolumeCache {
    VolumeCache::custom(std::sync::Arc::new(move |_dev, _dir| VolumeCaps {
        reflink,
        case_sensitive: true,
    }))
}

/// The doctor context with known disk space and the fixed reflink probe.
fn context<'a>(
    env: &'a BTreeMap<String, String>,
    driver: &'a dyn ToolDriver,
    tmp: &'a Path,
    volumes: &'a VolumeCache,
) -> DoctorContext<'a> {
    let mut context = DoctorContext::minimal(env, driver, tmp);
    context.free_bytes = Some(MIN_FREE_BYTES + 1024);
    context.volumes = Some(volumes);
    context
}

// HM-17 A1: "doctor emits per-check ok|warn|fail with HBR codes and
// remediation; a missing SDK yields fail, not panic."
#[test]
fn a1_doctor_emits_per_check_verdicts_and_a_missing_sdk_fails_without_panicking() {
    // Tools present, an installed platform layer, but no SDKs directory
    // under it — the split the A1 pin names (platform installed, SDK
    // missing). No peregrine script: the unmatched `pgr --version` records
    // the presence failure.
    let root = scratch("a1-no-sdk");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), format!("{tool} fake binary")).expect("tool written");
    }
    std::fs::create_dir_all(root.join("Platforms/MacOSX.platform")).expect("platform layer");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-checkFirstLaunchStatus"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]);

    let tmp = scratch("a1-tmp");
    let volumes = fixed_reflink_cache(false);
    let env = env_with(&root);
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.free_bytes = None; // unknown → warn, never a failure
    context.volumes = Some(&volumes);
    let report = DoctorReport::run(&context);

    let names: Vec<&str> = report.checks().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "xcode",
            "license",
            "first_launch",
            "sdk",
            "clt",
            "disk_space",
            "cache_dir",
            "reflink",
            "peregrine",
            "metal",
            "secrets",
            "linux_sdk",
            "xcode_version",
        ],
        "the HM-17 check list (plus HM-76's `metal` and HM-79's `secrets`), in fixed order"
    );

    let by_name = |name: &str| {
        report
            .checks()
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("check {name} exists"))
    };

    let sdk = by_name("sdk");
    assert_eq!(sdk.status.name(), "fail", "a missing SDK yields fail");
    let diagnostic = sdk
        .diagnostic
        .as_ref()
        .expect("a failed check carries its diagnostic");
    assert_eq!(diagnostic.code(), Code::new(307), "missing SDK is HBR-0307");
    assert!(
        !diagnostic.remediation().is_empty(),
        "a failed check carries remediation"
    );
    assert!(!report.is_healthy(), "a failed check fails the report");

    let peregrine = by_name("peregrine");
    assert_eq!(
        peregrine.status.name(),
        "warn",
        "an absent peregrine is a warn (ld64 fallback), not a failure"
    );
    let disk = by_name("disk_space");
    assert_eq!(
        disk.status.name(),
        "warn",
        "an unknown disk space is a warn"
    );

    let clt = by_name("clt");
    assert_eq!(clt.status.name(), "ok", "present tools are ok");
    let first_launch = by_name("first_launch");
    assert_eq!(
        first_launch.status.name(),
        "ok",
        "installed platform components are ok"
    );

    // The warn path carries an HBR code + remediation where the check has a
    // registered condition (A1: codes and remediation, not just ok|warn|fail).
    let cache_dir = by_name("cache_dir");
    assert_eq!(
        cache_dir.status.name(),
        "ok",
        "a fresh cache dir is writable"
    );
}

// HM-17 A1 (fail path for the license gate): the scripted
// `xcodebuild -checkFirstLaunchStatus` exits non-zero → the license check
// fails with its registered code, the report stays panic-free.
#[test]
fn a1_license_rejection_fails_its_check_with_a_registered_code() {
    let root = full_xcode_layout("a1-license");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-checkFirstLaunchStatus"],
            ToolResponse::plain(
                69,
                Vec::new(),
                b"xcodebuild: error: license has not been accepted\n".to_vec(),
            ),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["metal", "--version"],
            ToolResponse::plain(0, b"metal toolchain 26.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["security", "--version"],
            ToolResponse::plain(0, b"security 5.9\n".to_vec(), Vec::new()),
        ),
    ]);
    let tmp = scratch("a1-license-tmp");
    let volumes = fixed_reflink_cache(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));

    let license = report
        .checks()
        .iter()
        .find(|c| c.name == "license")
        .expect("license check exists");
    assert_eq!(license.status.name(), "fail", "a rejected license fails");
    let diagnostic = license.diagnostic.as_ref().expect("license diagnostic");
    assert_eq!(
        diagnostic.code(),
        Code::new(310),
        "the license gate is HBR-0310"
    );
    assert!(
        !diagnostic.remediation().is_empty(),
        "remediation names the fix"
    );
}

// HM-17 A1 (unreadable settings path): an SDK dir whose SDKSettings cannot
// be parsed fails its check with HBR-0309 — never a panic.
#[test]
fn a1_unparsable_sdk_settings_fail_with_the_registered_code() {
    let root = scratch("a1-bad-settings");
    let fake = fake_toolchain(&root, b"fake tool bytes").expect("fake layout");
    std::fs::write(
        root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX15.0.sdk/SDKSettings.json"),
        b"{not json at all",
    )
    .expect("broken settings written");
    let driver = doctor_driver();
    let tmp = scratch("a1-bad-tmp");
    let volumes = fixed_reflink_cache(false);
    let report = DoctorReport::run(&context(
        &env_with(&fake.developer_dir),
        &driver,
        &tmp,
        &volumes,
    ));

    let sdk = report
        .checks()
        .iter()
        .find(|c| c.name == "sdk")
        .expect("sdk check exists");
    assert_eq!(
        sdk.status.name(),
        "fail",
        "unparsable settings fail the sdk check"
    );
    assert_eq!(
        sdk.diagnostic.as_ref().expect("diagnostic").code(),
        Code::new(309),
        "invalid SDK settings are HBR-0309"
    );
}

// HM-17 A2: "The SDK fingerprint ignores mtimes and install path."
#[test]
fn a2_sdk_fingerprint_ignores_mtimes_and_install_path() {
    let sdk_json = sdk_settings_json("macosx15.0", "15.0", "24A335");

    let first = scratch("a2-first");
    let sdk_a = fake_sdk(&first, "MacOSX.platform", "MacOSX15.0.sdk", &sdk_json).expect("sdk a");
    // Deep mode hashes content: the racy stat window is settled at record
    // time, so the first hash must observe the files more than the window
    // after their last write (HM-15 handoff gotcha).
    std::thread::sleep(std::time::Duration::from_millis(1100));

    // The same SDK bytes at a different install path with fresh (later)
    // mtimes — a rewrite updates every mtime without changing content.
    let second = scratch("a2-second");
    let sdk_b = fake_sdk(&second, "MacOSX.platform", "MacOSX15.0.sdk", &sdk_json).expect("sdk b");

    let settings_a = hbr_toolchain::sdk::Sdk::open("MacOSX.platform", &sdk_a);
    let settings_b = hbr_toolchain::sdk::Sdk::open("MacOSX.platform", &sdk_b);

    let shallow_a = sdk_fingerprint(&settings_a, SdkFingerprintDepth::Settings).expect("shallow a");
    let shallow_b = sdk_fingerprint(&settings_b, SdkFingerprintDepth::Settings).expect("shallow b");
    assert_eq!(
        shallow_a, shallow_b,
        "A2: the settings fingerprint ignores mtimes and install path"
    );

    let deep_a = sdk_fingerprint(&settings_a, SdkFingerprintDepth::Deep).expect("deep a");
    let deep_b = sdk_fingerprint(&settings_b, SdkFingerprintDepth::Deep).expect("deep b");
    assert_eq!(
        deep_a, deep_b,
        "A2: the deep fingerprint also ignores mtimes and install path"
    );
    assert_ne!(
        shallow_a, deep_a,
        "the shallow and deep fingerprints are distinct digests"
    );

    // A version change changes the fingerprint (it fingerprints the SDK
    // model, not the install).
    let other = scratch("a2-other");
    let sdk_c = fake_sdk(
        &other,
        "MacOSX.platform",
        "MacOSX15.0.sdk",
        &sdk_settings_json("macosx15.0", "15.1", "24B000"),
    )
    .expect("sdk c");
    let settings_c = hbr_toolchain::sdk::Sdk::open("MacOSX.platform", &sdk_c);
    let shallow_c = sdk_fingerprint(&settings_c, SdkFingerprintDepth::Settings).expect("shallow c");
    assert_ne!(
        shallow_a, shallow_c,
        "A2: a settings change changes the fingerprint"
    );

    // Discovery reports the platform the SDK lives under.
    let sdks = discover_sdks(&first);
    assert_eq!(sdks.len(), 1, "one SDK discovered");
    assert_eq!(sdks[0].platform, "MacOSX", "the platform is recorded");
}

// HM-17 A3: "doctor --json output matches a schema-versioned golden."
#[test]
fn a3_doctor_json_matches_the_schema_versioned_golden() {
    let root = full_xcode_layout("a3-golden");
    let driver = doctor_driver();
    let tmp = scratch("a3-tmp");
    let volumes = fixed_reflink_cache(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));

    let json = report.render_json();
    assert!(
        json.contains("\"schema\": \"hbr-doctor-report/v1\""),
        "the render carries its schema version: {json}"
    );

    // Normalize the scratch root so the committed golden is stable across
    // checkout roots and runs (the golden pins the shape, not the paths).
    let normalized = json
        .replace(root.to_string_lossy().as_ref(), "@developer-dir")
        .replace(tmp.to_string_lossy().as_ref(), "@tmp");

    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/doctor_report_v1.json");
    hbr_fixtures::golden_check_str(&golden, &normalized)
        .expect("A3: the render matches the golden");
}
