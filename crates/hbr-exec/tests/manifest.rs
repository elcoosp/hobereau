//! HM-40 — Differential oracle II: planned tool argv conformance
//! (`milestones/HM-40.md`). The capture-source decision is ADR-0018 (the
//! spike S9 output): the llbuild build manifest inside the build
//! description bundle is the recorded oracle, and `hbr-exec` owns its
//! ingestion (`hbr_exec::manifest::parse_llbuild_manifest`) — the exec
//! seam is where recorded tool invocations live, beside the
//! [`hbr_exec::RecordingDriver`] log.
//!
//! The shapes here are pinned to the swift-build writer
//! (`Sources/SWBTaskExecution/BuildDescription.swift` at the commit named
//! in the ADR): `commands` entries carry `tool` (`"shell"` for
//! subprocesses), `args` (the full tool argv), `description`,
//! `working-directory`; non-shell tools (`phony`, `mkdir`, `symlink`,
//! custom) carry no external argv and are skipped. Red first: this file
//! was written against the not-yet-existing `hbr_exec::manifest` API.

use hbr_exec::{ExecError, ManifestInvocation, manifest};

/// The JSON-encoded llbuild build manifest shape the swift-build writer
/// emits at `XCBuildData/<signature>.xcbuilddata/manifest.json` (ADR-0018
/// decision 1): a `client` block, then the `targets`/`tools`/`nodes`/
/// `env-bases`/`commands` sections, each command definition keyed by its
/// llbuild command id (emitted sorted).
fn manifest_with_commands(commands: &str) -> String {
    format!(
        "{{\n  \"client\": {{\"name\": \"basic\", \"version\": 0}},\n  \"targets\": {{}},\n  \
         \"tools\": {{}},\n  \"nodes\": {{}},\n  \"commands\": {{{commands}\n  }}\n}}\n"
    )
}

/// One `shell` command shaped like the Swift Build swiftc invocation: the
/// absolute tool path in `args[0]`, `-module-name` identifying the TU.
const SWIFTC_COMMAND: &str = r#"
    "Compile HelloApp (normal arm64)": {
      "tool": "shell",
      "description": "CompileSwift normal arm64 Hello.swift",
      "inputs": ["/repo/Sources/HelloApp/main.swift"],
      "outputs": ["/derived/HelloApp.build/Hello.o"],
      "args": [
        "/Applications/Xcode.app/Developer/usr/bin/swiftc",
        "-module-name", "HelloApp",
        "-target", "arm64-apple-macos13.0.0",
        "-sdk", "/Applications/Xcode.app/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
        "/repo/Sources/HelloApp/main.swift"
      ],
      "working-directory": "/repo"
    }"#;

/// A `phony` command (the `<all>` root): no external tool argv.
const PHONY_COMMAND: &str = r#"
    "<all>": {
      "tool": "phony",
      "inputs": ["/derived/HelloApp.build/Hello.o"],
      "outputs": ["<all>"]
    }"#;

/// The T1 core: the shell commands ingest with the full argv verbatim,
/// the tool is the `args[0]` basename, the TU rides `-module-name`, and
/// non-shell commands are skipped (they carry no external argv).
#[test]
fn shell_commands_ingest_with_verbatim_argv_and_non_shell_commands_are_skipped() {
    let text = manifest_with_commands(&format!("{PHONY_COMMAND},{SWIFTC_COMMAND}"));
    let invocations = manifest::parse_llbuild_manifest(&text).expect("the manifest ingests");
    assert_eq!(
        invocations.len(),
        1,
        "only the shell command records an invocation: {invocations:?}"
    );
    let invocation = &invocations[0];
    assert_eq!(invocation.tu, "HelloApp", "the TU rides -module-name");
    assert_eq!(
        invocation.tool, "swiftc",
        "the tool is the args[0] basename"
    );
    assert_eq!(invocation.argv.len(), 8, "the argv is verbatim");
    assert_eq!(
        invocation.argv[0], "/Applications/Xcode.app/Developer/usr/bin/swiftc",
        "args[0] is the recorded tool path"
    );
    assert_eq!(invocation.argv[1], "-module-name");
    assert_eq!(
        invocation.working_directory.as_deref(),
        Some("/repo"),
        "the working directory records verbatim"
    );
    assert_eq!(
        invocation.description.as_deref(),
        Some("CompileSwift normal arm64 Hello.swift"),
    );
}

/// The `-module-name=value` spelling identifies the TU the same way (the
/// normalizer's spelling-equivalence rule applies at capture time too).
#[test]
fn tu_identification_accepts_the_equals_spelling_and_falls_back_to_description() {
    let without_module_name = SWIFTC_COMMAND
        .replace(
            "\"-module-name\", \"HelloApp\",",
            "\"-module-name=HelloApp\",",
        )
        .replace(
            "\"description\": \"CompileSwift normal arm64 Hello.swift\",",
            "\"description\": \"CompileSwift normal arm64 other.swift\",",
        );
    let text = manifest_with_commands(&without_module_name);
    let invocations = manifest::parse_llbuild_manifest(&text).expect("the manifest ingests");
    assert_eq!(
        invocations[0].tu, "HelloApp",
        "the = spelling identifies the TU"
    );

    // No -module-name at all: the TU falls back to the description label.
    let fallback = SWIFTC_COMMAND.replace("\"-module-name\", \"HelloApp\",", "\"-emit-object\",");
    let text = manifest_with_commands(&fallback);
    let invocations = manifest::parse_llbuild_manifest(&text).expect("the manifest ingests");
    assert_eq!(
        invocations[0].tu, "CompileSwift normal arm64 Hello.swift",
        "the TU falls back to the description label"
    );
}

/// Fail closed (P2: never silently skip): a shell command with no `args`,
/// non-string args entries, or an empty args array is an error; a
/// document without a `commands` section is an error; a non-JSON
/// document is an error. Every failure is the typed
/// `ExecError::ManifestInvalid` (HBR-1012).
#[test]
fn unparsable_manifests_fail_closed_with_the_typed_error() {
    let missing_args = manifest_with_commands(
        r#"
        "c1": {
          "tool": "shell",
          "description": "CompileSwift",
          "inputs": [],
          "outputs": []
        }"#,
    );
    let error = manifest::parse_llbuild_manifest(&missing_args)
        .expect_err("a shell command without args fails closed");
    assert!(
        matches!(error, ExecError::ManifestInvalid { .. }),
        "the typed manifest error: {error}"
    );
    assert!(
        error.diagnostic().message().contains("args"),
        "the diagnostic names the missing field: {}",
        error.diagnostic().message()
    );

    let empty_args = manifest_with_commands(
        r#"
        "c1": {
          "tool": "shell",
          "args": [],
          "inputs": [],
          "outputs": []
        }"#,
    );
    let error = manifest::parse_llbuild_manifest(&empty_args)
        .expect_err("an empty args array fails closed");
    assert!(matches!(error, ExecError::ManifestInvalid { .. }));

    let no_commands = r#"{"client": {"name": "basic", "version": 0}}"#;
    let error = manifest::parse_llbuild_manifest(no_commands)
        .expect_err("a document without commands fails closed");
    assert!(
        error.diagnostic().message().contains("commands"),
        "the diagnostic names the missing section: {}",
        error.diagnostic().message()
    );

    let not_json = "not a manifest at all";
    let error =
        manifest::parse_llbuild_manifest(not_json).expect_err("a non-JSON document fails closed");
    assert!(matches!(error, ExecError::ManifestInvalid { .. }));

    let non_string_args = manifest_with_commands(
        r#"
        "c1": {
          "tool": "shell",
          "args": ["/usr/bin/swiftc", 3],
          "inputs": [],
          "outputs": []
        }"#,
    );
    let error = manifest::parse_llbuild_manifest(&non_string_args)
        .expect_err("non-string args entries fail closed");
    assert!(matches!(error, ExecError::ManifestInvalid { .. }));
}

/// A command without `-module-name` and without a `description` still
/// ingests: the TU falls back to the llbuild command id (always present).
#[test]
fn tu_falls_back_to_the_command_id_when_nothing_else_names_it() {
    let bare = manifest_with_commands(
        r#"
        "ShellScript Phase": {
          "tool": "shell",
          "args": ["/bin/sh", "-c", "echo hi"]
        }"#,
    );
    let invocations = manifest::parse_llbuild_manifest(&bare).expect("the manifest ingests");
    assert_eq!(
        invocations,
        vec![ManifestInvocation {
            tu: String::from("ShellScript Phase"),
            tool: String::from("sh"),
            argv: vec![
                String::from("/bin/sh"),
                String::from("-c"),
                String::from("echo hi")
            ],
            working_directory: None,
            description: None,
        }],
        "the command id is the TU fallback"
    );
}

/// The real Xcode 26.4 build description task store shape: a `MessagePack`
/// document whose records include the `SwiftDriver` command line the build
/// ran (`builtin-SwiftDriver -- <swiftc> -module-name ...`). The helper
/// encodes the minimal nested-array `MessagePack` document a fixture needs
/// (str16 / array16 only), independent of any third-party codec.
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

fn swift_driver_task_store(module: &str) -> Vec<u8> {
    let driver = msgpack_array(&[
        msgpack_text("builtin-SwiftDriver"),
        msgpack_text("--"),
        msgpack_text(
            "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc",
        ),
        msgpack_text("-module-name"),
        msgpack_text(module),
        msgpack_text("-working-directory"),
        msgpack_text("/repo"),
    ]);
    let record = msgpack_array(&[
        msgpack_array(&[msgpack_text("Gate")]),
        msgpack_array(&[msgpack_text("ShellCommand"), msgpack_text("/usr/bin/touch")]),
        driver,
    ]);
    msgpack_array(&[record])
}

/// Xcode 26.4 persists Swift compilations in the llbuild manifest as
/// `tool = "swift-driver-compilation"` with no `args`; the `SwiftDriver`
/// command line the build ran lives in the sibling `task-store.msgpack`.
/// The task-store ingestion recovers that argv verbatim (the path starts
/// the argv, `-module-name` names the TU, `-working-directory` the
/// spawn directory) and never records the non-argv task arrays.
#[test]
fn task_store_swift_driver_invocations_are_recovered_verbatim() {
    let bytes = swift_driver_task_store("HelloApp");
    let invocations =
        manifest::parse_task_store_invocations(&bytes).expect("the task store ingests");
    assert_eq!(
        invocations.len(),
        1,
        "one SwiftDriver invocation: {invocations:?}"
    );
    let invocation = &invocations[0];
    assert_eq!(invocation.tool, "swiftc");
    assert_eq!(invocation.tu, "HelloApp", "the TU rides -module-name");
    assert_eq!(
        invocation.argv[0],
        "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/swiftc",
        "the SwiftDriver prefix is dropped, the recorded tool path leads"
    );
    assert_eq!(
        invocation.argv[1], "-module-name",
        "the argv stays verbatim"
    );
    assert_eq!(
        invocation.working_directory.as_deref(),
        Some("/repo"),
        "the spawn directory rides -working-directory"
    );
}

/// A task store without a `SwiftDriver` record yields no invocations (the
/// caller falls back to the manifest's shell commands), and a truncated
/// or invalid `MessagePack` document fails closed with the typed error.
#[test]
fn task_store_without_swift_driver_is_empty_and_invalid_bytes_fail_closed() {
    let no_driver = msgpack_array(&[msgpack_array(&[msgpack_text("Gate")])]);
    let invocations =
        manifest::parse_task_store_invocations(&no_driver).expect("the task store ingests");
    assert!(
        invocations.is_empty(),
        "no SwiftDriver record: {invocations:?}"
    );

    let truncated = &[0xdc, 0x00];
    let error = manifest::parse_task_store_invocations(truncated)
        .expect_err("a truncated task store fails closed");
    assert!(matches!(error, ExecError::ManifestInvalid { .. }));
}
