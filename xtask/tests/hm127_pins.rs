//! HM-127 pin tests (slices a/b/c) — the Xcode beta canary, its drift
//! report, the capability probes and the version-gating rows. Every test
//! quotes its acceptance pin verbatim in a comment (the testing-tiers
//! convention). The doctor half of A3 (the warn verdict itself) lives in
//! `crates/hbr-toolchain/tests/hm127_pins.rs`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use xtask::argv_oracle::{self, ArgvCapture, ArgvRatchet, CaptureRoots, Invocation};
use xtask::canary::{self, Baseline, CanaryInputs};
use xtask::gates::{gates, workspace_msrv};
use xtask::oracle::{self, Capture, CaptureStamps, Ratchet, Tuple};

/// HM-127 A1, quoted verbatim:
/// "The canary job runs the settings and argv oracles against the newest
/// Xcode and posts a drift report without failing the main pipeline."
const PIN_A1: &str = "The canary job runs the settings and argv oracles \
against the newest Xcode and posts a drift report without failing the main \
pipeline.";

/// HM-127 A2, quoted verbatim:
/// "Capability probes classify new toolchain features and the report
/// lists unprobed ones."
const PIN_A2: &str = "Capability probes classify new toolchain features \
and the report lists unprobed ones.";

/// HM-127 A3, quoted verbatim:
/// "The version-gating table maps each behavior to validated Xcode
/// versions and doctor warns outside the range."
const PIN_A3: &str = "The version-gating table maps each behavior to \
validated Xcode versions and doctor warns outside the range.";

/// The repository root: this test lives at `xtask/tests/`, so the
/// workspace root is one level up from the crate manifest's parent
/// (`xtask` sits at the workspace root, not under `crates/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// The pinned sample tuple the fixture captures record (the real
/// resolution/planning seams run over `examples/hello-macos`).
fn pinned_tuple() -> Tuple {
    Tuple {
        id: "hello-macos-app-debug".to_owned(),
        project: "examples/hello-macos".to_owned(),
        target: "HelloApp".to_owned(),
        configuration: "Debug".to_owned(),
        sdk: "macosx".to_owned(),
        destination: None,
    }
}

/// A settings capture with the given stamps (the scripted-fixture shape
/// the settings-oracle example records).
fn settings_capture(stamps: CaptureStamps) -> Capture {
    Capture {
        schema: oracle::CAPTURE_SCHEMA.to_owned(),
        tuple: pinned_tuple(),
        stamps,
        build_settings: BTreeMap::from([
            ("MACOSX_DEPLOYMENT_TARGET".to_owned(), "13.0".to_owned()),
            ("PRODUCT_NAME".to_owned(), "HelloApp".to_owned()),
            ("SWIFT_VERSION".to_owned(), "5.0".to_owned()),
            (
                "BUILT_PRODUCTS_DIR".to_owned(),
                "/absolute/host/path/derived/Debug".to_owned(),
            ),
            ("OTHER_SWIFT_FLAGS".to_owned(), "-enable-testing".to_owned()),
        ]),
    }
}

/// An argv capture of the same tuple (the recorded llbuild shell
/// command, the argv-oracle example's verbatim shape).
fn argv_capture(stamps: CaptureStamps) -> ArgvCapture {
    ArgvCapture {
        schema: argv_oracle::CAPTURE_SCHEMA.to_owned(),
        tuple: pinned_tuple(),
        stamps,
        roots: CaptureRoots {
            repo: String::from("/repo"),
            derived: Some(String::from("/derived")),
            sdk: Some(String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk")),
        },
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/20C75.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: vec![
                String::from(
                    "/Applications/Xcode.app/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc",
                ),
                String::from("-enable-batch-mode"),
                String::from("-emit-dependencies"),
                String::from("-enable-testing"),
                String::from("-module-name"),
                String::from("HelloApp"),
                String::from("-swift-version"),
                String::from("5"),
                String::from("-target"),
                String::from("arm64-apple-macos13.0.0"),
                String::from("-sdk"),
                String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk"),
                String::from("/repo/Sources/HelloApp/main.swift"),
            ],
            working_directory: Some(String::from("/repo")),
        }],
    }
}

/// The ratchets and baseline the canary compares against: the accepted
/// mismatches (the resolution/planning has not caught up with the
/// toolchain) and the validated Xcode 26.1 / macOS-only baseline.
fn canary_state() -> (Ratchet, ArgvRatchet, Baseline) {
    let mut settings_ratchet = Ratchet::default();
    settings_ratchet.ratchet(
        "hello-macos-app-debug",
        ["SWIFT_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let mut argv_ratchet = ArgvRatchet::default();
    argv_ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    let baseline = Baseline {
        schema: String::from("hbr-canary-baseline-v1"),
        stamps: CaptureStamps {
            xcode_version: "Xcode 26.1".to_owned(),
            xcode_build: "20B71".to_owned(),
            sdk_version: "26.1".to_owned(),
        },
        sdks: vec![String::from("macosx")],
    };
    (settings_ratchet, argv_ratchet, baseline)
}

/// The fresh stamps the scripted captures carry: the newest Xcode the
/// nightly job probed (one minor above the validated baseline).
fn fresh_stamps() -> CaptureStamps {
    CaptureStamps {
        xcode_version: "Xcode 26.2".to_owned(),
        xcode_build: "20C75".to_owned(),
        sdk_version: "26.2".to_owned(),
    }
}

/// The scripted driver: the SDK inventory (the real `-showsdks` entry
/// convention, one platform outside the macOS lane) and the three
/// registered capability probes answering.
fn canary_driver() -> FakeDriver {
    FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-showsdks"],
            ToolResponse::plain(
                0,
                b"macOS SDKs:\n    macOS 26.2                    -sdk macosx\n\
                  iOS SDKs:\n    iOS 26.2                      -sdk iphoneos26.2\n"
                    .to_vec(),
                Vec::new(),
            ),
        ),
        ScriptStep::new(
            &["metal", "--version"],
            ToolResponse::plain(0, b"metal toolchain 26.2\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, b"peregrine 0.22.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["security", "-h"],
            ToolResponse::plain(0, b"Usage: security [-h] [-i] [-l]\n".to_vec(), Vec::new()),
        ),
    ])
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the real-oracle half: the run
/// feeds both REAL engines (`oracle::diff` over the real model seam,
/// `argv_oracle::diff` over the real synthesis seam) with the fresh
/// captures the newest Xcode recorded, and the report carries those
/// engines' own reports — schema labels included.
#[test]
fn a1_canary_runs_the_real_oracles_over_the_fresh_captures() {
    println!("pin: {PIN_A1}");
    let root = repo_root();
    let (settings_ratchet, argv_ratchet, baseline) = canary_state();
    let fresh = fresh_stamps();
    let report = canary::run(
        &root,
        &canary_driver(),
        &root.join("build/hm127-pins-probe"),
        &CanaryInputs {
            settings_captures: &[settings_capture(fresh.clone())],
            argv_captures: &[argv_capture(fresh)],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-pins",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect("the canary run succeeds");
    assert_eq!(
        report.settings.command, "oracle-diff",
        "the real settings engine ran"
    );
    assert_eq!(
        report.argv.command, "argv-oracle-diff",
        "the real argv engine ran"
    );
    assert_eq!(
        report.settings.tuples_checked, 1,
        "the fresh settings capture went through the parity engine"
    );
    assert_eq!(
        report.argv.tus_checked, 1,
        "the fresh argv capture went through the conformance engine"
    );
    assert!(
        !report.fresh_sdks.is_empty(),
        "the SDK inventory probe answered through the driver seam"
    );
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the posts-and-stays-green
/// half: a drifted run (the fresh Xcode moved one minor past the
/// baseline and a platform the baseline never carried appeared) still
/// succeeds, `post` writes the report trio into the output directory,
/// and no gate's command line runs the canary — the lane is
/// non-blocking by construction, not by an ignored failure.
#[test]
fn a1_drifted_report_posts_without_failing() {
    println!("pin: {PIN_A1}");
    let root = repo_root();
    let (settings_ratchet, argv_ratchet, baseline) = canary_state();
    let fresh = fresh_stamps();
    let report = canary::run(
        &root,
        &canary_driver(),
        &root.join("build/hm127-pins-probe"),
        &CanaryInputs {
            settings_captures: &[settings_capture(fresh.clone())],
            argv_captures: &[argv_capture(fresh)],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-pins",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect("a drifted run is still a successful run");
    assert!(
        report.drift,
        "the fresh Xcode moved past the baseline: {report:?}"
    );
    assert!(
        report
            .tool_drift
            .iter()
            .any(|row| row.tool == "xcode_version"),
        "the tool-output drift names the moved stamp"
    );
    assert!(
        report.sdk_drift.iter().any(|row| row.sdk == "iphoneos26.2"),
        "the SDK-structure drift names the appeared platform"
    );
    let out = std::env::temp_dir().join(format!("hm127-canary-post-{}", std::process::id()));
    let _ = fs::remove_dir_all(&out);
    let posted = report.post(&out).expect("the drifted report posts");
    assert!(
        posted.is_file(),
        "the JSON report posts: {}",
        posted.display()
    );
    assert!(
        out.join(canary::REPORT_MD).is_file(),
        "the human report posts"
    );
    assert!(
        out.join(canary::BASELINE_JSON).is_file(),
        "the next run's baseline posts"
    );
    let posted_json = fs::read_to_string(posted).expect("the report is readable");
    assert!(
        posted_json.contains("hbr-canary-report/v1"),
        "the posted report carries the schema"
    );
    // Non-blocking by construction: no gate runs the canary.
    let msrv = workspace_msrv(&root).expect("workspace MSRV resolves");
    for gate in gates(&msrv) {
        assert!(
            !gate.command_line().contains("canary"),
            "gate {} never runs the canary (report-only lane)",
            gate.id
        );
    }
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the honest-refusal half: no
/// fresh captures at all is an infra refusal (the oracles have nothing
/// to run), not an empty report pretending the toolchain did not move.
#[test]
fn a1_canary_refuses_without_fresh_captures() {
    println!("pin: {PIN_A1}");
    let root = repo_root();
    let (settings_ratchet, argv_ratchet, baseline) = canary_state();
    let error = canary::run(
        &root,
        &canary_driver(),
        &root.join("build/hm127-pins-probe"),
        &CanaryInputs {
            settings_captures: &[],
            argv_captures: &[],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-pins",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect_err("no captures refuses");
    match &error {
        xtask::error::XtaskError::Canary { check, detail } => {
            assert_eq!(check, "inputs");
            assert!(detail.contains("no fresh captures"), "{detail}");
        }
        other => panic!("expected the Canary refusal, got {other:?}"),
    }
}

/// HM-127 A2, quoted verbatim: "Capability probes classify new
/// toolchain features and the report lists unprobed ones." — the
/// classification half: every registered probe rides the driver seam and
/// lands a Present/Absent verdict, and the platform families the fresh
/// SDK inventory advertises outside the macOS lane land as Unprobed rows
/// (the report lists unprobed ones for human triage).
#[test]
fn a2_capability_probes_classify_and_list_unprobed() {
    println!("pin: {PIN_A2}");
    let root = repo_root();
    let (settings_ratchet, argv_ratchet, baseline) = canary_state();
    let fresh = fresh_stamps();
    let report = canary::run(
        &root,
        &canary_driver(),
        &root.join("build/hm127-pins-probe"),
        &CanaryInputs {
            settings_captures: &[settings_capture(fresh.clone())],
            argv_captures: &[argv_capture(fresh)],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-pins",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect("the canary run succeeds");
    for feature in [
        "metal-toolchain-component",
        "peregrine-linker",
        "keychain-security-cli",
    ] {
        let row = report
            .capabilities
            .iter()
            .find(|row| row.feature == feature)
            .unwrap_or_else(|| panic!("probe {feature} classified the toolchain"));
        assert_eq!(
            row.verdict,
            canary::CapabilityVerdict::Present,
            "the scripted probe answers for {feature}"
        );
    }
    let unprobed: Vec<&canary::CapabilityRow> = report
        .capabilities
        .iter()
        .filter(|row| row.verdict == canary::CapabilityVerdict::Unprobed)
        .collect();
    assert!(
        unprobed
            .iter()
            .any(|row| row.feature.starts_with("iphoneos")),
        "the iOS platform family is listed as unprobed: {:?}",
        unprobed
            .iter()
            .map(|row| row.feature.clone())
            .collect::<Vec<_>>()
    );
}

/// HM-127 A2, quoted verbatim: "Capability probes classify new
/// toolchain features and the report lists unprobed ones." — the absent
/// half: a probe whose scripted call fails lands Absent (the
/// classification never guesses from a missing tool), and the unprobed
/// listing never invents a probe it does not register.
#[test]
fn a2_failed_probe_classifies_absent() {
    println!("pin: {PIN_A2}");
    let failing = FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-showsdks"],
        ToolResponse::plain(
            0,
            b"macOS SDKs:\n    macOS 26.2                    -sdk macosx\n".to_vec(),
            Vec::new(),
        ),
    )]);
    let root = repo_root();
    let rows = canary::classify_capabilities(
        &failing,
        &root.join("build/hm127-pins-probe"),
        &[String::from("macosx")],
    )
    .expect("the classification runs");
    let metal = rows
        .iter()
        .find(|row| row.feature == "metal-toolchain-component")
        .expect("the metal probe is registered");
    assert_eq!(
        metal.verdict,
        canary::CapabilityVerdict::Absent,
        "a failing probe classifies absent, never present"
    );
    assert!(
        rows.iter()
            .all(|row| row.verdict != canary::CapabilityVerdict::Unprobed),
        "a macOS-only inventory lists nothing unprobed"
    );
}

/// HM-127 A3, quoted verbatim: "The version-gating table maps each
/// behavior to validated Xcode versions and doctor warns outside the
/// range." — the canary half: the report renders the real
/// `hbr-toolchain` table (one row per behavior, windows intact) and a
/// fresh Xcode outside a validated window flips the verdict to Outside
/// with the excluded behavior named; the doctor's warn half of this pin
/// lives in `crates/hbr-toolchain/tests/hm127_pins.rs`.
#[test]
fn a3_version_gate_rows_render_and_flip_outside() {
    println!("pin: {PIN_A3}");
    let table = hbr_toolchain::version_gate::VALIDATED_BEHAVIORS;
    let (rows, verdict) = canary::version_gates(&fresh_stamps());
    assert_eq!(rows.len(), table.len(), "every behavior row renders");
    for (row, gate) in rows.iter().zip(table.iter()) {
        assert_eq!(row.behavior, gate.behavior);
        assert_eq!(row.min, gate.min);
        assert_eq!(row.max, gate.max);
    }
    assert_eq!(
        verdict,
        canary::GateVerdict::Inside,
        "Xcode 26.2 is inside every validated window"
    );
    let beta = CaptureStamps {
        xcode_version: "Xcode 27.2".to_owned(),
        xcode_build: String::new(),
        sdk_version: String::new(),
    };
    let (_, verdict) = canary::version_gates(&beta);
    match verdict {
        canary::GateVerdict::Outside { behaviors } => {
            assert!(
                behaviors
                    .iter()
                    .any(|behavior| behavior == "pbxproj-synchronized-folders"),
                "the Xcode 27.2 beta excludes the synchronized-folder window: {behaviors:?}"
            );
        }
        other => panic!("the 27.2 beta is outside the range, got {other:?}"),
    }
}

/// The fixture canary run shared by the golden and negative pins: the
/// real oracle engines over the scripted newest-Xcode captures.
fn fixture_report() -> xtask::canary::DriftReport {
    let root = repo_root();
    let (settings_ratchet, argv_ratchet, baseline) = canary_state();
    let fresh = fresh_stamps();
    canary::run(
        &root,
        &canary_driver(),
        &root.join("build/hm127-pins-probe"),
        &CanaryInputs {
            settings_captures: &[settings_capture(fresh.clone())],
            argv_captures: &[argv_capture(fresh)],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-pins",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect("the fixture canary run succeeds")
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the golden half: the drift
/// report JSON and the human render are deterministic and pinned
/// (compare-or-update behind `HBR_UPDATE_GOLDENS`).
#[test]
fn a1_canary_drift_report_is_golden_pinned() {
    println!("pin: {PIN_A1}");
    let report = fixture_report();
    let golden_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens");
    let json_golden = golden_dir.join("hm127_canary_report_v1.json");
    hbr_fixtures::golden_check_pretty_json(
        &json_golden,
        &report.to_json_value(),
        hbr_fixtures::GoldenMode::from_env(),
    )
    .expect("the canary report JSON golden");
    let md_golden = golden_dir.join("hm127_canary_report_v1.md");
    hbr_fixtures::golden_check_str(&md_golden, &report.render_report_table())
        .expect("the canary report render golden");
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the baseline handoff half: the
/// nightly workflow restores the previous run's baseline from its cache
/// and passes it back, and stages the fresh baseline into the cache path
/// (a job that never feeds the baseline forward reports every run as a
/// fresh bootstrap). The lane stays report-only (`continue-on-error`).
#[test]
fn a1_canary_workflow_round_trips_the_baseline() {
    println!("pin: {PIN_A1}");
    let workflow = fs::read_to_string(repo_root().join(".github/workflows/canary.yml"))
        .expect("the canary workflow exists");
    assert!(
        workflow.contains("continue-on-error: true"),
        "the lane never fails the main pipeline"
    );
    assert!(
        workflow.contains("path: canary-state"),
        "the cache restores the baseline state dir"
    );
    assert!(
        workflow.contains("--baseline canary-state/canary-baseline.json"),
        "the run compares against the restored baseline"
    );
    assert!(
        workflow
            .contains("cp canary-report/canary-baseline.json canary-state/canary-baseline.json"),
        "the fresh baseline is staged into the cache path"
    );
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the fail-closed half: a
/// missing, malformed, wrong-schema or hostile baseline refuses instead
/// of silently bootstrapping; a hostile SDK inventory entry refuses
/// instead of becoming a report/baseline key.
#[test]
fn a1_canary_refuses_bad_baselines_and_hostile_sdk_entries() {
    println!("pin: {PIN_A1}");
    let scratch = std::env::temp_dir().join(format!("hm127-baseline-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).expect("scratch dir");

    let missing = scratch.join("missing.json");
    assert!(
        matches!(
            canary::load_baseline(&missing),
            Err(xtask::error::XtaskError::RepoFile { .. })
        ),
        "a missing baseline is a RepoFile refusal"
    );

    let malformed = scratch.join("malformed.json");
    fs::write(&malformed, b"{not json").expect("malformed written");
    assert!(matches!(
        canary::load_baseline(&malformed),
        Err(xtask::error::XtaskError::Canary { check, .. }) if check == "inputs"
    ));

    let wrong_schema = scratch.join("schema.json");
    fs::write(
        &wrong_schema,
        r#"{"schema":"other","stamps":{"xcode_version":"Xcode 26.1","xcode_build":"20B71","sdk_version":"26.1"},"sdks":["macosx"]}"#,
    )
    .expect("schema baseline written");
    assert!(matches!(
        canary::load_baseline(&wrong_schema),
        Err(xtask::error::XtaskError::Canary { check, .. }) if check == "inputs"
    ));

    let hostile = scratch.join("hostile.json");
    fs::write(
        &hostile,
        r#"{"schema":"hbr-canary-baseline-v1","stamps":{"xcode_version":"Xcode 26.1","xcode_build":"20B71","sdk_version":"26.1"},"sdks":["../../etc/passwd"]}"#,
    )
    .expect("hostile baseline written");
    assert!(matches!(
        canary::load_baseline(&hostile),
        Err(xtask::error::XtaskError::Canary { check, .. }) if check == "inputs"
    ));

    let root = repo_root();
    let (settings_ratchet, argv_ratchet, baseline) = canary_state();
    let fresh = fresh_stamps();
    let hostile_driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["xcodebuild", "-showsdks"],
            ToolResponse::plain(
                0,
                b"macOS SDKs:\n    macOS 26.2 -sdk ../escape\n".to_vec(),
                Vec::new(),
            ),
        ),
        ScriptStep::new(
            &["metal", "--version"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
        ScriptStep::new(
            &["pgr", "--version"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
        ScriptStep::new(
            &["security", "-h"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
    ]);
    let error = canary::run(
        &root,
        &hostile_driver,
        &root.join("build/hm127-pins-probe"),
        &CanaryInputs {
            settings_captures: &[settings_capture(fresh.clone())],
            argv_captures: &[argv_capture(fresh)],
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-pins",
            baseline_stamps: &baseline.stamps,
            baseline_sdks: &baseline.sdks,
        },
    )
    .expect_err("a hostile SDK entry refuses the run");
    match error {
        xtask::error::XtaskError::Canary { check, detail } => {
            assert_eq!(check, "sdk-inventory");
            assert!(detail.contains("unsafe SDK entry"), "{detail}");
        }
        other => panic!("expected the Canary refusal, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&scratch);
}

/// HM-127 A1, quoted verbatim: "The canary job runs the settings and
/// argv oracles against the newest Xcode and posts a drift report
/// without failing the main pipeline." — the T3 proof body: on a real
/// macOS host the REAL `RealDriver` answers the SDK inventory and the
/// capability probes, and the two real oracle engines run over the
/// checked-in captures. `#[ignore]` + the `corpus` feature gate (A.12):
/// never a session gate, run explicitly on a macOS host.
#[cfg(feature = "corpus")]
#[test]
#[ignore = "T3: needs a macOS host with Xcode (HM-127 canary against the real toolchain)"]
fn t3_real_xcode_canary_probe_on_the_host() {
    println!("pin: {PIN_A1}");
    let root = repo_root();
    let settings_captures =
        oracle::load_captures(&root.join(oracle::DEFAULT_CAPTURES_DIR)).expect("settings captures");
    let argv_captures = argv_oracle::load_captures(&root.join(argv_oracle::DEFAULT_CAPTURES_DIR))
        .expect("argv captures");
    let settings_ratchet =
        oracle::load_ratchet(&root.join(oracle::DEFAULT_RATCHET)).expect("settings ratchet");
    let argv_ratchet =
        argv_oracle::load_ratchet(&root.join(argv_oracle::DEFAULT_RATCHET)).expect("argv ratchet");
    let driver = hbr_exec::RealDriver::new();
    let tmp = std::env::temp_dir().join(format!("hm127-t3-probe-{}", std::process::id()));
    let baseline_sdks =
        canary::capture_sdk_inventory(&driver, &tmp).expect("the real xcodebuild answers");
    let baseline_stamps = settings_captures.first().map_or_else(
        || argv_captures[0].stamps.clone(),
        |capture| capture.stamps.clone(),
    );
    let report = canary::run(
        &root,
        &driver,
        &tmp,
        &CanaryInputs {
            settings_captures: &settings_captures,
            argv_captures: &argv_captures,
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: "hm127-t3",
            baseline_stamps: &baseline_stamps,
            baseline_sdks: &baseline_sdks,
        },
    )
    .expect("the real canary run succeeds");
    println!("{}", report.render_report_table());
    assert_eq!(report.schema, canary::REPORT_SCHEMA);
    assert!(
        !report.fresh_sdks.is_empty(),
        "the real SDK inventory probe returned entries"
    );
    assert!(
        !report.capabilities.is_empty(),
        "the registered probes classified the real toolchain"
    );
}
