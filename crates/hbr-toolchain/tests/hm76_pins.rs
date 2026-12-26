// HM-76 acceptance pins (milestones/HM-76.md), the doctor half of A2 —
// the A2 pin is quoted verbatim in a comment above the test that encodes
// it (the build-diagnostic half is pinned by
// `crates/hbr-resources/tests/hm76_pins.rs`).
//
// HM-76 (spike S12, ADR-0025): the Metal toolchain is a separately
// downloadable Xcode 26 component; a missing one is a doctor failure with
// the fix command (`xcodebuild -downloadComponent metalToolchain`), never
// a crash — the `metal` check rides the HM-17 check list as its tenth
// entry.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep, fake_toolchain};
use hbr_fs::{VolumeCache, VolumeCaps};
use hbr_toolchain::doctor::{DoctorContext, DoctorReport, MIN_FREE_BYTES};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-hm76-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A full-Xcode fake layout via the HM-08/HM-17 fixture builder.
fn full_xcode_layout(label: &str) -> PathBuf {
    let root = scratch(label);
    let fake = fake_toolchain(&root, b"fake tool bytes").expect("fake layout");
    fake.developer_dir
}

/// The env carrying the fake developer dir.
fn env_with(developer_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    env
}

/// The doctor driver script: license accepted, peregrine present and (the
/// HM-76 default) the Metal toolchain present.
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
            &["security", "-h"],
            ToolResponse::plain(
                0,
                b"Usage: security [-h] [-i] [-l] [-p prompt] [-q] [-v] [command] [opt ...]\n"
                    .to_vec(),
                Vec::new(),
            ),
        ),
    ])
}

/// A deterministic reflink probe: the assertions must not depend on the
/// host filesystem.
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

/// HM-76 A2: "A missing Metal toolchain component is a doctor failure
/// with the fix command and a build diagnostic, not a crash."
///
/// A host whose scripted `metal --version` exits non-zero (the missing
/// component's tool-resolution failure) gets a failing `metal` check
/// carrying `HBR-0315` and the documented fix command — the report stays
/// panic-free and every other check still renders.
#[test]
fn a2_missing_metal_component_is_a_doctor_failure_with_the_fix_command() {
    let root = full_xcode_layout("a2-metal-missing");
    let driver = FakeDriver::new(vec![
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
            ToolResponse::plain(
                69,
                Vec::new(),
                b"metal: error: cannot execute tool 'metal' due to missing MetalToolchain\n"
                    .to_vec(),
            ),
        ),
    ]);
    let tmp = scratch("a2-tmp");
    let volumes = fixed_reflink_cache(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));

    let metal = report
        .checks()
        .iter()
        .find(|check| check.name == "metal")
        .expect("the metal check exists");
    assert_eq!(metal.status.name(), "fail", "a missing component fails");
    let diagnostic = metal
        .diagnostic
        .as_ref()
        .expect("a failed check carries its diagnostic");
    assert_eq!(
        diagnostic.code(),
        Code::new(315),
        "the missing Metal toolchain component is HBR-0315"
    );
    let combined = format!("{} | {}", diagnostic.message(), diagnostic.remediation());
    assert!(
        combined.contains("downloadComponent metalToolchain"),
        "the fix command rides the remediation: {combined}"
    );
    assert!(
        report.render_json().contains("\"metal\""),
        "the check renders"
    );
    assert!(
        !report.is_healthy(),
        "a missing Metal toolchain component fails the report"
    );
}

/// The healthy half of the same seam: a scripted `metal --version` exit 0
/// is an "ok" `metal` check whose note carries the tool's version line.
#[test]
fn a2_present_metal_component_is_ok_with_the_version_note() {
    let root = full_xcode_layout("a2-metal-present");
    let driver = doctor_driver();
    let tmp = scratch("a2-ok-tmp");
    let volumes = fixed_reflink_cache(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));
    let metal = report
        .checks()
        .iter()
        .find(|check| check.name == "metal")
        .expect("the metal check exists");
    assert_eq!(metal.status.name(), "ok");
    assert_eq!(metal.note, "metal toolchain 26.0");
    assert!(metal.diagnostic.is_none());
    assert!(report.is_healthy(), "the fake layout is healthy");
}

/// A host without any `metal` at all (the driver cannot spawn it — the
/// Linux case) fails the check with the same registered code, never a
/// panic.
#[test]
fn a2_unspawnable_metal_fails_without_panicking() {
    let root = full_xcode_layout("a2-metal-absent");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-checkFirstLaunchStatus"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
    ]);
    let tmp = scratch("a2-absent-tmp");
    let volumes = fixed_reflink_cache(false);
    let report = DoctorReport::run(&context(&env_with(&root), &driver, &tmp, &volumes));
    let metal = report
        .checks()
        .iter()
        .find(|check| check.name == "metal")
        .expect("the metal check exists");
    assert_eq!(metal.status.name(), "fail");
    let diagnostic = metal.diagnostic.as_ref().expect("the failure diagnostic");
    assert_eq!(diagnostic.code(), Code::new(315));
    assert!(
        diagnostic
            .message()
            .contains("the Metal toolchain component is not installed"),
        "{}",
        diagnostic.message()
    );
}
