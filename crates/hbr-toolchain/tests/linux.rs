// HM-101 A2 pin tests: the Linux host probe, the toolchain fingerprint
// and the doctor's compatibility report, all over fake PATH trees and the
// scripted driver (no tempfile: not on the approved dependency list —
// same scratch discipline as tests/doctor.rs).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_toolchain::doctor::{CheckStatus, DoctorContext, DoctorReport};
use hbr_toolchain::{
    LinuxProbe, PairVerdict, ToolHit, linux_fingerprint, probe_linux, swift_sdk_compatibility,
};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call.
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-linux-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Creates empty regular files named `tools` under `dir` (the PATH walk
/// checks executability by file existence).
fn fake_tools(dir: &Path, tools: &[&str]) {
    std::fs::create_dir_all(dir).expect("the PATH dir creates");
    for tool in tools {
        std::fs::write(dir.join(tool), b"#!/bin/sh\n").expect("the fake tool writes");
    }
}

/// An env map whose PATH names `bin_dir`.
fn env_with_path(bin_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_owned(), bin_dir.display().to_string());
    env
}

/// The version lines the lane tools print (the swift.org spelling first).
fn lane_driver() -> FakeDriver {
    FakeDriver::new(vec![
        ScriptStep::new(
            &["swift", "--version"],
            ToolResponse::plain(
                0,
                b"Swift version 6.2.1 (swift-6.2.1-RELEASE)\nTarget: x86_64-unknown-linux-gnu\n"
                    .to_vec(),
                Vec::new(),
            ),
        ),
        ScriptStep::new(
            &["clang", "--version"],
            ToolResponse::plain(0, b"clang version 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["ld64.lld", "--version"],
            ToolResponse::plain(
                0,
                b"ld64.lld: LLD 21.1.0 (Apple compatibility)\n".to_vec(),
                Vec::new(),
            ),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
    ])
}

/// HM-101 A2: "The Linux host probe identifies swift, clang, lld and pgr
/// and builds a toolchain fingerprint; doctor reports SDK and compiler
/// compatibility."
///
/// The probe finds all four tools on the fake PATH, reads their versions
/// through the real driver seam, and the fingerprint is a stable
/// domain-separated digest over the version pairs.
#[test]
fn the_linux_probe_identifies_the_lane_tools_and_fingerprints_them() {
    let bin = scratch("bin");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let env = env_with_path(&bin);
    let tmp = scratch("tmp");
    let driver = lane_driver();

    let probe = probe_linux(&env, &driver, &tmp).expect("the probe succeeds");
    assert_eq!(probe.missing, Vec::<String>::new(), "no tool is missing");
    for tool in ["clang", "ld64.lld", "pgr", "swift"] {
        let hit = probe.hit(tool).unwrap_or_else(|| panic!("{tool} is found"));
        assert_eq!(hit.path, bin.join(tool), "{tool} resolves on the PATH");
        assert!(!hit.version.is_empty(), "{tool} printed a version line");
    }
    assert!(
        probe
            .hit("swift")
            .is_some_and(|hit| hit.version.starts_with("Swift version 6.2.1")),
        "the swift.org version spelling parses: {:?}",
        probe.hit("swift").map(|hit| hit.version.clone())
    );

    // The fingerprint is deterministic and carries every version pair.
    let fingerprint = linux_fingerprint(&probe);
    assert_eq!(fingerprint.len(), 64, "the fingerprint is a hex digest");
    assert_eq!(
        linux_fingerprint(&probe),
        fingerprint,
        "the same probe fingerprints equal"
    );

    // A changed version changes the fingerprint (identity is the versions,
    // not the paths).
    let other = LinuxProbe {
        tools: probe
            .tools
            .iter()
            .map(|hit| {
                if hit.tool == "swift" {
                    ToolHit {
                        tool: hit.tool.clone(),
                        path: hit.path.clone(),
                        version: "Swift version 6.3 (swift-6.3-RELEASE)".to_owned(),
                    }
                } else {
                    hit.clone()
                }
            })
            .collect(),
        missing: Vec::new(),
    };
    assert_ne!(
        linux_fingerprint(&other),
        fingerprint,
        "a version bump is a different toolchain identity"
    );
}

/// A missing tool is reported as data (the doctor decides), never an
/// error — the probe keeps the found tools and the sorted missing list.
#[test]
fn a_missing_tool_is_data_not_an_error() {
    let bin = scratch("bin-partial");
    fake_tools(&bin, &["swift", "clang"]);
    let env = env_with_path(&bin);
    let tmp = scratch("tmp-partial");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["swift", "--version"],
            ToolResponse::plain(0, b"Swift version 6.2.1\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["clang", "--version"],
            ToolResponse::plain(0, b"clang version 21.1.0\n".to_vec(), Vec::new()),
        ),
    ]);
    let probe = probe_linux(&env, &driver, &tmp).expect("the probe succeeds");
    assert_eq!(probe.missing, vec!["ld64.lld".to_owned(), "pgr".to_owned()]);
    assert!(probe.hit("swift").is_some(), "the found tools ride");
}

/// HM-101 A2, the compatibility half: the ADR-0031 matrix decides the
/// pair — a go row, both floors refused, and an unreadable version is
/// undetermined (never invented).
#[test]
fn the_compatibility_matrix_decides_the_pair() {
    let go = swift_sdk_compatibility("Swift version 6.2.1 (swift-6.2.1-RELEASE)", "26.4");
    assert_eq!(
        go,
        PairVerdict {
            supported: true,
            decided: true,
            reason: go.reason.clone(),
        },
        "swift 6.x with an Xcode-26-era SDK is the go row"
    );
    assert!(go.supported && go.decided);

    // A directory-name spelling normalizes.
    let from_dir = swift_sdk_compatibility("Swift version 6.2.1", "iPhoneOS26.4.sdk");
    assert!(
        from_dir.supported,
        "the .sdk spelling parses: {}",
        from_dir.reason
    );

    // Below the swift floor.
    let old_swift = swift_sdk_compatibility("Swift version 5.10.1", "26.4");
    assert!(
        !old_swift.supported && old_swift.decided,
        "swift < 6 refuses"
    );
    // Below the SDK floor.
    let old_sdk = swift_sdk_compatibility("Swift version 6.2.1", "15.0");
    assert!(!old_sdk.supported && old_sdk.decided, "SDK < 26 refuses");

    // Unreadable versions are undetermined, never guessed.
    let garbage = swift_sdk_compatibility("swift", "not-a-version");
    assert!(
        !garbage.supported && !garbage.decided,
        "unreadable is undecided"
    );
}

/// Writes an SDKSettings.plist carrying `version` under `sdk_root`.
fn write_sdk_settings(sdk_root: &Path, version: &str) {
    std::fs::create_dir_all(sdk_root).expect("the SDK root creates");
    let plist = format!(
        "<?xml version=\"1.0\"?><plist><dict><key>Version</key><string>{version}</string>\
         </dict></plist>"
    );
    std::fs::write(sdk_root.join("SDKSettings.plist"), plist).expect("the plist writes");
}

/// The doctor reports the compatibility: a go pair over the full fake
/// lane is `ok` with the fingerprint in the note.
#[test]
fn the_doctor_reports_a_go_pair() {
    let developer = scratch("developer");
    let bin = scratch("doctor-bin");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let sdk = scratch("sdk");
    write_sdk_settings(&sdk, "26.4");

    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp");
    let driver = lane_driver();
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.imported_sdk = Some(sdk.clone());

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(
        check.status,
        CheckStatus::Ok,
        "the go pair reports ok: {check:?}"
    );
    assert!(
        check.note.contains("toolchain fingerprint"),
        "the note carries the fingerprint: {}",
        check.note
    );
    assert!(
        check.note.contains("go row"),
        "the note names the matrix row: {}",
        check.note
    );
}

/// An unsupported pair FAILS the check with `HBR-0317`: the matrix's
/// conservative default, never a best-effort build.
#[test]
fn an_unsupported_pair_fails_with_the_matrix_code() {
    let developer = scratch("developer-old");
    let bin = scratch("doctor-bin-old");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let sdk = scratch("sdk-old");
    write_sdk_settings(&sdk, "15.0");

    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-old");
    let driver = lane_driver();
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.imported_sdk = Some(sdk);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(check.status, CheckStatus::Fail, "the old SDK fails");
    let diagnostic = check.diagnostic.as_ref().expect("the fail carries a code");
    assert_eq!(
        diagnostic.code(),
        Code::new(317),
        "the refusal is HBR-0317: {}",
        diagnostic.message()
    );
}

/// An incomplete lane (nothing on the PATH) WARNS with `HBR-0318`: the
/// check never invents a capability the host does not have.
#[test]
fn an_incomplete_lane_warns_with_the_lane_code() {
    let developer = scratch("developer-empty");
    let bin = scratch("doctor-bin-empty"); // exists, empty
    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-empty");
    let driver = FakeDriver::new(Vec::new());
    let context = DoctorContext::minimal(&env, &driver, &tmp);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(check.status, CheckStatus::Warn, "an empty PATH warns");
    let diagnostic = check.diagnostic.as_ref().expect("the warn carries a code");
    assert_eq!(diagnostic.code(), Code::new(318));
}

/// A driver refusal on a version call is the seam's probe error
/// (`HBR-0305`), never a silently empty version.
#[test]
fn a_driver_refusal_is_the_probe_error() {
    let bin = scratch("bin-refuse");
    fake_tools(&bin, &["swift"]);
    let env = env_with_path(&bin);
    let tmp = scratch("tmp-refuse");
    let driver = FakeDriver::new(Vec::new());
    let error = probe_linux(&env, &driver, &tmp).expect_err("the unscripted call refuses");
    assert_eq!(
        error.diagnostic().code(),
        Code::new(305),
        "the driver refusal maps to HBR-0305: {}",
        error.diagnostic().message()
    );
}

/// The PATH walk takes the first regular file named like the tool, skips
/// empty PATH entries, and never treats a directory named like a tool as
/// a tool.
#[test]
fn the_path_walk_prefers_the_first_tool_and_skips_directories() {
    let first = scratch("bin-first");
    let second = scratch("bin-second");
    fake_tools(&first, &["swift"]);
    fake_tools(&second, &["swift", "clang", "ld64.lld", "pgr"]);
    // A directory named `swift` in the first dir must not match.
    let dir_tool = scratch("dir-tool");
    std::fs::create_dir_all(dir_tool.join("swift")).expect("the dir tool creates");

    let mut env = BTreeMap::new();
    env.insert(
        "PATH".to_owned(),
        format!(
            ":{}:{}:{}",
            dir_tool.display(),
            first.display(),
            second.display()
        ),
    );
    let tmp = scratch("tmp-path");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["swift", "--version"],
            ToolResponse::plain(0, b"Swift version 6.2.1\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["clang", "--version"],
            ToolResponse::plain(0, b"clang version 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["ld64.lld", "--version"],
            ToolResponse::plain(0, b"ld64.lld: LLD 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
    ]);
    let probe = probe_linux(&env, &driver, &tmp).expect("the probe succeeds");
    assert_eq!(
        probe.hit("swift").expect("swift is found").path,
        first.join("swift"),
        "the first PATH entry wins"
    );
    assert_eq!(
        probe.hit("clang").expect("clang is found").path,
        second.join("clang"),
        "the later entry resolves a tool the first lacks"
    );
}

/// A tool that prints nothing is found with an empty version string —
/// the probe never invents a version.
#[test]
fn an_empty_version_is_recorded_not_invented() {
    let bin = scratch("bin-empty-version");
    fake_tools(&bin, &["swift"]);
    let env = env_with_path(&bin);
    let tmp = scratch("tmp-empty-version");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "--version"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]);
    let probe = probe_linux(&env, &driver, &tmp).expect("the probe succeeds");
    let swift = probe.hit("swift").expect("swift is found");
    assert_eq!(swift.version, "", "the empty version stays empty");
}

/// The doctor warns (`HBR-0318`) when the lane is complete but no SDK
/// was imported: the note still carries the fingerprint.
#[test]
fn the_doctor_warns_without_an_imported_sdk() {
    let developer = scratch("developer-no-sdk");
    let bin = scratch("doctor-bin-no-sdk");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-no-sdk");
    let driver = lane_driver();
    let context = DoctorContext::minimal(&env, &driver, &tmp);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(check.status, CheckStatus::Warn);
    let diagnostic = check.diagnostic.as_ref().expect("the warn carries a code");
    assert_eq!(diagnostic.code(), Code::new(318));
    assert!(
        check.note.contains("toolchain fingerprint"),
        "the warn keeps the fingerprint: {}",
        check.note
    );
}

/// The doctor warns (`HBR-0318`) when the imported SDK carries no readable
/// `Version` in its `SDKSettings.plist`.
#[test]
fn the_doctor_warns_when_the_sdk_has_no_readable_version() {
    let developer = scratch("developer-no-version");
    let bin = scratch("doctor-bin-no-version");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let sdk = scratch("sdk-no-version");
    std::fs::create_dir_all(&sdk).expect("the SDK root creates");
    std::fs::write(
        sdk.join("SDKSettings.plist"),
        b"<?xml version=\"1.0\"?><plist/>",
    )
    .expect("the plist writes");
    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-no-version");
    let driver = lane_driver();
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.imported_sdk = Some(sdk);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(check.status, CheckStatus::Warn);
    assert_eq!(
        check
            .diagnostic
            .as_ref()
            .expect("the warn carries a code")
            .code(),
        Code::new(318)
    );
}

/// The doctor warns (`HBR-0318`) when one of the four lane tools prints
/// no version line — pgr included.
#[test]
fn the_doctor_warns_when_a_lane_tool_prints_no_version() {
    let developer = scratch("developer-silent-pgr");
    let bin = scratch("doctor-bin-silent-pgr");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let sdk = scratch("sdk-silent-pgr");
    write_sdk_settings(&sdk, "26.4");
    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-silent-pgr");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["swift", "--version"],
            ToolResponse::plain(0, b"Swift version 6.2.1\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["clang", "--version"],
            ToolResponse::plain(0, b"clang version 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["ld64.lld", "--version"],
            ToolResponse::plain(0, b"ld64.lld: LLD 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
    ]);
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.imported_sdk = Some(sdk);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(
        check.status,
        CheckStatus::Warn,
        "a silent pgr version warns: {check:?}"
    );
    let diagnostic = check.diagnostic.as_ref().expect("the warn carries a code");
    assert_eq!(diagnostic.code(), Code::new(318));
    assert!(
        diagnostic.message().contains("pgr"),
        "the detail names the silent tool: {}",
        diagnostic.message()
    );
}

/// An unreadable swift version line makes the pair undecided: the doctor
/// warns (`HBR-0318`), never guesses a compatibility verdict.
#[test]
fn the_doctor_warns_on_an_unreadable_pair() {
    let developer = scratch("developer-unreadable");
    let bin = scratch("doctor-bin-unreadable");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let sdk = scratch("sdk-unreadable");
    write_sdk_settings(&sdk, "26.4");
    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-unreadable");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["swift", "--version"],
            ToolResponse::plain(0, b"not a swift version line\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["clang", "--version"],
            ToolResponse::plain(0, b"clang version 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["ld64.lld", "--version"],
            ToolResponse::plain(0, b"ld64.lld: LLD 21.1.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
    ]);
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.imported_sdk = Some(sdk);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(check.status, CheckStatus::Warn);
    assert_eq!(
        check
            .diagnostic
            .as_ref()
            .expect("the warn carries a code")
            .code(),
        Code::new(318)
    );
}

/// The version call rides the PATH the probe walked: the driver clears
/// the parent env, so the request must carry PATH or a tool resolved
/// outside the libc default path cannot spawn.
#[test]
fn the_version_call_carries_the_probed_path() {
    let bin = scratch("bin-path-env");
    fake_tools(&bin, &["swift"]);
    let env = env_with_path(&bin);
    let tmp = scratch("tmp-path-env");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "--version"],
        ToolResponse::plain(0, b"Swift version 6.2.1\n".to_vec(), Vec::new()),
    )]);
    let probe = probe_linux(&env, &driver, &tmp).expect("the probe succeeds");
    assert!(probe.hit("swift").is_some(), "swift is found");
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "one version call ran");
    assert_eq!(
        invocations[0].env.get("PATH").map(String::as_str),
        Some(env["PATH"].as_str()),
        "the request carries the probed PATH"
    );
}

/// The doctor reads the SDK version from `SDKSettings.json` when the SDK
/// ships the modern JSON settings next to its (binary) plist.
#[test]
fn the_doctor_reads_the_version_from_sdk_settings_json() {
    let developer = scratch("developer-json");
    let bin = scratch("doctor-bin-json");
    fake_tools(&bin, &["swift", "clang", "ld64.lld", "pgr"]);
    let sdk = scratch("sdk-json");
    std::fs::create_dir_all(&sdk).expect("the SDK root creates");
    std::fs::write(sdk.join("SDKSettings.plist"), b"bplist00binary")
        .expect("the binary plist writes");
    std::fs::write(sdk.join("SDKSettings.json"), br#"{"Version":"26.4"}"#)
        .expect("the JSON settings write");
    let mut env = env_with_path(&bin);
    env.insert("DEVELOPER_DIR".to_owned(), developer.display().to_string());
    let tmp = scratch("doctor-tmp-json");
    let driver = lane_driver();
    let mut context = DoctorContext::minimal(&env, &driver, &tmp);
    context.imported_sdk = Some(sdk);

    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "linux_sdk")
        .expect("the linux_sdk check runs");
    assert_eq!(
        check.status,
        CheckStatus::Ok,
        "the JSON settings pair is a go row: {check:?}"
    );
}
