//! HM-127 pin tests (the doctor half) — the version-gating table and the
//! doctor's `xcode_version` check. The canary half of the same pins lives
//! in `xtask/tests/hm127_pins.rs`. Every test quotes its acceptance pin
//! verbatim in a comment (the testing-tiers convention).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::Code;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, fake_toolchain};
use hbr_toolchain::doctor::{DoctorContext, DoctorReport};
use hbr_toolchain::version_gate::{
    SUPPORTED_MAX_MAJOR, SUPPORTED_MIN_MAJOR, VALIDATED_BEHAVIORS, parse_xcode_version,
};

/// HM-127 A3, quoted verbatim:
/// "The version-gating table maps each behavior to validated Xcode
/// versions and doctor warns outside the range."
const PIN_A3: &str = "The version-gating table maps each behavior to \
validated Xcode versions and doctor warns outside the range.";

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-hm127-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn env_with(developer_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    env
}

/// A version-line driver: the scripted `xcodebuild -version` output the
/// `xcode_version` check parses (the real tool's two-line shape).
fn version_driver(output: &str) -> FakeDriver {
    FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-version"],
        ToolResponse::plain(0, output.as_bytes().to_vec(), Vec::new()),
    )])
}

/// The asserted parts of the `xcode_version` check (`DoctorCheck` is not
/// `Clone`; the parts are copied out before the report render borrows).
struct VersionCheck {
    status: &'static str,
    note: String,
    code: Option<Code>,
    message: Option<String>,
    render: String,
}

/// The doctor over a CLT-style fake layout (no SDK: the other checks are
/// free to warn/fail — only the `xcode_version` check is asserted).
fn run_doctor(driver: &FakeDriver) -> VersionCheck {
    let root = scratch("layout");
    let _fake = fake_toolchain(&root, b"fake tool bytes").expect("fake layout");
    let env = env_with(&root);
    let tmp = scratch("tmp");
    let context = DoctorContext::minimal(&env, driver, &tmp);
    let report = DoctorReport::run(&context);
    let check = report
        .checks()
        .iter()
        .find(|check| check.name == "xcode_version")
        .expect("the xcode_version check renders");
    let status = check.status.name();
    let note = check.note.clone();
    let (code, message) = check
        .diagnostic
        .as_ref()
        .map_or((None, None), |diagnostic| {
            (
                Some(diagnostic.code()),
                Some(diagnostic.message().to_owned()),
            )
        });
    let render = report.render_json();
    VersionCheck {
        status,
        note,
        code,
        message,
        render,
    }
}

/// HM-127 A3, quoted verbatim: "The version-gating table maps each
/// behavior to validated Xcode versions and doctor warns outside the
/// range." — the table half: every behavior row carries a well-formed
/// validated window (a floor, a ceiling when the record names one) and
/// the parser reads the real `xcodebuild -version` shape; the support
/// policy window is exactly N and N-1.
#[test]
fn a3_version_gate_table_maps_behaviors_to_validated_versions() {
    println!("pin: {PIN_A3}");
    let mut previous = "";
    for gate in VALIDATED_BEHAVIORS {
        assert!(!gate.behavior.is_empty(), "every row has a stable key");
        assert!(
            !gate.summary.is_empty(),
            "row {} cites its validating record",
            gate.behavior
        );
        if let Some(max) = gate.max {
            assert!(
                max >= gate.min,
                "row {} has a non-empty window",
                gate.behavior
            );
        }
        assert!(gate.behavior > previous, "rows are sorted by key");
        previous = gate.behavior;
    }
    assert_eq!(
        parse_xcode_version("Xcode 26.2\nBuild version 20C75\n"),
        Some((26, 2)),
        "the parser reads the real two-line output"
    );
    assert_eq!(SUPPORTED_MAX_MAJOR - SUPPORTED_MIN_MAJOR, 1, "N and N-1");
}

/// HM-127 A3, quoted verbatim: "The version-gating table maps each
/// behavior to validated Xcode versions and doctor warns outside the
/// range." — the warn half: an Xcode 27.2 probe (outside the
/// synchronized-folder window, ADR-0017's documented ceiling) warns the
/// doctor with `HBR-0319` and names the excluded behavior, in both the
/// check verdict and the schema-versioned JSON render.
#[test]
fn a3_doctor_warns_outside_the_validated_range() {
    println!("pin: {PIN_A3}");
    let driver = version_driver("Xcode 27.2\nBuild version 22B47\n");
    let check = run_doctor(&driver);
    assert_eq!(check.status, "warn", "27.2 is outside the range");
    assert_eq!(check.code, Some(Code::new(319)), "outside-range warns 0319");
    let message = check.message.as_deref().unwrap_or_default();
    assert!(
        message.contains("pbxproj-synchronized-folders"),
        "the excluded behavior is named: {message:?}"
    );
    assert!(
        check.render.contains("xcode_version") && check.render.contains("warn"),
        "the JSON render carries the warn"
    );
}

/// HM-127 A3, quoted verbatim: "The version-gating table maps each
/// behavior to validated Xcode versions and doctor warns outside the
/// range." — the ok half: a version inside every validated window and
/// the support policy majors renders ok (the golden already pins the
/// render; this asserts the verdict decision itself).
#[test]
fn a3_doctor_ok_inside_the_validated_range() {
    println!("pin: {PIN_A3}");
    let driver = version_driver("Xcode 26.2\nBuild version 20C75\n");
    let check = run_doctor(&driver);
    assert_eq!(check.status, "ok", "26.2 is inside the range");
    assert!(
        check.note.contains("26.2") && check.code.is_none(),
        "the ok note records the parsed version: {:?}",
        check.note
    );
}

/// HM-127 A3, quoted verbatim: "The version-gating table maps each
/// behavior to validated Xcode versions and doctor warns outside the
/// range." — the honest-lane half: an unreadable version line and a
/// failed probe both WARN (never fail, never guess — the canary lane is
/// report only, human triage).
#[test]
fn a3_doctor_warns_when_the_version_is_unreadable_or_unprobed() {
    println!("pin: {PIN_A3}");
    let driver = version_driver("no version in this output");
    let check = run_doctor(&driver);
    assert_eq!(check.status, "warn", "unreadable → warn");
    assert_eq!(check.code, Some(Code::new(319)));
    let failing = FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-version"],
        ToolResponse::plain(69, Vec::new(), b"no developer dir".to_vec()),
    )]);
    let check = run_doctor(&failing);
    assert_eq!(check.status, "warn", "a failed probe → warn");
    assert_eq!(check.code, Some(Code::new(319)));
}
