// HM-16 doctor contract tests (re-anchored from the archived v1 §12/HM-06
// pins).
//
// Plan pin (milestones/HM-16.md A3): "A missing developer dir yields a
// typed diagnostic with remediation, not a panic."

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_exec::EnvPolicy;
use hbr_fixtures::{FakeDriver, GoldenMode, golden_check_str_with};
use hbr_toolchain::doctor::DoctorReport;

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-doctor-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A complete fake developer-dir layout.
fn fake_developer_dir(label: &str) -> PathBuf {
    let root = scratch(label);
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), format!("{tool} fake binary")).expect("tool written");
    }
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk");
    std::fs::create_dir_all(&sdk).expect("sdk is creatable");
    std::fs::write(sdk.join("SDKSettings.plist"), b"plist bytes").expect("sdk settings written");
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
fn a3_healthy_layout_reports_ok_checks() {
    let root = fake_developer_dir("healthy");
    let driver = FakeDriver::new(Vec::new());

    let report = DoctorReport::run(&env_with(&root), &driver, &scratch("tmp"));
    assert!(report.is_healthy(), "all checks pass: {report:?}");
    let statuses: Vec<&str> = report.checks().iter().map(|c| c.status.name()).collect();
    assert_eq!(statuses, ["ok", "ok", "ok", "ok"], "per-check ok emission");
}

#[test]
fn a3_missing_sdk_yields_fail_not_panic() {
    let root = scratch("no-sdk");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), format!("{tool} fake binary")).expect("tool written");
    }
    let driver = FakeDriver::new(Vec::new());

    let report = DoctorReport::run(&env_with(&root), &driver, &scratch("tmp"));
    assert!(!report.is_healthy());
    let sdk_check = report
        .checks()
        .iter()
        .find(|c| c.name == "sdk")
        .expect("sdk check exists");
    assert_eq!(
        sdk_check.status.name(),
        "fail",
        "missing SDK yields fail, not panic"
    );
    let diagnostic = sdk_check
        .diagnostic
        .as_ref()
        .expect("fail carries a diagnostic");
    assert_eq!(diagnostic.code(), Code::new(307), "missing SDK is HBR-0307");
    assert!(
        !diagnostic.remediation().is_empty(),
        "remediation is present: {:?}",
        diagnostic.remediation()
    );
}

#[test]
fn a3_missing_tool_yields_fail_with_registered_code() {
    let root = scratch("no-tools");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    std::fs::write(bin.join("clang"), b"clang fake binary").expect("clang written");
    let driver = FakeDriver::new(Vec::new());

    let report = DoctorReport::run(&env_with(&root), &driver, &scratch("tmp"));
    let tools_check = report
        .checks()
        .iter()
        .find(|c| c.name == "required_tools")
        .expect("tools check");
    assert_eq!(tools_check.status.name(), "fail");
    let diagnostic = tools_check
        .diagnostic
        .as_ref()
        .expect("fail carries a diagnostic");
    assert_eq!(
        diagnostic.code(),
        Code::new(306),
        "missing tools are HBR-0306"
    );
    assert!(
        diagnostic.message().contains("ld") && diagnostic.message().contains("swiftc"),
        "the message lists every missing tool: {:?}",
        diagnostic.message()
    );
}

#[test]
fn a3_unresolvable_developer_dir_fails_every_probe_check() {
    let missing = scratch("missing").join("nowhere");
    let driver = FakeDriver::new(Vec::new());

    let report = DoctorReport::run(&env_with(&missing), &driver, &scratch("tmp"));
    assert!(!report.is_healthy());
    let first = &report.checks()[0];
    assert_eq!(first.status.name(), "fail");
    let diagnostic = first.diagnostic.as_ref().expect("probe failure diagnostic");
    assert_eq!(
        diagnostic.code(),
        Code::new(305),
        "probe failure is HBR-0305"
    );
}

#[test]
fn a3_reports_render_deterministically() {
    let root = fake_developer_dir("render");
    let driver = FakeDriver::new(Vec::new());

    let report = DoctorReport::run(&env_with(&root), &driver, &scratch("tmp"));
    let human_first = report.render_human();
    assert_eq!(
        human_first,
        report.render_human(),
        "human render is deterministic"
    );
    assert!(
        human_first.contains("developer_dir"),
        "checks are named: {human_first}"
    );

    let json_first = report.render_json();
    assert_eq!(
        json_first,
        report.render_json(),
        "JSON render is deterministic"
    );
    // The HM-05 golden harness guards the doctor's JSON render too.
    let golden = scratch("render-json").join("doctor_report.json");
    golden_check_str_with(&golden, &json_first, GoldenMode::Update).expect("golden written");
    golden_check_str_with(&golden, &report.render_json(), GoldenMode::Compare)
        .expect("next render is golden-stable");
}

#[test]
fn tool_env_scrub_keeps_only_the_section_6_whitelist() {
    let tmp = scratch("env");
    let mut input = BTreeMap::new();
    input.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    input.insert(
        "DEVELOPER_DIR".to_string(),
        "/fake/Xcode.app/Contents/Developer".to_string(),
    );
    input.insert("HBR_SECRET".to_string(), "leak-me".to_string());
    input.insert("HOME".to_string(), "/home/nobody".to_string());

    let scrubbed = EnvPolicy::from_env(&input, &tmp)
        .with_sdk_root("/fake/SDKs/MacOSX.sdk")
        .scrub();
    let keys: Vec<&String> = scrubbed.keys().collect();
    assert_eq!(
        keys,
        [
            "DEVELOPER_DIR",
            "LANG",
            "PATH",
            "SDKROOT",
            "TMPDIR",
            "ZERO_AR_DATE"
        ],
        "exactly the §6 whitelist, sorted"
    );
    assert_eq!(scrubbed["LANG"], "C", "LANG is forced to C");
    assert_eq!(scrubbed["ZERO_AR_DATE"], "1", "ZERO_AR_DATE is forced to 1");
    assert_eq!(
        scrubbed["TMPDIR"],
        tmp.display().to_string(),
        "TMPDIR is redirected under the cache tmp"
    );
    assert!(
        !scrubbed.contains_key("HBR_SECRET"),
        "everything else is stripped"
    );
    assert!(
        !scrubbed.contains_key("HOME"),
        "everything else is stripped"
    );
}

#[test]
fn tool_env_scrub_without_developer_dir_and_sdk_omits_those_keys() {
    let tmp = scratch("env2");
    let mut input = BTreeMap::new();
    input.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    input.insert("DEVELOPER_DIR".to_string(), "/fake/dev".to_string());

    let scrubbed = EnvPolicy::from_env(&input, &tmp).scrub();
    assert!(
        !scrubbed.contains_key("SDKROOT"),
        "no SDKROOT without a probe result"
    );
    assert_eq!(
        scrubbed["DEVELOPER_DIR"], "/fake/dev",
        "DEVELOPER_DIR passes through"
    );
}
