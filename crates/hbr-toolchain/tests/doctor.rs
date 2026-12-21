// HM-17 doctor contract tests (re-anchored from the archived v1 §12/HM-06
// pins and the HM-16 re-pin: the v2 doctor carries the nine-check HM-17
// list over a data-driven DoctorContext).
//
// Plan pin (milestones/HM-16.md A3): "A missing developer dir yields a
// typed diagnostic with remediation, not a panic." — kept verbatim; the
// HM-17 A1/A2/A3 pins live in tests/hm17_pins.rs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_exec::{EnvPolicy, ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, fake_toolchain};
use hbr_fs::{VolumeCache, VolumeCaps};
use hbr_toolchain::doctor::{DoctorContext, DoctorReport};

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

/// The doctor driver script: license accepted, peregrine present, Metal
/// toolchain present (HM-76's `metal` check probes `metal --version`),
/// the security CLI present, and the HM-127 `xcode_version` probe reads
/// a version line inside the validated range (support policy 26 and 25).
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

fn env_with(developer_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    env
}

/// The doctor context: known disk space, deterministic reflink probe.
fn context<'a>(
    env: &'a BTreeMap<String, String>,
    driver: &'a dyn ToolDriver,
    tmp: &'a Path,
    volumes: &'a VolumeCache,
) -> DoctorContext<'a> {
    let mut context = DoctorContext::minimal(env, driver, tmp);
    context.free_bytes = Some(hbr_toolchain::doctor::MIN_FREE_BYTES + 1024);
    context.volumes = Some(volumes);
    context
}

fn fixed_volumes(reflink: bool) -> VolumeCache {
    VolumeCache::custom(std::sync::Arc::new(move |_dev, _dir| VolumeCaps {
        reflink,
        case_sensitive: true,
    }))
}

/// A complete fake developer-dir layout via the HM-08/HM-17 fixture
/// builder: tools, SDKSettings.json, no full-Xcode marker (CLT layout).
fn fake_developer_dir(label: &str) -> PathBuf {
    let root = scratch(label);
    let fake = fake_toolchain(&root, b"fake tool bytes").expect("fake layout");
    fake.developer_dir
}

#[test]
fn healthy_clt_layout_reports_warn_free_checks() {
    let root = fake_developer_dir("healthy");
    let driver = doctor_driver();
    let tmp = scratch("tmp");
    let volumes = fixed_volumes(true);

    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));
    assert!(report.is_healthy(), "no check fails: {report:?}");
    let statuses: Vec<&str> = report.checks().iter().map(|c| c.status.name()).collect();
    assert_eq!(
        statuses,
        [
            "warn", "warn", "ok", "ok", "ok", "ok", "ok", "ok", "ok", "ok", "ok", "warn", "ok",
        ],
        "CLT layout: xcode/license warn, everything else ok (the secrets check is ok          \
         against the scripted security CLI); the HM-101 linux_sdk check warns because this \
         synthetic env carries no PATH — the lane never invents a capability the host map \
         does not name; the HM-127 xcode_version check is ok against the scripted 26.2 line"
    );
}

#[test]
fn missing_sdk_yields_fail_not_panic() {
    let root = scratch("no-sdk");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), format!("{tool} fake binary")).expect("tool written");
    }
    let driver = doctor_driver();

    let tmp = scratch("tmp");
    let volumes = fixed_volumes(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));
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
fn missing_tool_yields_fail_with_registered_code() {
    let root = scratch("no-tools");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    std::fs::write(bin.join("clang"), b"clang fake binary").expect("clang written");
    std::fs::create_dir_all(root.join("Platforms/MacOSX.platform")).expect("platform layer");
    let driver = doctor_driver();

    let tmp = scratch("tmp");
    let volumes = fixed_volumes(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));
    let tools_check = report
        .checks()
        .iter()
        .find(|c| c.name == "clt")
        .expect("clt check");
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
fn unresolvable_developer_dir_fails_every_probe_check() {
    let missing = scratch("missing").join("nowhere");
    let driver = doctor_driver();

    let tmp = scratch("tmp");
    let volumes = fixed_volumes(false);
    let report = DoctorReport::run(&context(&env_with(&missing), &driver, &tmp, &volumes));
    assert!(!report.is_healthy());
    let first = &report.checks()[0];
    assert_eq!(first.status.name(), "fail");
    let diagnostic = first.diagnostic.as_ref().expect("probe failure diagnostic");
    assert_eq!(
        diagnostic.code(),
        Code::new(305),
        "probe failure is HBR-0305"
    );
    assert_eq!(
        report.checks().len(),
        13,
        "every check still renders (never a panic; the HM-101 linux_sdk check and the \
         HM-127 xcode_version check join)"
    );
}

#[test]
fn reports_render_deterministically() {
    let root = fake_developer_dir("render");
    let driver = doctor_driver();
    let tmp = scratch("tmp");
    let volumes = fixed_volumes(false);

    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));
    let human_first = report.render_human();
    assert_eq!(
        human_first,
        report.render_human(),
        "human render is deterministic"
    );
    assert!(
        human_first.contains("xcode"),
        "checks are named: {human_first}"
    );

    let json_first = report.render_json();
    assert_eq!(
        json_first,
        report.render_json(),
        "JSON render is deterministic"
    );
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
        "exactly the A.13 whitelist, sorted"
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
