//! HM-39 — Differential oracle I: build settings parity with xcodebuild
//! (`milestones/HM-39.md`). The acceptance pins are quoted verbatim in
//! the comments above the tests that encode them (ROADMAP section C.1
//! step 4, ARCHITECTURE A.12 testing tiers).
//!
//! The oracle machinery (`xtask::oracle`) is pinned here over the real
//! seams: the checked-in `tools/oracle/tuples.toml` tuple manifest, the
//! parity engine that compares the `hbr-model` resolution of the pinned
//! `SwiftPM` sample against recorded `xcodebuild -showBuildSettings
//! -json` captures (T2: the captures are scripted fixtures — the real
//! capture path runs on the nightly macOS job, which the workflow
//! assertions pin), the shrink-only ratchet file, and the golden report.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use hbr_fixtures::{GoldenMode, golden_check_pretty_json};
use xtask::oracle::{
    self, CAPTURE_SCHEMA, Capture, NO_XCODEBUILD_REFUSAL, Ratchet, TUPLES_SCHEMA, Tuple,
};

/// HM-39 A1, quoted verbatim:
/// "For every captured tuple, resolved values equal the oracle for all \
/// non-allowlisted keys, or the key is listed in the ratchet file."
const PIN_A1: &str = "For every captured tuple, resolved values equal the \
oracle for all non-allowlisted keys, or the key is listed in the ratchet \
file.";

/// HM-39 A2, quoted verbatim:
/// "The ratchet file can only shrink: CI fails when a previously matching \
/// key regresses."
const PIN_A2: &str = "The ratchet file can only shrink: CI fails when a \
previously matching key regresses.";

/// HM-39 A3, quoted verbatim:
/// "Captures record Xcode version, build number and SDK version and \
/// refresh with one command."
const PIN_A3: &str = "Captures record Xcode version, build number and SDK \
version and refresh with one command.";

/// The repository root: this test lives at `xtask/tests/`, so the
/// workspace root is one level up from the crate manifest's parent.
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// A fresh scratch directory rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xtask-hm39-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The scripted runner seam (HM-07 A1): every spawn the oracle commands
/// make is answered here — the `rustc` host probe, the `xcodebuild
/// -version` stamp probe and the `xcodebuild -showBuildSettings -json`
/// capture — so the T2 pins exercise the real orchestration without a
/// real toolchain (the real capture runs on the macOS job, A3).
struct Script {
    /// What the `xcodebuild -version` probe answers (`Err` = the tool is
    /// missing — the honest Linux refusal path).
    xcodebuild_version: Result<&'static str, ()>,
    /// The `xcodebuild -showBuildSettings -json` stdout per tuple id.
    show_build_settings: BTreeMap<String, &'static str>,
}

/// The fake Xcode stamp report (obviously-fake fixture data, the corpus
/// test's `FAKE_XCODE` pattern: the run records whatever the real
/// `xcodebuild -version` prints on macOS).
const FAKE_XCODE_VERSION: &str = "Xcode 99.0\nBuild version 99F1000\n";

/// The fake `xcodebuild -showBuildSettings -json` answer for the sample
/// tuple: the array-of-targets shape the real tool prints, one object per
/// target carrying the `buildSettings` dict, `SDK_VERSION` included (A3).
const FAKE_SHOW_BUILD_SETTINGS: &str = r#"[
  {
    "target" : "HelloApp",
    "buildSettings" : {
      "SDK_VERSION" : "99.0",
      "MACOSX_DEPLOYMENT_TARGET" : "13.0",
      "PRODUCT_NAME" : "HelloApp",
      "SWIFT_VERSION" : "5.9",
      "BUILT_PRODUCTS_DIR" : "/absolute/host/path/derived/Debug",
      "OTHER_SWIFT_FLAGS" : "-enable-testing"
    }
  }
]"#;

impl Script {
    /// The macOS-capture script: both probes answer, the capture returns
    /// the fake settings for every tuple.
    fn macos() -> Script {
        Script {
            xcodebuild_version: Ok(FAKE_XCODE_VERSION),
            show_build_settings: BTreeMap::from([
                (
                    String::from("hello-macos-app-debug"),
                    FAKE_SHOW_BUILD_SETTINGS,
                ),
                (
                    String::from("hello-macos-app-release"),
                    FAKE_SHOW_BUILD_SETTINGS,
                ),
            ]),
        }
    }

    /// The Linux script: no `xcodebuild` (the honest refusal path).
    fn linux() -> Script {
        Script {
            xcodebuild_version: Err(()),
            show_build_settings: BTreeMap::new(),
        }
    }
}

/// The scripted runner over a [`Script`]'s answers.
fn script_runner(script: &Script) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    move |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let argv = &request.argv;
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            if argv.iter().any(|arg| arg == "-showBuildSettings") {
                // The tuple id rides the request tag (`capture-<id>`).
                let id = request.tag.strip_prefix("capture-").unwrap_or("");
                let answer = script.show_build_settings.get(id).copied().unwrap_or("[]");
                return Ok(ToolResponse::plain(0, answer, ""));
            }
            return match script.xcodebuild_version {
                Ok(report) => Ok(ToolResponse::plain(0, report, "")),
                Err(()) => Ok(ToolResponse::plain(
                    127,
                    "",
                    "xcodebuild: command not found",
                )),
            };
        }
        Ok(ToolResponse::plain(0, "", ""))
    }
}

/// Writes one capture file into `captures_dir` with the given stamps and
/// settings (the T2 fixture: FakeDriver-tier evidence, never a checked-in
/// fake of a real run).
fn write_capture(
    captures_dir: &Path,
    tuple_id: &str,
    target: &str,
    configuration: &str,
    stamps_json: &str,
    settings_json: &str,
) {
    let template = concat!(
        r#"{"schema":"{schema}","#,
        r#""tuple":{"id":"{id}","project":"examples/hello-macos","#,
        r#""target":"{target}","configuration":"{configuration}","sdk":"macosx"},"#,
        r#""stamps":{stamps},"#,
        r#""build_settings":{settings}}"#
    );
    let text = template
        .replace("{schema}", CAPTURE_SCHEMA)
        .replace("{id}", tuple_id)
        .replace("{target}", target)
        .replace("{configuration}", configuration)
        .replace("{stamps}", stamps_json)
        .replace("{settings}", settings_json);
    std::fs::create_dir_all(captures_dir).expect("captures dir is creatable");
    std::fs::write(captures_dir.join(format!("{tuple_id}.json")), text)
        .expect("capture fixture is writable");
}

/// The stamps of an honest (scripted) capture: version, build, SDK (A3).
const FAKE_STAMPS: &str =
    r#"{"xcode_version":"Xcode 99.0","xcode_build":"99F1000","sdk_version":"99.0"}"#;

/// The sample tuple's captured settings: two keys ours matches
/// (`MACOSX_DEPLOYMENT_TARGET` "13.0" and `PRODUCT_NAME` `HelloApp`), one
/// allowlisted absolute host path (`BUILT_PRODUCTS_DIR`, never compared),
/// one value-formatting mismatch (`SWIFT_VERSION`: the toolchain reports
/// "5.0", ours resolves "5" from the tools version) and two keys ours
/// does not define at all (`SDK_VERSION` — the model carries no SDK
/// identity yet — and `OTHER_SWIFT_FLAGS`, which the SwiftPM-generated
/// project sets).
fn sample_capture_settings() -> &'static str {
    r#"{"SDK_VERSION":"99.0","MACOSX_DEPLOYMENT_TARGET":"13.0","PRODUCT_NAME":"HelloApp","SWIFT_VERSION":"5.0","BUILT_PRODUCTS_DIR":"/absolute/host/path/derived/Debug","OTHER_SWIFT_FLAGS":"-enable-testing"}"#
}

/// HM-39 A1, quoted verbatim (see [`PIN_A1`]): for every captured tuple,
/// resolved values equal the oracle for all non-allowlisted keys, or the
/// key is listed in the ratchet file. The engine classifies every
/// captured key of the pinned sample's capture — match, allowlisted,
/// ratcheted or regression — and the parity verdict fails exactly on the
/// non-allowlisted, non-ratcheted mismatches.
#[test]
fn a1_every_captured_tuple_matches_the_oracle_outside_the_allowlist_or_is_ratcheted() {
    println!("pin: {PIN_A1}");

    let captures_dir = scratch("a1-captures");
    write_capture(
        &captures_dir,
        "hello-macos-app-debug",
        "HelloApp",
        "Debug",
        FAKE_STAMPS,
        sample_capture_settings(),
    );
    let captures = oracle::load_captures(&captures_dir).expect("the fixture capture parses");
    assert_eq!(captures.len(), 1, "one captured tuple");

    // The parity engine resolves the same tuple through the real model
    // seam (the sample package, lowered and composed through the
    // canonical stack) and classifies every captured key.
    let resolved = oracle::resolve_tuple_settings(repo_root().as_path(), &captures[0])
        .expect("the sample tuple resolves through the model");
    assert_eq!(
        resolved.get("PRODUCT_NAME").map(String::as_str),
        Some("HelloApp"),
        "the real resolution of the sample target"
    );

    // A regression (a non-allowlisted mismatch no ratchet entry covers)
    // fails parity: SWIFT_VERSION, SDK_VERSION and OTHER_SWIFT_FLAGS are
    // all uncovered mismatches; the empty ratchet covers none of them.
    let empty_ratchet = Ratchet::default();
    let report = oracle::diff(&captures, &empty_ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    assert!(
        !report.parity,
        "an unexplained mismatch fails parity (pin A1)"
    );
    let unexplained_keys: Vec<(&str, &str)> = report
        .regressions
        .iter()
        .map(|finding| (finding.tuple.as_str(), finding.key.as_str()))
        .collect();
    assert!(
        unexplained_keys.contains(&("hello-macos-app-debug", "SWIFT_VERSION")),
        "the plain mismatch is unexplained: {unexplained_keys:?}"
    );
    assert!(
        unexplained_keys.contains(&("hello-macos-app-debug", "SDK_VERSION")),
        "the ours-undefined SDK identity is unexplained: {unexplained_keys:?}"
    );
    assert!(
        unexplained_keys.contains(&("hello-macos-app-debug", "OTHER_SWIFT_FLAGS")),
        "the ours-undefined flag set is unexplained: {unexplained_keys:?}"
    );
    assert_eq!(
        report.allowlisted, 1,
        "BUILT_PRODUCTS_DIR is allowlisted and never compared"
    );

    // With those three keys ratcheted, parity holds (A1's "or the key is
    // listed in the ratchet file" branch).
    let mut ratchet = Ratchet::default();
    ratchet.ratchet(
        "hello-macos-app-debug",
        ["SWIFT_VERSION", "SDK_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let report = oracle::diff(&captures, &ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    assert!(report.parity, "ratcheted mismatches hold parity (pin A1)");
    assert_eq!(report.regressions.len(), 0);
    assert_eq!(
        report.ratcheted, 3,
        "all three ratcheted keys count as covered"
    );
    assert_eq!(
        report.coverage_percent, 40,
        "two of five compared keys match (MACOSX_DEPLOYMENT_TARGET, PRODUCT_NAME)"
    );
}

/// HM-39 A1, quoted verbatim (see [`PIN_A1`]): the checked-in T2
/// enforcement — the recorded captures under `tools/oracle/captures/`
/// against the seeded shrink-only `tools/oracle/ratchet.json` hold
/// parity with the real `hbr-model` resolution on any host (Linux
/// included), with the exact measured classification counts. The
/// checked-in captures also carry the three A3 stamps.
#[test]
fn a1_the_checked_in_captures_and_seeded_ratchet_hold_parity() {
    println!("pin: {PIN_A1}");
    let captures =
        oracle::load_captures(&repo_root().join("tools/oracle/captures")).expect("captures parse");
    assert_eq!(captures.len(), 2, "both pinned tuples are captured");
    for capture in &captures {
        assert!(
            !capture.stamps.xcode_version.trim().is_empty()
                && !capture.stamps.xcode_build.trim().is_empty()
                && !capture.stamps.sdk_version.trim().is_empty(),
            "the checked-in capture {} records all three A3 stamps",
            capture.tuple.id
        );
    }
    let ratchet = oracle::load_ratchet(&repo_root().join("tools/oracle/ratchet.json"))
        .expect("the seeded ratchet parses");
    let report = oracle::diff(&captures, &ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    assert!(
        report.parity,
        "the checked-in captures hold parity: {:?}",
        report.regressions.first()
    );
    assert_eq!(report.tuples_checked, 2);
    assert_eq!(report.keys_compared, 840);
    assert_eq!(report.matched, 36);
    assert_eq!(report.ratcheted, 804);
    assert_eq!(report.allowlisted, 244);
    assert_eq!(report.regressions.len(), 0);
    assert_eq!(report.coverage_percent, 4);
    assert!(
        report.improvements.is_empty(),
        "the seeded ratchet carries no stale entry: {:?}",
        report.improvements
    );
    for row in &report.tuples {
        assert_eq!(row.keys_compared, 420, "{} compared keys", row.tuple);
        assert_eq!(row.matched, 18, "{} matched keys", row.tuple);
        assert_eq!(row.ratcheted, 402, "{} ratcheted keys", row.tuple);
        assert_eq!(row.allowlisted, 122, "{} allowlisted keys", row.tuple);
    }
}

/// The scope's allowlist of intentionally different hermetic keys: every
/// captured value that carries a host absolute path (checkout, Xcode or
/// per-user temp root) and the user/owner-name keys are allowlisted and
/// never compared.
#[test]
fn the_allowlist_covers_every_host_dependent_captured_key() {
    let captures =
        oracle::load_captures(&repo_root().join("tools/oracle/captures")).expect("captures parse");
    for capture in &captures {
        for (key, value) in &capture.build_settings {
            let host_dependent = value.contains("/Users/")
                || value.contains("/Applications/")
                || value.contains("/var/folders/");
            if host_dependent {
                assert!(
                    oracle::is_allowlisted(key),
                    "{key} carries a host path and must be allowlisted: {value}"
                );
            }
        }
    }
    for key in [
        "HOME",
        "USER",
        "ALTERNATE_OWNER",
        "INSTALL_OWNER",
        "VERSION_INFO_BUILDER",
    ] {
        assert!(oracle::is_allowlisted(key), "{key} names the host user");
    }
}

/// HM-39 A2, quoted verbatim (see [`PIN_A2`]): against the checked-in
/// captures and the seeded ratchet, a previously matching key
/// (`PRODUCT_NAME`, absent from the ratchet) that regresses fails
/// parity — the ratchet covers only the known mismatches, never a key
/// that matched.
#[test]
fn a2_a_checked_in_matching_key_that_regresses_fails_parity() {
    println!("pin: {PIN_A2}");
    let mut captures =
        oracle::load_captures(&repo_root().join("tools/oracle/captures")).expect("captures parse");
    let debug = captures
        .iter_mut()
        .find(|capture| capture.tuple.id == "hello-pbxproj-app-debug")
        .expect("the debug capture is checked in");
    debug
        .build_settings
        .insert("PRODUCT_NAME".to_owned(), "Regressed".to_owned());
    let ratchet = oracle::load_ratchet(&repo_root().join("tools/oracle/ratchet.json"))
        .expect("the seeded ratchet parses");
    let report = oracle::diff(&captures, &ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    assert!(
        !report.parity,
        "a previously matching key regressing fails CI (pin A2)"
    );
    assert_eq!(report.regressions.len(), 1, "only PRODUCT_NAME regressed");
    assert_eq!(report.regressions[0].key, "PRODUCT_NAME");
    assert_eq!(report.regressions[0].tuple, "hello-pbxproj-app-debug");
}

/// A helper for the A2 tests: the sample capture (two matches, one
/// allowlisted key, three mismatches) loaded from a scratch directory.
fn sample_captures(label: &str) -> Vec<Capture> {
    let captures_dir = scratch(label);
    write_capture(
        &captures_dir,
        "hello-macos-app-debug",
        "HelloApp",
        "Debug",
        FAKE_STAMPS,
        sample_capture_settings(),
    );
    oracle::load_captures(&captures_dir).expect("the fixture capture parses")
}

/// HM-39 A2, quoted verbatim (see [`PIN_A2`]): the ratchet file can only
/// shrink — CI fails when a previously matching key regresses. A key
/// absent from the ratchet that now mismatches is a regression the
/// report fails on: with ONLY `SDK_VERSION` and `OTHER_SWIFT_FLAGS`
/// ratcheted, the `SWIFT_VERSION` mismatch is not covered — it was
/// matching when the ratchet was last refreshed (a matching key is never
/// a ratchet entry) — so it is a regression and CI fails.
#[test]
fn a2_ci_fails_when_a_previously_matching_key_regresses() {
    println!("pin: {PIN_A2}");
    let captures = sample_captures("a2-captures");
    let mut ratchet = Ratchet::default();
    ratchet.ratchet(
        "hello-macos-app-debug",
        ["SDK_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let report = oracle::diff(&captures, &ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    assert!(
        !report.parity,
        "a previously matching key regressing fails CI (pin A2)"
    );
    assert_eq!(
        report.regressions.len(),
        1,
        "the SWIFT_VERSION regression is the only failure"
    );
    assert_eq!(report.regressions[0].key, "SWIFT_VERSION");
}

/// HM-39 A2, continued (see [`PIN_A2`]): a ratcheted key that now matches
/// is an improvement — when the oracle catches up (here: the capture
/// reports `SWIFT_VERSION` "5", the value ours resolves from the tools
/// version) the refresh shrinks the file, never grows it.
#[test]
fn a2_a_ratcheted_key_that_now_matches_is_an_improvement() {
    println!("pin: {PIN_A2}");
    let improved_captures_dir = scratch("a2-improved");
    write_capture(
        &improved_captures_dir,
        "hello-macos-app-debug",
        "HelloApp",
        "Debug",
        FAKE_STAMPS,
        r#"{"SDK_VERSION":"99.0","MACOSX_DEPLOYMENT_TARGET":"13.0","PRODUCT_NAME":"HelloApp","SWIFT_VERSION":"5","BUILT_PRODUCTS_DIR":"/absolute/host/path/derived/Debug","OTHER_SWIFT_FLAGS":"-enable-testing"}"#,
    );
    let improved =
        oracle::load_captures(&improved_captures_dir).expect("the improved capture parses");
    let mut catch_up_ratchet = Ratchet::default();
    catch_up_ratchet.ratchet(
        "hello-macos-app-debug",
        ["SWIFT_VERSION", "SDK_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let report = oracle::diff(&improved, &catch_up_ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    assert_eq!(
        report.improvements.len(),
        1,
        "SWIFT_VERSION now matches (the fixture aligns it): {:?}",
        report.improvements
    );
    assert_eq!(report.improvements[0].key, "SWIFT_VERSION");
}

/// HM-39 A2, continued (see [`PIN_A2`]): the one-command refresh shrinks
/// the ratchet file on disk and never adds an entry — the file starts
/// with `MACOSX_DEPLOYMENT_TARGET` accepted (the scripted capture's value
/// now matches ours — the old ratchet entry is stale), the refresh
/// removes it, and the fresh unexplained mismatches (`SDK_VERSION`,
/// `SWIFT_VERSION`) never appear in the rewritten file.
#[test]
fn a2_the_refresh_shrinks_the_ratchet_file_and_never_grows_it() {
    println!("pin: {PIN_A2}");
    let tuples = scratch("a2-refresh");
    std::fs::write(
        tuples.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    std::fs::write(
        tuples.join("ratchet.json"),
        concat!(
            "{\n",
            "  \"schema\": \"settings-oracle-ratchet-v1\",\n",
            "  \"tuples\": {\n",
            "    \"hello-macos-app-debug\": [\n",
            "      \"MACOSX_DEPLOYMENT_TARGET\"\n",
            "    ]\n",
            "  }\n",
            "}\n"
        ),
    )
    .expect("the ratchet fixture is writable");
    let captures_dir = tuples.join("captures");
    let script = Script::macos();
    let verdict = oracle::refresh(
        repo_root().as_path(),
        Some(&tuples.join("tuples.toml")),
        Some(&captures_dir),
        Some(&tuples.join("ratchet.json")),
        &mut script_runner(&script),
    )
    .expect("the scripted refresh runs");
    assert!(
        verdict.captures_written.len() == 1,
        "the tuple captured: {:?}",
        verdict.captures_written
    );
    let saved = std::fs::read_to_string(tuples.join("ratchet.json"))
        .expect("the refresh saved the shrunk ratchet");
    let saved: serde_json::Value = serde_json::from_str(&saved).expect("the ratchet file is JSON");
    let entries = &saved["tuples"]["hello-macos-app-debug"];
    assert!(
        entries.as_array().is_none_or(|keys| {
            !keys
                .iter()
                .any(|key| key.as_str() == Some("MACOSX_DEPLOYMENT_TARGET"))
        }),
        "the refresh removed the now-matching key: {saved}"
    );
    assert!(
        entries
            .as_array()
            .is_none_or(|keys| { !keys.iter().any(|key| key.as_str() == Some("SWIFT_VERSION")) }),
        "the refresh never adds an entry for a fresh mismatch: {saved}"
    );
}

/// HM-39 A3, quoted verbatim (see [`PIN_A3`]): captures record Xcode
/// version, build number and SDK version and refresh with one command.
/// The capture parser refuses any capture missing one of the three
/// stamps; the scripted refresh records all three (version and build
/// from the `xcodebuild -version` probe, the SDK version from the
/// capture's own resolved `SDK_VERSION`); the nightly macOS workflow
/// carries the one refresh command and the diff; and a Linux host
/// without `xcodebuild` refuses honestly.
#[test]
fn a3_captures_record_xcode_build_and_sdk_versions_and_refresh_with_one_command() {
    println!("pin: {PIN_A3}");

    // (a) The capture parser refuses missing stamps, fail closed.
    let missing_build = r#"{"schema":"settings-oracle-capture-v1","tuple":{"id":"t","project":"examples/hello-macos","target":"HelloApp","configuration":"Debug","sdk":"macosx"},"stamps":{"xcode_version":"Xcode 99.0","sdk_version":"99.0"},"build_settings":{}}"#;
    let error = oracle::parse_capture(missing_build).expect_err("a missing build stamp fails");
    assert!(
        error.diagnostic().message().contains("xcode_build"),
        "the diagnostic names the missing stamp: {}",
        error.diagnostic().message()
    );
    let missing_sdk = r#"{"schema":"settings-oracle-capture-v1","tuple":{"id":"t","project":"examples/hello-macos","target":"HelloApp","configuration":"Debug","sdk":"macosx"},"stamps":{"xcode_version":"Xcode 99.0","xcode_build":"99F1000"},"build_settings":{}}"#;
    let error = oracle::parse_capture(missing_sdk).expect_err("a missing SDK stamp fails");
    assert!(
        error.diagnostic().message().contains("sdk_version"),
        "the diagnostic names the missing stamp: {}",
        error.diagnostic().message()
    );

    // (b) The scripted refresh records all three stamps in the written
    // capture (version and build from the probe, SDK from the capture's
    // resolved SDK_VERSION).
    let tuples = scratch("a3-refresh");
    std::fs::write(
        tuples.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    let captures_dir = tuples.join("captures");
    let script = Script::macos();
    let verdict = oracle::refresh(
        repo_root().as_path(),
        Some(&tuples.join("tuples.toml")),
        Some(&captures_dir),
        Some(&tuples.join("ratchet.json")),
        &mut script_runner(&script),
    )
    .expect("the scripted refresh runs");
    assert_eq!(verdict.xcode_version, "Xcode 99.0");
    assert_eq!(verdict.xcode_build, "99F1000");
    assert_eq!(verdict.sdk_version, "99.0");
    let written = std::fs::read_to_string(captures_dir.join("hello-macos-app-debug.json"))
        .expect("the refresh wrote the capture");
    let capture = oracle::parse_capture(&written).expect("the written capture re-parses");
    assert_eq!(capture.stamps.xcode_version, "Xcode 99.0");
    assert_eq!(capture.stamps.xcode_build, "99F1000");
    assert_eq!(capture.stamps.sdk_version, "99.0");

    // (c) One command: the nightly macOS workflow carries the refresh
    // and the diff; the session gates never invoke the oracle (the
    // captures do not exist on Linux and the parity run is
    // macOS-CI-only, the corpus A1 pattern).
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/macos.yml"))
        .expect("the macOS workflow exists");
    assert!(
        workflow.contains("oracle refresh"),
        "the workflow runs the one-command refresh: {workflow}"
    );
    assert!(
        workflow.contains("oracle diff"),
        "the workflow enforces the parity diff over the fresh captures"
    );
    for gate in xtask::gates::gates("1.90") {
        assert!(
            !gate.command_line().contains("oracle"),
            "session gate {} must not invoke the oracle",
            gate.id
        );
    }

    // (d) A host without xcodebuild refuses honestly: no captures, no
    // ratchet writes, the refusal names the reason.
    let tuples = scratch("a3-refused");
    std::fs::write(
        tuples.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    let script = Script::linux();
    let verdict = oracle::refresh(
        repo_root().as_path(),
        Some(&tuples.join("tuples.toml")),
        Some(&tuples.join("captures")),
        Some(&tuples.join("ratchet.json")),
        &mut script_runner(&script),
    )
    .expect("the refusal is a verdict, not an error");
    assert!(verdict.refused, "a host without xcodebuild refuses");
    assert!(
        verdict.refusal_reason.contains(NO_XCODEBUILD_REFUSAL),
        "the refusal names the honest reason: {}",
        verdict.refusal_reason
    );
    assert!(
        !tuples.join("captures").exists(),
        "a refused refresh writes no captures"
    );
}

/// The T2 orchestration over the pinned sample: the checked-in tuple
/// manifest validates, the scripted capture is written with the
/// golden-pinned shape, and the report the engine produces over the real
/// model resolution is golden-pinned (the corpus test's golden pattern).
#[test]
fn t2_the_orchestration_over_the_pinned_sample_is_golden_pinned() {
    let tuples_path = repo_root().join("tools/oracle/tuples.toml");
    let tuples = oracle::load_tuples(repo_root().as_path(), &tuples_path)
        .expect("the checked-in tuples validate");
    assert!(
        tuples
            .iter()
            .any(|tuple: &Tuple| tuple.id == "hello-pbxproj-app-debug"),
        "the sample tuple is checked in: {:?}",
        tuples
            .iter()
            .map(|tuple| tuple.id.as_str())
            .collect::<Vec<_>>()
    );

    // The capture file the refresh writes (scripted stamps) is
    // golden-pinned: the schema, the tuple block and the stamps fields
    // are the A3 contract.
    let capture = Capture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: xtask::oracle::Tuple {
            id: "hello-macos-app-debug".to_owned(),
            project: "examples/hello-macos".to_owned(),
            target: "HelloApp".to_owned(),
            configuration: "Debug".to_owned(),
            sdk: "macosx".to_owned(),
            destination: None,
        },
        stamps: xtask::oracle::CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        build_settings: BTreeMap::from([
            ("PRODUCT_NAME".to_owned(), "HelloApp".to_owned()),
            ("SDK_VERSION".to_owned(), "99.0".to_owned()),
        ]),
    };
    let golden = repo_root().join("xtask/tests/goldens/hm39_capture_v1.json");
    golden_check_pretty_json(&golden, &capture.to_json_value(), GoldenMode::from_env())
        .expect("the capture golden");

    // The parity report over the scripted fixture capture and the real
    // model resolution of the sample is golden-pinned: the classification
    // (match / ratcheted / allowlisted / regression) is the A1 contract.
    let captures_dir = scratch("t2-golden");
    write_capture(
        &captures_dir,
        "hello-macos-app-debug",
        "HelloApp",
        "Debug",
        FAKE_STAMPS,
        sample_capture_settings(),
    );
    let captures = oracle::load_captures(&captures_dir).expect("the fixture capture parses");
    let mut ratchet = Ratchet::default();
    ratchet.ratchet(
        "hello-macos-app-debug",
        ["SWIFT_VERSION", "SDK_VERSION", "OTHER_SWIFT_FLAGS"],
    );
    let report = oracle::diff(&captures, &ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(repo_root().as_path(), capture)
    })
    .expect("the diff runs");
    let golden = repo_root().join("xtask/tests/goldens/hm39_oracle_report_v1.json");
    golden_check_pretty_json(&golden, &report.to_json_value(), GoldenMode::from_env())
        .expect("the report golden");
    assert!(report.parity, "the ratcheted report holds parity");

    // The human table carries one row per tuple (the scope's "prints a
    // table and coverage percentage"); the key-level detail is the JSON
    // report's, pinned by the golden above.
    let table = oracle::render_report_table(&report);
    assert!(table.contains("hello-macos-app-debug"));
    assert!(table.contains("coverage"), "the table prints the coverage");
    assert!(
        table.contains("parity: ok"),
        "the table states the A1 verdict"
    );
    assert_eq!(report.tuples.len(), 1);
    assert_eq!(report.tuples[0].keys_compared, 5);
    assert_eq!(report.tuples[0].matched, 2);
    assert_eq!(report.tuples[0].ratcheted, 3);
    assert_eq!(report.tuples[0].allowlisted, 1);
}

/// Unparsable inputs fail closed with typed diagnostics: a foreign
/// capture schema, a capture naming a target the project does not carry,
/// and an unknown tuple in the ratchet file.
#[test]
fn unparsable_inputs_fail_closed() {
    let foreign = r#"{"schema":"settings-oracle-capture-v9","tuple":{"id":"t","project":"p","target":"T","configuration":"Debug","sdk":"macosx"},"stamps":{"xcode_version":"x","xcode_build":"b","sdk_version":"s"},"build_settings":{}}"#;
    let error = oracle::parse_capture(foreign).expect_err("a foreign schema fails");
    assert!(
        error.diagnostic().message().contains("schema"),
        "the diagnostic names the schema: {}",
        error.diagnostic().message()
    );

    // The resolution refuses a tuple whose target the package does not
    // carry (fail closed, the target named).
    let captures_dir = scratch("fail-closed");
    write_capture(
        &captures_dir,
        "ghost-target",
        "Ghost",
        "Debug",
        FAKE_STAMPS,
        r#"{"PRODUCT_NAME":"Ghost"}"#,
    );
    let captures = oracle::load_captures(&captures_dir).expect("the fixture capture parses");
    let error = oracle::resolve_tuple_settings(repo_root().as_path(), &captures[0])
        .expect_err("a ghost target refuses");
    assert!(
        error.diagnostic().message().contains("Ghost"),
        "the diagnostic names the unknown target: {}",
        error.diagnostic().message()
    );

    // An empty captures directory refuses honestly (no vacuous parity
    // pass over zero captures).
    let empty = scratch("empty-captures");
    let error = oracle::load_captures(&empty)
        .expect_err("an empty captures directory is an error, not a vacuous pass");
    assert!(
        error.diagnostic().message().contains("oracle refresh"),
        "the error points at the one-command refresh: {}",
        error.diagnostic().message()
    );
}

/// The tuple manifest validates like the corpus manifest: the schema
/// header, unique ids and the required (project, target, configuration,
/// sdk) fields; an unpinned tuple fails with a diagnostic naming it.
#[test]
fn the_tuples_manifest_validates_like_the_corpus_manifest() {
    let ok = format!(
        "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"a\"\nproject = \
         \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk = \
         \"macosx\"\n"
    );
    let tuples = oracle::parse_tuples(&ok).expect("a pinned tuple parses");
    assert_eq!(tuples.len(), 1);

    let duplicate = format!(
        "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"a\"\nproject = \
         \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk = \
         \"macosx\"\n\n[[tuple]]\nid = \"a\"\nproject = \"examples/hello-macos\"\ntarget = \
         \"HelloApp\"\nconfiguration = \"Release\"\nsdk = \"macosx\"\n"
    );
    let error = oracle::parse_tuples(&duplicate).expect_err("a duplicate id fails");
    assert!(
        error.diagnostic().message().contains("duplicate"),
        "the diagnostic names the duplicate: {}",
        error.diagnostic().message()
    );

    let missing_target = format!(
        "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"a\"\nproject = \
         \"examples/hello-macos\"\nconfiguration = \"Debug\"\nsdk = \"macosx\"\n"
    );
    let error = oracle::parse_tuples(&missing_target).expect_err("a target-less tuple fails");
    assert!(
        error.diagnostic().message().contains("target"),
        "the diagnostic names the missing field: {}",
        error.diagnostic().message()
    );

    let foreign_schema = "schema = \"settings-oracle-tuples-v9\"\n";
    let error = oracle::parse_tuples(foreign_schema).expect_err("a foreign schema fails");
    assert!(
        error.diagnostic().message().contains("schema"),
        "the diagnostic names the schema: {}",
        error.diagnostic().message()
    );
    let _ = BTreeSet::<String>::new();
}
