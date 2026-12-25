//! HM-40 — Differential oracle II: planned tool argv conformance
//! (`milestones/HM-40.md`). The acceptance pins are quoted verbatim in
//! the comments above the tests that encode them (ROADMAP section C.1
//! step 4, ARCHITECTURE A.12 testing tiers).
//!
//! The oracle machinery (`xtask::argv_oracle`) is pinned here over the
//! real seams: the planned side is the real import path (`hbr-swiftpm`
//! parse → lower for the `SwiftPM` sample, `hbr-pbxproj` import for the
//! pbxproj sample) → `hbr-model::resolved_settings` expansion → the
//! `hbr-compile` argv factories; the oracle side is the recorded
//! llbuild build manifest (ADR-0018) ingested through
//! `hbr_exec::manifest` (T2: the captures are scripted fixtures shaped
//! exactly like real manifests — the real capture runs on the nightly
//! macOS job). The normalizer, the conformance report and the
//! shrink-only ratchet are the HM-39 contracts, at argv granularity.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use hbr_fixtures::{GoldenMode, golden_check_pretty_json};
use xtask::argv_oracle::{
    self, ArgvCapture, ArgvRatchet, CAPTURE_SCHEMA, CaptureRoots, Invocation,
    NO_XCODEBUILD_REFUSAL, TUPLES_SCHEMA,
};
use xtask::oracle::{CaptureStamps, Tuple};

/// HM-40 A1, quoted verbatim:
/// "A recorded oracle for the `SwiftPM` sample and one pbxproj sample is \
/// checked in with Xcode version stamps."
const PIN_A1: &str = "A recorded oracle for the SwiftPM sample and one \
pbxproj sample is checked in with Xcode version stamps.";

/// HM-40 A2, quoted verbatim:
/// "The conformance report lists oracle-only and hobereau-only flags per \
/// TU, with an allowlist for intentional hermeticity flags."
const PIN_A2: &str = "The conformance report lists oracle-only and \
hobereau-only flags per TU, with an allowlist for intentional hermeticity \
flags.";

/// HM-40 A3, quoted verbatim:
/// "Unexplained oracle-only flags can only decrease (ratchet)."
const PIN_A3: &str = "Unexplained oracle-only flags can only decrease \
(ratchet).";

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
    let dir = std::env::temp_dir().join(format!("xtask-hm40-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The scripted runner seam (HM-07 A1): the `xcodebuild -version` stamp
/// probe, the `-showBuildSettings -json` SDK probe and the per-tuple
/// `xcodebuild` build are answered here — the build writes the recorded
/// build manifest into the `-derivedDataPath` it was passed, exactly the
/// artifact the real `XCBuild` persists (ADR-0018) — so the T2 pins
/// exercise the real orchestration (spawn → locate → parse → write)
/// without a real toolchain (the real capture runs on the macOS job).
struct Script {
    /// What the `xcodebuild -version` probe answers (`Err` = the tool is
    /// missing — the honest Linux refusal path).
    xcodebuild_version: Result<&'static str, ()>,
    /// The manifest text written per tuple id into the derived path the
    /// build request carries.
    manifest_per_tuple: BTreeMap<String, String>,
    /// The `task-store.msgpack` bytes written beside the manifest per
    /// tuple id (the Xcode 26.4 `SwiftDriver` argv source).
    task_store_per_tuple: BTreeMap<String, Vec<u8>>,
}

/// The minimal `MessagePack` encoding the task-store fixtures need
/// (str16 / array16): the real store is a nested record array carrying
/// the `builtin-SwiftDriver -- <swiftc> ...` string array.
fn msgpack_text(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xda];
    bytes.extend_from_slice(
        &u16::try_from(text.len())
            .expect("short fixture string")
            .to_be_bytes(),
    );
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

fn msgpack_array(items: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = vec![0xdc];
    bytes.extend_from_slice(
        &u16::try_from(items.len())
            .expect("short fixture array")
            .to_be_bytes(),
    );
    for item in items {
        bytes.extend_from_slice(item);
    }
    bytes
}

/// The task-store fixture carrying one `SwiftDriver` invocation for
/// `module` (the Xcode 26.4 manifest's `swift-driver-compilation` nodes
/// carry no `args`; the argv lives here).
fn swift_driver_task_store(module: &str) -> Vec<u8> {
    let driver = msgpack_array(&[
        msgpack_text("builtin-SwiftDriver"),
        msgpack_text("--"),
        msgpack_text("/Applications/Xcode.app/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc"),
        msgpack_text("-module-name"),
        msgpack_text(module),
        msgpack_text("-swift-version"),
        msgpack_text("5"),
        msgpack_text("-target"),
        msgpack_text("arm64-apple-macos13.0.0"),
        msgpack_text("-sdk"),
        msgpack_text("/Applications/Xcode.app/SDKs/MacOSX.sdk"),
        msgpack_text("/repo/Sources/HelloApp/main.swift"),
        msgpack_text("-working-directory"),
        msgpack_text("/repo"),
    ]);
    let record = msgpack_array(&[msgpack_array(&[msgpack_text("Gate")]), driver]);
    msgpack_array(&[record])
}

/// The Xcode 26.4 manifest fixture: the Swift compile is a
/// `swift-driver-compilation` node with no `args`, and the bundle's
/// shell commands are non-swiftc support tools.
fn fixture_manifest_without_swift_args() -> String {
    String::from(
        "{\n  \"client\": {\"name\": \"basic\", \"version\": 0},\n  \"commands\": {\n    \"SwiftDriver Compilation HelloApp normal arm64\": {\n      \"tool\": \"swift-driver-compilation\",\n      \"description\": \"SwiftDriver Compilation HelloApp normal arm64\",\n      \"inputs\": [],\n      \"outputs\": []\n    },\n    \"Touch\": {\n      \"tool\": \"shell\",\n      \"description\": \"Touch\",\n      \"args\": [\"/usr/bin/touch\", \"-c\", \"/derived/out\"]\n    }\n  }\n}\n",
    )
}

/// The fake Xcode stamp report (obviously-fake fixture data, the corpus
/// test's `FAKE_XCODE` pattern: the run records whatever the real
/// `xcodebuild -version` prints on macOS).
const FAKE_XCODE_VERSION: &str = "Xcode 99.0\nBuild version 99F1000\n";

/// The fake `xcodebuild -showBuildSettings -json` answer the SDK-version
/// stamp probe reads (the HM-39 A3 stamp source, reused).
const FAKE_SHOW_BUILD_SETTINGS: &str =
    r#"[{"target" : "HelloApp", "buildSettings" : { "SDK_VERSION" : "99.0" }}]"#;

/// The scripted runner over a [`Script`]'s answers.
fn script_runner(script: &Script) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    move |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let argv = &request.argv;
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            if argv.iter().any(|arg| arg == "-showBuildSettings") {
                return Ok(ToolResponse::plain(0, FAKE_SHOW_BUILD_SETTINGS, ""));
            }
            if argv.iter().any(|arg| arg == "-version") {
                return match script.xcodebuild_version {
                    Ok(report) => Ok(ToolResponse::plain(0, report, "")),
                    Err(()) => Ok(ToolResponse::plain(
                        127,
                        "",
                        "xcodebuild: command not found",
                    )),
                };
            }
            // A build request: stage the recorded manifest under the
            // `-derivedDataPath <dir>` the refresh passed, per tuple id
            // (the tag rides `capture-<id>`).
            let id = request.tag.strip_prefix("capture-").unwrap_or("");
            if let Some(manifest) = script.manifest_per_tuple.get(id) {
                let derived = argv
                    .iter()
                    .position(|arg| arg == "-derivedDataPath")
                    .and_then(|index| argv.get(index + 1))
                    .expect("the refresh passes -derivedDataPath");
                let manifest_path = std::path::Path::new(derived)
                    .join("Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata")
                    .join("manifest.json");
                std::fs::create_dir_all(manifest_path.parent().expect("parent"))
                    .expect("the derived manifest dir is creatable");
                std::fs::write(&manifest_path, manifest).expect("the manifest fixture writes");
                if let Some(task_store) = script.task_store_per_tuple.get(id) {
                    std::fs::write(
                        manifest_path.with_file_name("task-store.msgpack"),
                        task_store,
                    )
                    .expect("the task store fixture writes");
                }
            }
            return Ok(ToolResponse::plain(0, "", ""));
        }
        Ok(ToolResponse::plain(0, "", ""))
    }
}

/// The capture roots the fixtures map absolute paths through: the
/// checkout root, the derived-data root and the SDK root are the three
/// anchors the refresh records (no absolute host path enters a
/// comparison — C.3).
fn fixture_roots() -> CaptureRoots {
    CaptureRoots {
        repo: String::from("/repo"),
        derived: Some(String::from("/derived")),
        sdk: Some(String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk")),
    }
}

/// The captured oracle invocation for one TU, shaped exactly like the
/// llbuild `shell` command `args` the build manifest records (ADR-0018):
/// the absolute tool path first, then the flags, the source file
/// positional last.
fn captured_swiftc_argv(module: &str, extra_flags: &[&str]) -> Vec<String> {
    let mut argv = vec![
        String::from("/Applications/Xcode.app/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc"),
        String::from("-enable-batch-mode"),
        String::from("-emit-dependencies"),
    ];
    for flag in extra_flags {
        argv.push((*flag).to_owned());
    }
    argv.extend([
        String::from("-module-name"),
        module.to_owned(),
        String::from("-swift-version"),
        String::from("5"),
        String::from("-target"),
        String::from("arm64-apple-macos13.0.0"),
        String::from("-sdk"),
        String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk"),
    ]);
    argv.extend(captured_sources(module));
    argv
}

/// The positional source input the manifest records per TU (the WMO
/// invocation's source files appear in `args`).
fn captured_sources(module: &str) -> Vec<String> {
    match module {
        "HelloApp" => vec![String::from(
            "/repo/examples/hello-macos/Sources/HelloApp/main.swift",
        )],
        "HelloPbxproj" => vec![String::from(
            "/repo/examples/hello-pbxproj/Sources/HelloPbxproj/main.swift",
        )],
        other => vec![format!("/repo/examples/{other}/Sources/{other}/Main.swift")],
    }
}

/// The recorded build manifest text for one module (the JSON llbuild
/// shape ADR-0018 pins: one `shell` command whose `args` is the full
/// argv, the source positional last).
fn fixture_manifest(module: &str, extra_flags: &[&str]) -> String {
    let mut args = String::from(
        "\"/Applications/Xcode.app/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc\",",
    );
    for flag in extra_flags {
        let _ = write!(args, " \"{flag}\",");
    }
    for token in [
        "-module-name".to_owned(),
        module.to_owned(),
        "-swift-version".to_owned(),
        "5".to_owned(),
        "-target".to_owned(),
        "arm64-apple-macos13.0.0".to_owned(),
        "-sdk".to_owned(),
        "/Applications/Xcode.app/SDKs/MacOSX.sdk".to_owned(),
        "-emit-dependencies".to_owned(),
    ] {
        let _ = write!(args, " \"{}\",", token.replace('\\', "\\\\"));
    }
    for source in captured_sources(module) {
        let _ = write!(args, " \"{source}\",");
    }
    args.truncate(args.len() - 1);
    format!(
        "{{\n  \"client\": {{\"name\": \"basic\", \"version\": 0}},\n  \"commands\": {{\n    \
         \"Compile {module}\": {{\n      \"tool\": \"shell\",\n      \"description\": \
         \"CompileSwift normal arm64\",\n      \"args\": [{args}\n    ]\n    }}\n  }}\n}}\n"
    )
}

/// Writes one argv capture file into `captures_dir` (the T2 fixture:
/// FakeDriver-tier evidence, never a checked-in fake of a real run).
fn write_capture(captures_dir: &Path, tuple: &Tuple, invocations: &[Invocation]) {
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: tuple.clone(),
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: invocations.to_vec(),
    };
    std::fs::create_dir_all(captures_dir).expect("captures dir is creatable");
    let text = serde_json::to_string_pretty(&capture.to_json_value()).expect("capture serializes");
    std::fs::write(captures_dir.join(format!("{}.json", tuple.id)), text)
        .expect("capture fixture is writable");
}

/// The `SwiftPM` sample tuple (the checked-in tuples manifest's first row).
fn swiftpm_tuple() -> Tuple {
    Tuple {
        id: "hello-macos-app-debug".to_owned(),
        project: "examples/hello-macos".to_owned(),
        target: "HelloApp".to_owned(),
        configuration: "Debug".to_owned(),
        sdk: "macosx".to_owned(),
        destination: None,
    }
}

/// The pbxproj sample tuple (the checked-in tuples manifest's second row).
fn pbxproj_tuple() -> Tuple {
    Tuple {
        id: "hello-pbxproj-app-debug".to_owned(),
        project: "examples/hello-pbxproj".to_owned(),
        target: "HelloPbxproj".to_owned(),
        configuration: "Debug".to_owned(),
        sdk: "macosx".to_owned(),
        destination: None,
    }
}

/// HM-40 A1, quoted verbatim (see [`PIN_A1`]): a recorded oracle for the
/// `SwiftPM` sample and one pbxproj sample is checked in with Xcode version
/// stamps. The checked-in tuples manifest pins BOTH samples; the capture
/// schema refuses any capture missing one of the three stamps, fail
/// closed; the scripted refresh records all three stamps in the written
/// captures; and the nightly macOS workflow carries the one refresh
/// command and the conformance diff (the session gates never invoke the
/// oracle — the HM-39 pattern).
#[test]
fn a1_the_recorded_oracle_pins_both_samples_with_xcode_stamps() {
    println!("pin: {PIN_A1}");

    // (a) The checked-in tuples pin the SwiftPM sample AND one pbxproj
    // sample; the argv schema header is the argv-oracle contract.
    let tuples = argv_oracle::load_tuples(
        repo_root().as_path(),
        &repo_root().join(argv_oracle::DEFAULT_TUPLES),
    )
    .expect("the checked-in argv tuples validate");
    let ids: Vec<&str> = tuples.iter().map(|tuple| tuple.id.as_str()).collect();
    assert!(
        ids.contains(&"hello-macos-app-debug"),
        "the SwiftPM sample is pinned: {ids:?}"
    );
    assert!(
        ids.contains(&"hello-pbxproj-app-debug"),
        "one pbxproj sample is pinned: {ids:?}"
    );

    // (b) The capture parser refuses missing stamps, fail closed (the
    // "with Xcode version stamps" clause).
    let missing_build = r#"{"schema":"argv-oracle-capture-v1","tuple":{"id":"t","project":"examples/hello-macos","target":"HelloApp","configuration":"Debug","sdk":"macosx"},"stamps":{"xcode_version":"Xcode 99.0","sdk_version":"99.0"},"roots":{"repo":"/repo"},"invocations":[]}"#;
    let error = argv_oracle::parse_capture(missing_build).expect_err("a missing stamp fails");
    assert!(
        error.diagnostic().message().contains("xcode_build"),
        "the diagnostic names the missing stamp: {}",
        error.diagnostic().message()
    );

    scripted_refresh_records_stamps();

    // (d) One command: the nightly macOS workflow carries the refresh
    // and the diff; the session gates never invoke the argv oracle.
    the_workflow_carries_the_one_command();

    // (e) A host without xcodebuild refuses honestly: no captures, no
    // ratchet writes, the refusal names the reason.
    a_host_without_xcodebuild_refuses();
}

/// A1, part (c) (see [`PIN_A1`]): the scripted refresh records all three
/// stamps in the written capture (version and build from the
/// `xcodebuild -version` probe, the SDK version from the
/// `-showBuildSettings` probe), stages the manifest the build wrote, and
/// the roots carry the three anchors the path mapping needs.
fn scripted_refresh_records_stamps() {
    let dir = scratch("a1-refresh");
    std::fs::write(
        dir.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    let script = Script {
        xcodebuild_version: Ok(FAKE_XCODE_VERSION),
        manifest_per_tuple: BTreeMap::from([(
            String::from("hello-macos-app-debug"),
            fixture_manifest("HelloApp", &["-enable-testing"]),
        )]),
        task_store_per_tuple: BTreeMap::new(),
    };
    let verdict = argv_oracle::refresh(
        repo_root().as_path(),
        Some(&dir.join("tuples.toml")),
        Some(&dir.join("captures")),
        Some(&dir.join("ratchet.json")),
        Some(&dir.join("derived")),
        &mut script_runner(&script),
    )
    .expect("the scripted refresh runs");
    assert_eq!(
        verdict.captures_written,
        vec![String::from("hello-macos-app-debug")]
    );
    let written = std::fs::read_to_string(dir.join("captures/hello-macos-app-debug.json"))
        .expect("the refresh wrote the capture");
    let capture = argv_oracle::parse_capture(&written).expect("the written capture re-parses");
    assert_eq!(capture.stamps.xcode_version, "Xcode 99.0");
    assert_eq!(capture.stamps.xcode_build, "99F1000");
    assert_eq!(capture.stamps.sdk_version, "99.0");
    assert_eq!(
        capture.roots.sdk.as_deref(),
        Some("/Applications/Xcode.app/SDKs/MacOSX.sdk"),
        "the SDK root comes from the captured -sdk argument"
    );
    assert_eq!(
        capture.invocations.len(),
        1,
        "the manifest's shell command ingests"
    );
    assert_eq!(capture.invocations[0].tu, "HelloApp");
}

/// HM-40 A1, continued (see [`PIN_A1`]): on Xcode 26.4 the llbuild
/// manifest serialises Swift compilations as `swift-driver-compilation`
/// with no `args`, so the recorded `SwiftDriver` argv is recovered from the
/// bundle's sibling `task-store.msgpack` — the capture then carries the
/// swiftc invocation per TU and drops the non-swiftc shell support
/// commands the planned side never synthesizes.
#[test]
fn a1_swift_driver_argv_comes_from_the_task_store_when_the_manifest_carries_no_args() {
    println!("pin: {PIN_A1}");
    let dir = scratch("a1-task-store");
    std::fs::write(
        dir.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    let script = Script {
        xcodebuild_version: Ok(FAKE_XCODE_VERSION),
        manifest_per_tuple: BTreeMap::from([(
            String::from("hello-macos-app-debug"),
            fixture_manifest_without_swift_args(),
        )]),
        task_store_per_tuple: BTreeMap::from([(
            String::from("hello-macos-app-debug"),
            swift_driver_task_store("HelloApp"),
        )]),
    };
    let verdict = argv_oracle::refresh(
        repo_root().as_path(),
        Some(&dir.join("tuples.toml")),
        Some(&dir.join("captures")),
        Some(&dir.join("ratchet.json")),
        Some(&dir.join("derived")),
        &mut script_runner(&script),
    )
    .expect("the scripted refresh runs");
    assert_eq!(
        verdict.captures_written,
        vec![String::from("hello-macos-app-debug")]
    );
    let written = std::fs::read_to_string(dir.join("captures/hello-macos-app-debug.json"))
        .expect("the refresh wrote the capture");
    let capture = argv_oracle::parse_capture(&written).expect("the written capture re-parses");
    assert_eq!(
        capture.invocations.len(),
        1,
        "one swiftc invocation: {:?}",
        capture.invocations
    );
    assert_eq!(capture.invocations[0].tool, "swiftc");
    assert_eq!(capture.invocations[0].tu, "HelloApp");
    assert!(
        capture.invocations[0].argv[0].ends_with("/swiftc"),
        "the recorded tool path leads: {:?}",
        capture.invocations[0].argv
    );
}

/// A1, part (d) (see [`PIN_A1`]): the nightly macOS workflow carries the
/// refresh and the diff; the session gates never invoke the argv oracle.
fn the_workflow_carries_the_one_command() {
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/macos.yml"))
        .expect("the macOS workflow exists");
    assert!(
        workflow.contains("argv-oracle refresh"),
        "the workflow runs the one-command refresh: {workflow}"
    );
    assert!(
        workflow.contains("argv-oracle diff"),
        "the workflow enforces the conformance diff over the fresh captures"
    );
    for gate in xtask::gates::gates("1.90") {
        assert!(
            !gate.command_line().contains("argv-oracle"),
            "session gate {} must not invoke the argv oracle",
            gate.id
        );
    }
}

/// A1, part (e) (see [`PIN_A1`]): a host without xcodebuild refuses
/// honestly: no captures, no ratchet writes, the refusal names the
/// reason.
fn a_host_without_xcodebuild_refuses() {
    let dir = scratch("a1-refused");
    std::fs::write(
        dir.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    let script = Script {
        xcodebuild_version: Err(()),
        manifest_per_tuple: BTreeMap::new(),
        task_store_per_tuple: BTreeMap::new(),
    };
    let verdict = argv_oracle::refresh(
        repo_root().as_path(),
        Some(&dir.join("tuples.toml")),
        Some(&dir.join("captures")),
        Some(&dir.join("ratchet.json")),
        Some(&dir.join("derived")),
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
        !dir.join("captures").exists(),
        "a refused refresh writes no captures"
    );
}

/// HM-40 A1, continued (see [`PIN_A1`]): the planned side is the REAL
/// seam — the pinned samples lowered through the real importers, the
/// settings expanded through the canonical stack, the argv synthesized
/// through the real `hbr-compile` factories. The synthesized argv is
/// flag-for-flag the factory's output (`-module-name`, the tools-version
/// language mode, the deployment triple, the debug batch mode), and the
/// TU's inputs are the target's sources.
#[test]
fn a1_the_planned_side_comes_from_the_real_seams() {
    println!("pin: {PIN_A1}");

    // The SwiftPM sample: parse → lower → resolve → synthesize.
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: swiftpm_tuple(),
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv("HelloApp", &[]),
            working_directory: Some(String::from("/repo")),
        }],
    };
    let planned =
        argv_oracle::planned_invocations(repo_root().as_path(), &capture, "oracle-fixture")
            .expect("the SwiftPM sample plans through the real seams");
    assert_eq!(planned.len(), 1, "one module compile per target");
    let flags = &planned[0].flags;
    assert_eq!(planned[0].tu, "HelloApp");
    assert_eq!(planned[0].tool, "swiftc");
    assert!(
        flags.contains_key("-module-name"),
        "the module compile is named: {flags:?}"
    );
    assert_eq!(
        flags
            .get("-module-name")
            .map(|values| values.iter().next().cloned()),
        Some(Some(String::from("HelloApp"))),
    );
    assert_eq!(
        flags
            .get("-swift-version")
            .map(|values| values.iter().next().cloned()),
        Some(Some(String::from("5"))),
        "the tools-version language mode is the model's"
    );
    assert_eq!(
        flags
            .get("-target")
            .map(|values| values.iter().next().cloned()),
        Some(Some(String::from("arm64-apple-macos13"))),
        "the deployment triple rides the model min_os, trailing-zero normalized"
    );
    assert!(
        flags.contains_key("-enable-batch-mode"),
        "the debug driver mode is batch (HM-25 A2)"
    );
    assert_eq!(
        planned[0].inputs,
        BTreeSet::from([String::from(
            "@repo/examples/hello-macos/Sources/HelloApp/main.swift"
        )]),
        "the TU's inputs are the target's sources, root-mapped from the checkout root"
    );

    // The pbxproj sample: the real pbxproj import → the same synthesis.
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: pbxproj_tuple(),
        stamps: capture.stamps.clone(),
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloPbxproj".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv("HelloPbxproj", &[]),
            working_directory: Some(String::from("/repo")),
        }],
    };
    let planned =
        argv_oracle::planned_invocations(repo_root().as_path(), &capture, "oracle-fixture")
            .expect("the pbxproj sample plans through the real seams");
    assert_eq!(planned.len(), 1, "one module compile per target");
    assert_eq!(planned[0].tu, "HelloPbxproj");
    assert_eq!(
        planned[0].inputs,
        BTreeSet::from([String::from(
            "@repo/examples/hello-pbxproj/Sources/HelloPbxproj/main.swift"
        )]),
        "the pbxproj sources lower through the real importer"
    );
}

/// HM-40 A2, quoted verbatim (see [`PIN_A2`]): the conformance report
/// lists oracle-only and hobereau-only flags per TU, with an allowlist
/// for intentional hermeticity flags. The engine classifies every flag
/// of every TU — matched, allowlisted, ratcheted, oracle-only (a
/// regression) or hobereau-only (report-only, the FENCE: reports do not
/// change planning) — and the verdict fails exactly on the unexplained
/// oracle-only findings.
#[test]
fn a2_the_report_lists_oracle_only_and_hobereau_only_flags_per_tu() {
    println!("pin: {PIN_A2}");

    // The fixture capture: one TU whose oracle carries -enable-testing
    // (a real ENABLE_TESTABILITY flag ours does not plan) beside the
    // flags ours matches; the planned side (the engine seam here, a
    // hand-built flag set) carries -strict-concurrency=complete, which
    // the oracle does not.
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: swiftpm_tuple(),
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv(
                "HelloApp",
                &[
                    "-enable-testing",
                    "-file-prefix-map=/repo=@repo",
                    "-emit-module",
                    "-emit-module-path",
                    "/repo/build/HelloApp/HelloApp.swiftmodule",
                    "-c",
                ],
            ),
            working_directory: Some(String::from("/repo")),
        }],
    };
    let mut ratchet = ArgvRatchet::default();
    ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    let report = argv_oracle::diff(std::slice::from_ref(&capture), &ratchet, &mut |capture| {
        let mut planned =
            argv_oracle::planned_invocations(repo_root().as_path(), capture, "oracle-fixture")?;
        planned[0]
            .flags
            .entry(String::from("-strict-concurrency"))
            .or_default()
            .insert(String::from("complete"));
        Ok(planned)
    })
    .expect("the diff runs");
    assert!(
        report.conformance,
        "the ratcheted oracle-only flag holds conformance (pin A2's allowlist+ratchet)"
    );
    let tu = &report.tuples[0];
    assert_eq!(tu.tu, "HelloApp");
    assert_eq!(tu.oracle_only, 0, "-enable-testing is ratcheted");
    assert_eq!(tu.ours_only, 1, "-strict-concurrency is ours-only");
    assert_eq!(
        tu.allowlisted, 1,
        "-file-prefix-map is allowlisted, never compared"
    );
    assert!(
        report
            .ours_only
            .iter()
            .any(|finding| finding.tu == "HelloApp" && finding.flag == "-strict-concurrency"),
        "the report LISTS the hobereau-only flag per TU: {:?}",
        report.ours_only
    );
    assert!(
        report.oracle_only.is_empty(),
        "no unexplained oracle-only flags remain: {:?}",
        report.oracle_only
    );

    // Dropping the ratchet entry turns the same flag into a listed,
    // unexplained oracle-only finding and fails the verdict.
    let empty = ArgvRatchet::default();
    let report = argv_oracle::diff(&[capture], &empty, &mut |capture| {
        let mut planned =
            argv_oracle::planned_invocations(repo_root().as_path(), capture, "oracle-fixture")?;
        planned[0]
            .flags
            .entry(String::from("-strict-concurrency"))
            .or_default()
            .insert(String::from("complete"));
        Ok(planned)
    })
    .expect("the diff runs");
    assert!(!report.conformance, "an unexplained oracle-only flag fails");
    assert_eq!(report.oracle_only.len(), 1);
    assert_eq!(report.oracle_only[0].flag, "-enable-testing");
    assert_eq!(report.oracle_only[0].tu, "HelloApp");
}

/// HM-40 A2, continued (see [`PIN_A2`]): the allowlist is for
/// intentional hermeticity flags — the flags that exist precisely
/// because hobereau is hermetic and xcodebuild is not (the prefix maps,
/// the redirected module cache, the index store, the synthesized
/// output-file-map) and the host-dependent scheduling knob. They are
/// never compared and never reported.
#[test]
fn a2_the_allowlist_covers_the_intentional_hermeticity_flags() {
    println!("pin: {PIN_A2}");
    for flag in [
        "-debug-prefix-map",
        "-file-prefix-map",
        "-index-store-path",
        "-module-cache-path",
        "-num-threads",
        "-output-file-map",
    ] {
        assert!(
            argv_oracle::is_allowlisted(flag),
            "{flag} is an intentional hermeticity flag"
        );
    }
    assert!(
        !argv_oracle::is_allowlisted("-sdk"),
        "the SDK identity stays comparable"
    );
    assert!(
        !argv_oracle::is_allowlisted("-module-name"),
        "semantics stay comparable"
    );
}

/// HM-40 A3, quoted verbatim (see [`PIN_A3`]): unexplained oracle-only
/// flags can only decrease (ratchet). The ratchet file can only shrink:
/// entries enter only through a human edit, the refresh removes the
/// flags that now match and never adds one, and a fresh unexplained
/// oracle-only flag fails the conformance verdict.
#[test]
fn a3_unexplained_oracle_only_flags_can_only_decrease() {
    println!("pin: {PIN_A3}");

    // (a) The ratchet accepts a mismatch consciously (the only entry
    // point), covers it at diff time, and the file round-trips.
    let mut ratchet = ArgvRatchet::default();
    ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    assert!(
        ratchet.covers("hello-macos-app-debug", "HelloApp", "-enable-testing"),
        "the accepted flag is covered"
    );
    let dir = scratch("a3-ratchet");
    argv_oracle::save_ratchet(&dir.join("ratchet.json"), &ratchet).expect("the ratchet saves");
    let loaded =
        argv_oracle::load_ratchet(&dir.join("ratchet.json")).expect("the ratchet re-parses");
    assert_eq!(loaded, ratchet, "the ratchet round-trips");

    a_fresh_unexplained_flag_fails(&ratchet);

    the_refresh_shrinks_and_never_grows();
}

/// A3, part (b) (see [`PIN_A3`]): a NEW unexplained oracle-only flag
/// fails the verdict — a previously matching flag regressing is the
/// failure CI sees.
fn a_fresh_unexplained_flag_fails(ratchet: &ArgvRatchet) {
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: swiftpm_tuple(),
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv(
                "HelloApp",
                &["-enable-testing", "-enable-experimental-feature=Foo"],
            ),
            working_directory: Some(String::from("/repo")),
        }],
    };
    let report = argv_oracle::diff(std::slice::from_ref(&capture), ratchet, &mut |capture| {
        argv_oracle::planned_invocations(repo_root().as_path(), capture, "oracle-fixture")
    })
    .expect("the diff runs");
    assert!(!report.conformance, "the new unexplained flag fails (A3)");
    assert_eq!(report.oracle_only.len(), 1, "-enable-testing is covered");
    assert_eq!(report.oracle_only[0].flag, "-enable-experimental-feature");
}

/// A3, parts (c)+(d) (see [`PIN_A3`]): the refresh shrinks the ratchet
/// on disk and never grows it — the improved capture no longer carries
/// the ratcheted flag (the toolchain caught up), the refresh removes
/// the entry, and the fresh unexplained flag never appears in the
/// rewritten file.
fn the_refresh_shrinks_and_never_grows() {
    let mut ratchet = ArgvRatchet::default();
    ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    let dir = scratch("a3-refresh");
    std::fs::write(
        dir.join("tuples.toml"),
        format!(
            "schema = \"{TUPLES_SCHEMA}\"\n\n[[tuple]]\nid = \"hello-macos-app-debug\"\nproject \
             = \"examples/hello-macos\"\ntarget = \"HelloApp\"\nconfiguration = \"Debug\"\nsdk \
             = \"macosx\"\n"
        ),
    )
    .expect("the tuples fixture is writable");
    argv_oracle::save_ratchet(&dir.join("ratchet.json"), &ratchet).expect("the ratchet saves");
    // The improved manifest: -enable-testing is gone (it now matches).
    let script = Script {
        xcodebuild_version: Ok(FAKE_XCODE_VERSION),
        manifest_per_tuple: BTreeMap::from([(
            String::from("hello-macos-app-debug"),
            fixture_manifest("HelloApp", &[]),
        )]),
        task_store_per_tuple: BTreeMap::new(),
    };
    let verdict = argv_oracle::refresh(
        repo_root().as_path(),
        Some(&dir.join("tuples.toml")),
        Some(&dir.join("captures")),
        Some(&dir.join("ratchet.json")),
        Some(&dir.join("derived")),
        &mut script_runner(&script),
    )
    .expect("the scripted refresh runs");
    assert_eq!(
        verdict.ratchet_removed,
        vec![String::from(
            "hello-macos-app-debug:HelloApp:-enable-testing"
        )],
        "the refresh removed the now-matching flag"
    );
    let saved = std::fs::read_to_string(dir.join("ratchet.json")).expect("the ratchet file");
    let saved: serde_json::Value = serde_json::from_str(&saved).expect("the ratchet is JSON");
    assert!(
        saved["tuples"]["hello-macos-app-debug"]["HelloApp"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "the refresh removed the now-matching entry: {saved}"
    );

    // (d) A fresh unexplained oracle-only flag is never ratcheted by the
    // refresh: the capture carries a new flag, the verdict fails, and
    // the ratchet file stays at its shrunk state (no additions).
    let script = Script {
        xcodebuild_version: Ok(FAKE_XCODE_VERSION),
        manifest_per_tuple: BTreeMap::from([(
            String::from("hello-macos-app-debug"),
            fixture_manifest("HelloApp", &["-enable-experimental-feature", "Foo"]),
        )]),
        task_store_per_tuple: BTreeMap::new(),
    };
    let verdict = argv_oracle::refresh(
        repo_root().as_path(),
        Some(&dir.join("tuples.toml")),
        Some(&dir.join("captures")),
        Some(&dir.join("ratchet.json")),
        Some(&dir.join("derived")),
        &mut script_runner(&script),
    )
    .expect("the refresh itself still succeeds (the verdict is the diff's)");
    assert_eq!(verdict.captures_written.len(), 1);
    let saved = std::fs::read_to_string(dir.join("ratchet.json")).expect("the ratchet file");
    let saved: serde_json::Value = serde_json::from_str(&saved).expect("the ratchet is JSON");
    assert!(
        saved["tuples"]["hello-macos-app-debug"]["HelloApp"]
            .as_array()
            .is_none_or(|flags| {
                !flags
                    .iter()
                    .any(|flag| flag.as_str() == Some("-enable-experimental-feature"))
            }),
        "the refresh never adds an entry for a fresh mismatch: {saved}"
    );
}

/// The T2 orchestration over the pinned samples: the fixture captures
/// (shaped exactly like real llbuild manifests) diff against the real
/// planned side, the report is golden-pinned, and the human table states
/// the verdict. Deterministic — sorted keys, no wall clock.
#[test]
fn t2_the_orchestration_over_the_pinned_samples_is_golden_pinned() {
    let captures_dir = scratch("t2-captures");
    write_capture(
        &captures_dir,
        &swiftpm_tuple(),
        &[Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv("HelloApp", &["-enable-testing"]),
            working_directory: Some(String::from("/repo")),
        }],
    );
    write_capture(
        &captures_dir,
        &pbxproj_tuple(),
        &[Invocation {
            tu: "HelloPbxproj".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv("HelloPbxproj", &[]),
            working_directory: Some(String::from("/repo")),
        }],
    );
    let captures = argv_oracle::load_captures(&captures_dir).expect("the fixture captures parse");
    assert_eq!(captures.len(), 2, "both samples captured");

    // The capture the refresh writes is golden-pinned: the schema, the
    // tuple block, the stamps (A1) and the roots are the capture
    // contract.
    let golden_capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: swiftpm_tuple(),
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv("HelloApp", &["-enable-testing"]),
            working_directory: Some(String::from("/repo")),
        }],
    };
    let golden = repo_root().join("xtask/tests/goldens/hm40_argv_capture_v1.json");
    golden_check_pretty_json(
        &golden,
        &golden_capture.to_json_value(),
        GoldenMode::from_env(),
    )
    .expect("the capture golden");

    // The conformance report over the real planned side is
    // golden-pinned: the per-TU classification (match / ratcheted /
    // allowlisted / oracle-only / ours-only) is the A2 contract, the
    // ratcheted -enable-testing is the A3 contract.
    let mut ratchet = ArgvRatchet::default();
    ratchet.ratchet("hello-macos-app-debug", "HelloApp", ["-enable-testing"]);
    let report = argv_oracle::diff(&captures, &ratchet, &mut |capture| {
        argv_oracle::planned_invocations(repo_root().as_path(), capture, "oracle-fixture")
    })
    .expect("the diff runs");
    let golden = repo_root().join("xtask/tests/goldens/hm40_argv_report_v1.json");
    golden_check_pretty_json(&golden, &report.to_json_value(), GoldenMode::from_env())
        .expect("the report golden");
    assert!(report.conformance, "the ratcheted report conforms");
    assert_eq!(report.tuples_checked, 2);
    assert_eq!(report.tus_checked, 2);
    let swiftpm_row = report
        .tuples
        .iter()
        .find(|row| row.tuple == "hello-macos-app-debug")
        .expect("the SwiftPM row");
    assert_eq!(
        swiftpm_row.matched, 7,
        "module-name, swift-version, target, sdk, batch mode, emit-dependencies and the inputs"
    );
    assert_eq!(swiftpm_row.ratcheted, 1, "-enable-testing is accepted");
    assert_eq!(swiftpm_row.oracle_only, 0);
    let pbxproj_row = report
        .tuples
        .iter()
        .find(|row| row.tuple == "hello-pbxproj-app-debug")
        .expect("the pbxproj row");
    assert_eq!(pbxproj_row.oracle_only, 0, "the pbxproj TU matches");
    assert_eq!(pbxproj_row.matched, 7);

    // The human table carries one row per TU and states the verdict.
    let table = argv_oracle::render_report_table(&report);
    assert!(table.contains("HelloApp"), "the table lists TUs: {table}");
    assert!(table.contains("HelloPbxproj"));
    assert!(
        table.contains("conformance: ok"),
        "the table states the verdict"
    );
}

/// Unparsable inputs fail closed with typed diagnostics: a foreign
/// capture schema, a capture with zero invocations (a manifest with no
/// commands is never an empty pass), a capture naming a target the
/// sample does not carry, and the planned side refusing a tool it does
/// not synthesize.
#[test]
fn unparsable_inputs_fail_closed() {
    let foreign = r#"{"schema":"argv-oracle-capture-v9","tuple":{"id":"t","project":"examples/hello-macos","target":"HelloApp","configuration":"Debug","sdk":"macosx"},"stamps":{"xcode_version":"Xcode 99.0","xcode_build":"99F1000","sdk_version":"99.0"},"roots":{"repo":"/repo"},"manifest_path":"XCBuildData/manifest.json","invocations":[{"tu":"HelloApp","tool":"swiftc","argv":["swiftc","-module-name","HelloApp"]}]}"#;
    let error = argv_oracle::parse_capture(foreign).expect_err("a foreign schema fails");
    assert!(
        error.diagnostic().message().contains("schema"),
        "the diagnostic names the schema: {}",
        error.diagnostic().message()
    );

    let empty_invocations = r#"{"schema":"argv-oracle-capture-v1","tuple":{"id":"t","project":"examples/hello-macos","target":"HelloApp","configuration":"Debug","sdk":"macosx"},"stamps":{"xcode_version":"Xcode 99.0","xcode_build":"99F1000","sdk_version":"99.0"},"roots":{"repo":"/repo"},"manifest_path":"XCBuildData/manifest.json","invocations":[]}"#;
    let error = argv_oracle::parse_capture(empty_invocations)
        .expect_err("a capture with zero invocations fails closed");
    assert!(
        error.diagnostic().message().contains("invocation"),
        "the diagnostic names the empty capture: {}",
        error.diagnostic().message()
    );

    // A capture whose target the sample does not carry fails the
    // planned side (the ghost-target pattern, fail closed).
    let capture = ArgvCapture {
        schema: CAPTURE_SCHEMA.to_owned(),
        tuple: Tuple {
            id: "ghost-target".to_owned(),
            project: "examples/hello-macos".to_owned(),
            target: "Ghost".to_owned(),
            configuration: "Debug".to_owned(),
            sdk: "macosx".to_owned(),
            destination: None,
        },
        stamps: CaptureStamps {
            xcode_version: "Xcode 99.0".to_owned(),
            xcode_build: "99F1000".to_owned(),
            sdk_version: "99.0".to_owned(),
        },
        roots: fixture_roots(),
        manifest_path: String::from(
            "Build/Intermediates.noop/XCBuildData/99F1000.xcbuilddata/manifest.json",
        ),
        response_files: BTreeMap::new(),
        invocations: vec![Invocation {
            tu: "Ghost".to_owned(),
            tool: "swiftc".to_owned(),
            argv: captured_swiftc_argv("Ghost", &[]),
            working_directory: None,
        }],
    };
    let error = argv_oracle::planned_invocations(repo_root().as_path(), &capture, "oracle-fixture")
        .expect_err("a ghost target refuses");
    assert!(
        error.diagnostic().message().contains("Ghost"),
        "the diagnostic names the unknown target: {}",
        error.diagnostic().message()
    );

    // The planned side refuses a tool it does not synthesize (fail
    // closed, the tool named) — clang planning lands with its own row.
    let capture = ArgvCapture {
        tuple: swiftpm_tuple(),
        invocations: vec![Invocation {
            tu: "HelloApp".to_owned(),
            tool: "clang".to_owned(),
            argv: vec![String::from("/usr/bin/clang"), String::from("-c")],
            working_directory: None,
        }],
        ..capture.clone()
    };
    let error = argv_oracle::planned_invocations(repo_root().as_path(), &capture, "oracle-fixture")
        .expect_err("a clang TU refuses at T2");
    assert!(
        error.diagnostic().message().contains("clang"),
        "the diagnostic names the tool: {}",
        error.diagnostic().message()
    );

    // An empty captures directory refuses honestly (no vacuous
    // conformance pass over zero captures).
    let empty = scratch("empty-captures");
    let error = argv_oracle::load_captures(&empty)
        .expect_err("an empty captures directory is an error, not a vacuous pass");
    assert!(
        error.diagnostic().message().contains("argv-oracle refresh"),
        "the error points at the one-command refresh: {}",
        error.diagnostic().message()
    );
}

/// The T1 normalizer: equivalent spellings (`-flag value` and
/// `-flag=value`), the root mapping (no absolute host path survives),
/// the equivalent-value flags (the deployment triple and the language
/// mode) and the flag-family ordering (search paths compare as sets).
#[test]
fn the_normalizer_maps_paths_spellings_and_equivalent_values() {
    let roots = fixture_roots();
    let argv = vec![
        String::from("/usr/bin/swiftc"),
        String::from("-module-name=HelloApp"),
        String::from("-swift-version"),
        String::from("5.0"),
        String::from("-target"),
        String::from("arm64-apple-macos13.0.0"),
        String::from("-sdk"),
        String::from("/Applications/Xcode.app/SDKs/MacOSX.sdk"),
        String::from("-F"),
        String::from("/repo/vendor/Frameworks"),
        String::from("-I=/repo/include"),
        String::from("/repo/Sources/HelloApp/main.swift"),
    ];
    let normalized = argv_oracle::normalize_argv(&argv, &roots);
    assert_eq!(
        normalized.flags.get("-module-name"),
        Some(&BTreeSet::from([String::from("HelloApp")])),
        "the = spelling is the pair spelling"
    );
    assert_eq!(
        normalized.flags.get("-swift-version"),
        Some(&BTreeSet::from([String::from("5")])),
        "the language mode is value-equivalent (5.0 == 5)"
    );
    assert_eq!(
        normalized.flags.get("-target"),
        Some(&BTreeSet::from([String::from("arm64-apple-macos13")])),
        "the deployment triple is value-equivalent (13.0.0 == 13.0 == 13)"
    );
    assert_eq!(
        normalized.flags.get("-sdk"),
        Some(&BTreeSet::from([String::from("@sdk")])),
        "the SDK path maps onto its anchor (the recorded root is the value)"
    );
    assert_eq!(
        normalized.flags.get("-F"),
        Some(&BTreeSet::from([String::from("@repo/vendor/Frameworks")])),
        "search paths map through the repo root"
    );
    assert_eq!(
        normalized.flags.get("-I"),
        Some(&BTreeSet::from([String::from("@repo/include")])),
        "the -I= spelling is the pair spelling"
    );
    assert_eq!(
        normalized.inputs,
        BTreeSet::from([String::from("@repo/Sources/HelloApp/main.swift")]),
        "positional tokens are the TU's inputs"
    );

    // Relative repo paths map too (ours' planned side is repo-relative).
    let ours = vec![
        String::from("swiftc"),
        String::from("-output-file-map"),
        String::from("build/HelloApp/output-file-map.json"),
        String::from("-file-prefix-map"),
        String::from("/repo=@repo"),
    ];
    let normalized = argv_oracle::normalize_argv(&ours, &roots);
    assert_eq!(
        normalized.flags.get("-output-file-map"),
        Some(&BTreeSet::from([String::from(
            "@repo/build/HelloApp/output-file-map.json"
        )])),
        "relative paths map under the repo root"
    );
    assert_eq!(
        normalized.flags.get("-file-prefix-map"),
        Some(&BTreeSet::from([String::from("@repo=@repo")])),
        "the prefix-map value maps its path side"
    );
}

/// The HM-40 normalizer over the Xcode 26.4 `SwiftDriver` argv shape: the
/// `@<target>.SwiftFileList` response file is the source list — the
/// capture records its contents and the normalizer expands it into the
/// TU's inputs (never a bogus positional path token) — and the
/// pass-through value pairs (`-Xcc`, `-Xfrontend`) and `-Isystem` /
/// `-plugin-path` / `-working-directory` consume their values even when
/// the value starts with `-`.
#[test]
fn the_normalizer_expands_the_swift_file_list_and_pairs_pass_through_flags() {
    let roots = fixture_roots();
    let response_path = "/derived/Build/Intermediates.noindex/HelloApp.SwiftFileList";
    let mut response_files = BTreeMap::new();
    response_files.insert(
        response_path.to_owned(),
        vec![
            String::from("/repo/Sources/HelloApp/main.swift"),
            String::from("/repo/Sources/HelloApp/Extra.swift"),
        ],
    );
    let argv = vec![
        String::from("/usr/bin/swiftc"),
        String::from("-module-name"),
        String::from("HelloApp"),
        String::from("-Xcc"),
        String::from("-ivfsstatcache"),
        String::from("-Xfrontend"),
        String::from("-const-gather-protocols-file"),
        String::from("-Isystem"),
        String::from("/Applications/Xcode.app/usr/lib"),
        String::from("-plugin-path"),
        String::from("/Applications/Xcode.app/plugins"),
        String::from("-working-directory"),
        String::from("/repo/examples/hello-macos"),
        format!("@{response_path}"),
    ];
    let normalized = argv_oracle::normalize_invocation(&argv, &roots, &response_files);
    assert_eq!(
        normalized.inputs,
        BTreeSet::from([
            String::from("@repo/Sources/HelloApp/main.swift"),
            String::from("@repo/Sources/HelloApp/Extra.swift"),
        ]),
        "the response file expands into the TU's source inputs"
    );
    assert_eq!(
        normalized.flags.get("-Xcc"),
        Some(&BTreeSet::from([String::from("-ivfsstatcache")])),
        "the -Xcc pair consumes a dash-leading value"
    );
    assert_eq!(
        normalized.flags.get("-Xfrontend"),
        Some(&BTreeSet::from([String::from(
            "-const-gather-protocols-file"
        )])),
        "the -Xfrontend pair consumes a dash-leading value"
    );
    assert_eq!(
        normalized.flags.get("-Isystem"),
        Some(&BTreeSet::from([String::from(
            "/Applications/Xcode.app/usr/lib"
        )])),
        "-Isystem is one value-taking flag, not the joined -I spelling"
    );
    assert_eq!(
        normalized.flags.get("-plugin-path"),
        Some(&BTreeSet::from([String::from(
            "/Applications/Xcode.app/plugins"
        )]))
    );
    assert_eq!(
        normalized.flags.get("-working-directory"),
        Some(&BTreeSet::from([String::from(
            "@repo/examples/hello-macos"
        )])),
        "the spawn directory maps through the repo root"
    );
    assert!(
        !normalized
            .inputs
            .iter()
            .any(|input| input.contains("plugins")),
        "the paired values never become positional inputs: {:?}",
        normalized.inputs
    );
}

/// HM-40 A2/A3, quoted verbatim (see [`PIN_A2`] / [`PIN_A3`]): the
/// checked-in real captures (Xcode 26.4 / 17E192 / SDK 26.4) conform
/// under the checked-in shrink-only ratchet — every remaining
/// oracle-only flag is an accepted divergence and the ratchet carries no
/// dead entry (the refresh would have shrunk it). The pbxproj TU's
/// `(inputs)` pseudo-flag matches through the `SwiftFileList` response-file
/// expansion (never ratcheted).
#[test]
fn a2_a3_the_checked_in_captures_conform_under_the_checked_in_ratchet() {
    println!("pin: {PIN_A2}");
    println!("pin: {PIN_A3}");
    let root = repo_root();
    let captures = argv_oracle::load_captures(&root.join(argv_oracle::DEFAULT_CAPTURES_DIR))
        .expect("the checked-in captures parse");
    let ratchet = argv_oracle::load_ratchet(&root.join(argv_oracle::DEFAULT_RATCHET))
        .expect("the checked-in ratchet parses");
    assert_eq!(captures.len(), 2, "both pinned samples are captured");
    assert!(
        !ratchet.is_empty(),
        "the ratchet is seeded with the accepted divergences"
    );
    assert!(
        !ratchet.covers("hello-pbxproj-app-debug", "HelloPbxproj", "(inputs)"),
        "hello-pbxproj compares its inputs through the SwiftFileList response file, never \
         through the ratchet"
    );
    let report = argv_oracle::diff(&captures, &ratchet, &mut |capture| {
        argv_oracle::planned_invocations(&root, capture, "oracle-fingerprint")
    })
    .expect("the diff runs over the real captures");
    assert!(
        report.conformance,
        "the checked-in captures conform under the ratchet: {:?}",
        report.oracle_only
    );
    assert!(
        report.improvements.is_empty(),
        "the ratchet carries no dead entry: {:?}",
        report.improvements
    );
    for row in &report.tuples {
        assert_eq!(row.oracle_only, 0, "{} {}", row.tuple, row.tu);
        assert!(row.matched >= 8, "{} matched {}", row.tu, row.matched);
    }
}
