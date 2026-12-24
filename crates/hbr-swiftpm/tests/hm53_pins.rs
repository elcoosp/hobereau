//! HM-53 pin contract tests (`SwiftPM` VI: build-tool and command
//! plugins). Every acceptance pin from `milestones/HM-53.md` is quoted
//! verbatim above the test that encodes it (§10 testing tiers). The
//! plugin edge is the real plugin-binary argv driven through the
//! [`ToolDriver`] seam and scripted by the [`FakeDriver`] (the T2 tier:
//! real files on disk, zero real plugin invocations); the CAS is the
//! real [`hbr_cas::CasStore`] over a scratch root.

use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_cas::{ActionCache, CasStore, Digest};
use hbr_diag::Code;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::SwiftpmError;
use hbr_swiftpm::{
    PLUGIN_API_VERSION, PluginExecutable, PluginInput, PluginRunSpec, PluginUsage,
    compile_plugin_script, parse_manifest, parse_plugin_output, plugin_input_json, plugin_phase,
    run_build_tool_plugin,
};

/// The argv the host's sandbox wrapper gives `raw` under `root`: the
/// `sandbox-exec -p <profile>` prefix on macOS, `raw` unchanged on the
/// Linux T2 lane — the same [`hbr_trust::SandboxPolicy::wrap_argv`] the
/// host applies before the spawn.
fn wrapped_argv(root: &Path, reads: &[&str], writes: &[&str], raw: &[&str]) -> Vec<String> {
    let owned =
        |items: &[&str]| -> Vec<String> { items.iter().map(|item| (*item).to_owned()).collect() };
    let policy = hbr_trust::SandboxPolicy::from_declared(&owned(reads), &owned(writes))
        .expect("the fixture policy is valid");
    policy.wrap_argv(&owned(raw), root)
}

/// The plugin spawn's argv under `root`: the plugin binary and its input
/// document, wrapped by the declared read/write surface.
fn plugin_spawn_argv(root: &Path) -> Vec<String> {
    wrapped_argv(
        root,
        &["Sources/App/main.swift", "build/plugins/Gen/plugin"],
        &["build/plugins/Gen/work"],
        &[
            "build/plugins/Gen/plugin",
            "build/plugins/Gen/work/plugin-input.json",
        ],
    )
}

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-swiftpm-hm53-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Writes a fixture file under `root`, creating parent directories.
fn write(root: &Path, rel: &str, body: &str) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdirs");
    fs::write(&path, body).expect("write fixture file");
    path
}

// HM-53 A3: "An unsupported plugin API version yields a typed diagnostic
// naming the version."
#[test]
fn a3_unsupported_plugin_api_version_names_the_version() {
    let output = format!(
        r#"{{"apiVersion":{},"commands":[],"diagnostics":[]}}"#,
        PLUGIN_API_VERSION + 1
    );
    let error = parse_plugin_output(output.as_bytes()).expect_err("newer API must refuse");
    match &error {
        SwiftpmError::PluginApiUnsupported { version } => {
            assert_eq!(*version, PLUGIN_API_VERSION + 1);
        }
        other => panic!("expected PluginApiUnsupported, got {other:?}"),
    }
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code(),
        Code::from_str("HBR-0526").expect("valid code")
    );
    assert!(
        diagnostic
            .message()
            .contains(&format!("{}", PLUGIN_API_VERSION + 1)),
        "the diagnostic must name the version: {}",
        diagnostic.message()
    );
}

// HM-53 A3 (the lower bound): version 0 is outside the supported range
// and refuses with the same typed diagnostic.
#[test]
fn a3_version_zero_is_unsupported_too() {
    let output = r#"{"apiVersion":0,"commands":[],"diagnostics":[]}"#;
    let error = parse_plugin_output(output.as_bytes()).expect_err("version 0 must refuse");
    assert!(matches!(
        error,
        SwiftpmError::PluginApiUnsupported { version: 0 }
    ));
}

/// The supported API version round-trips: a plugin speaking the current
/// protocol parses into its build commands and diagnostics.
#[test]
fn plugin_output_round_trip_parses_commands_and_diagnostics() {
    let output = format!(
        r#"{{"apiVersion":{PLUGIN_API_VERSION},"commands":[{{"displayName":"Generate models","executable":"@repo/Tools/gen","arguments":["--out","@plugin/out/Models.swift"],"inputFiles":["@repo/Sources/App/spec.yaml"],"outputFiles":["@plugin/out/Models.swift"]}}],"diagnostics":[{{"severity":"warning","message":"deprecated option"}}]}}"#
    );
    let parsed = parse_plugin_output(output.as_bytes()).expect("current API parses");
    assert_eq!(parsed.commands.len(), 1);
    let command = &parsed.commands[0];
    assert_eq!(command.display_name, "Generate models");
    assert_eq!(command.executable, "@repo/Tools/gen");
    assert_eq!(command.output_files, vec!["@plugin/out/Models.swift"]);
    assert_eq!(parsed.diagnostics.len(), 1);
    assert_eq!(
        parsed.diagnostics[0].severity,
        hbr_swiftpm::PluginDiagnosticSeverity::Warning
    );
}

/// A malformed `PluginOutput` document refuses with the typed protocol
/// diagnostic (`HBR-0527`), never a panic.
#[test]
fn malformed_plugin_output_is_a_typed_diagnostic() {
    let error = parse_plugin_output(b"{not json").expect_err("malformed output refuses");
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-0527").expect("valid code")
    );
}

/// The manifest parser accepts the `plugins:` target argument and
/// preserves the declared usage (name, optional package reference) in
/// declaration order.
#[test]
fn manifest_parses_plugin_attachments_on_targets() {
    let root = FixtureGuard::new("attach");
    let manifest = write(
        root.path(),
        "Package.swift",
        r#"
// swift-tools-version:5.9
import PackageDescription
let package = Package(
    name: "App",
    targets: [
        .plugin(name: "GenPlugin", capability: .buildTool),
        .target(name: "App", plugins: [.plugin(name: "GenPlugin", package: nil),
                                       .plugin(name: "Remote", package: "Upstream")])
    ]
)
"#,
    );
    let text = fs::read_to_string(&manifest).expect("read");
    let loaded = parse_manifest(&text).expect("manifest parses");
    let app = loaded
        .targets
        .iter()
        .find(|t| t.name == "App")
        .expect("App target");
    assert_eq!(
        app.plugins,
        vec![
            PluginUsage {
                name: "GenPlugin".to_owned(),
                package: None,
            },
            PluginUsage {
                name: "Remote".to_owned(),
                package: Some("Upstream".to_owned()),
            },
        ]
    );
}

/// The `PluginInput` document is byte-deterministic: two builds of the
/// same input render identically (the digest the cache keys on).
#[test]
fn plugin_input_json_is_byte_deterministic() {
    let input = PluginInput {
        api_version: PLUGIN_API_VERSION,
        package: "App".to_owned(),
        target: "App".to_owned(),
        input_files: vec!["Sources/App/main.swift".to_owned()],
        plugin_work_dir: "build/plugins/Gen/work".to_owned(),
    };
    let first = plugin_input_json(&input);
    let second = plugin_input_json(&input);
    assert_eq!(first, second);
    assert!(
        first.contains("\"apiVersion\":1"),
        "carries the version: {first}"
    );
}

/// The wire paths are repo-relative (the child's cwd is the run root);
/// the document the runner writes carries the target identity and the
/// input list verbatim.
#[test]
fn plugin_input_carries_target_identity_and_inputs() {
    let input = PluginInput {
        api_version: PLUGIN_API_VERSION,
        package: "App".to_owned(),
        target: "App".to_owned(),
        input_files: vec!["Sources/App/main.swift".to_owned()],
        plugin_work_dir: "build/plugins/Gen/work".to_owned(),
    };
    let json = plugin_input_json(&input);
    assert!(json.contains("\"target\":\"App\""), "{json}");
    assert!(json.contains("Sources/App/main.swift"), "{json}");
    assert!(json.contains("build/plugins/Gen/work"), "{json}");
}

// HM-53 A2: "Plugin execution runs inside the sandbox with only declared
// directories writable."
#[test]
fn a2_plugin_execution_declares_only_the_work_directory_writable() {
    let root = FixtureGuard::new("a2-writable");
    write(root.path(), "Sources/App/main.swift", "print(1)\n");
    write(root.path(), "Plugins/Gen/main.swift", "// plugin source\n");
    fs::create_dir_all(root.path().join("build/plugins/Gen/work")).expect("work dir");
    // The compiled plugin binary (the compile step produced it).
    let binary = write(
        root.path(),
        "build/plugins/Gen/plugin",
        "\x7fELF-fake-plugin",
    );

    let spec = PluginRunSpec {
        plugin: PluginExecutable {
            name: "GenPlugin".to_owned(),
            executable: "build/plugins/Gen/plugin".to_owned(),
            digest: Digest::of_file(&binary).expect("fixture binary digests"),
        },
        package: "App".to_owned(),
        target: "App".to_owned(),
        input_files: vec!["Sources/App/main.swift".to_owned()],
        plugin_work_dir: "build/plugins/Gen/work".to_owned(),
        tool_fingerprint: "swiftc-fingerprint".to_owned(),
    };
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["build/plugins/Gen/plugin"],
        ToolResponse::plain(
            0,
            format!(r#"{{"apiVersion":{PLUGIN_API_VERSION},"commands":[],"diagnostics":[]}}"#)
                .into_bytes(),
            Vec::new(),
        ),
    )]);

    let outcome = run_build_tool_plugin(&spec, root.path(), &driver).expect("plugin run succeeds");

    // The declared surface: reads are the target inputs plus the plugin
    // binary; writes are exactly the plugin work directory.
    assert_eq!(outcome.policy.writes(), ["build/plugins/Gen/work"]);
    assert_eq!(
        outcome.policy.reads(),
        ["Sources/App/main.swift", "build/plugins/Gen/plugin",]
    );

    // The child saw the wrapped argv (sandbox-exec on macOS, raw on the
    // Linux T2 lane), the scrubbed empty env and the run root as cwd.
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "exactly one plugin invocation");
    let request = &invocations[0];
    assert_eq!(request.cwd, root.path());
    assert!(request.env.is_empty(), "the plugin env is scrubbed");
    assert_eq!(request.argv, plugin_spawn_argv(root.path()));

    // The input document landed in the (writable) work directory.
    let input_json =
        fs::read_to_string(root.path().join("build/plugins/Gen/work/plugin-input.json"))
            .expect("input document");
    assert!(input_json.contains("\"target\":\"App\""), "{input_json}");
}

/// The compile step synthesizes the `swiftc` invocation against
/// `PackagePlugin` through the [`ToolDriver`] seam and digests the produced
/// binary (the A4 key material).
#[test]
fn compile_plugin_script_drives_the_real_seam_and_digests_the_binary() {
    let root = FixtureGuard::new("compile");
    write(root.path(), "Plugins/Gen/main.swift", "// plugin source\n");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/plugins/Gen/plugin", b"\x7fELF-fake-plugin"),
    ]);

    let executable = compile_plugin_script(
        "GenPlugin",
        &["Plugins/Gen/main.swift".to_owned()],
        "App",
        "build/plugins/Gen/plugin",
        root.path(),
        &driver,
    )
    .expect("plugin compiles");

    assert_eq!(executable.name, "GenPlugin");
    assert_eq!(executable.executable, "build/plugins/Gen/plugin");
    assert_eq!(
        executable.digest,
        Digest::of_file(&root.path().join("build/plugins/Gen/plugin"))
            .expect("compiled binary digests"),
        "the digest is the produced binary's content digest"
    );
    let request = &driver.invocations()[0];
    assert_eq!(
        request.argv,
        vec![
            "swiftc".to_owned(),
            "-emit-executable".to_owned(),
            "-parse-as-library".to_owned(),
            "-package-name".to_owned(),
            "App".to_owned(),
            "-enable-experimental-feature".to_owned(),
            "PackagePlugin".to_owned(),
            "Plugins/Gen/main.swift".to_owned(),
            "-o".to_owned(),
            "build/plugins/Gen/plugin".to_owned(),
        ]
    );
}

/// A failed plugin run is a typed diagnostic (`HBR-0528`) carrying the
/// stderr tail — never an invented success.
#[test]
fn failed_plugin_run_is_a_typed_diagnostic() {
    let root = FixtureGuard::new("failed");
    write(root.path(), "Sources/App/main.swift", "print(1)\n");
    let binary = write(
        root.path(),
        "build/plugins/Gen/plugin",
        "\x7fELF-fake-plugin",
    );
    let spec = PluginRunSpec {
        plugin: PluginExecutable {
            name: "GenPlugin".to_owned(),
            executable: "build/plugins/Gen/plugin".to_owned(),
            digest: Digest::of_file(&binary).expect("fixture binary digests"),
        },
        package: "App".to_owned(),
        target: "App".to_owned(),
        input_files: vec!["Sources/App/main.swift".to_owned()],
        plugin_work_dir: "build/plugins/Gen/work".to_owned(),
        tool_fingerprint: "swiftc-fingerprint".to_owned(),
    };
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["build/plugins/Gen/plugin"],
        ToolResponse::plain(
            1,
            Vec::new(),
            b"plugin crashed: cannot open package database".to_vec(),
        ),
    )]);

    let error = run_build_tool_plugin(&spec, root.path(), &driver).expect_err("failed run");
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-0528").expect("valid code")
    );
    assert!(
        error.diagnostic().message().contains("plugin crashed"),
        "the stderr tail rides the message: {}",
        error.diagnostic().message()
    );
}

/// A sandboxed plugin that touches something undeclared surfaces the
/// violation as the trust model's own diagnostic (`HBR-2802`) — codes
/// are never minted twice.
#[test]
fn sandboxed_plugin_violation_reuses_the_trust_diagnostic() {
    let root = FixtureGuard::new("violation");
    write(root.path(), "Sources/App/main.swift", "print(1)\n");
    let binary = write(
        root.path(),
        "build/plugins/Gen/plugin",
        "\x7fELF-fake-plugin",
    );
    let spec = PluginRunSpec {
        plugin: PluginExecutable {
            name: "GenPlugin".to_owned(),
            executable: "build/plugins/Gen/plugin".to_owned(),
            digest: Digest::of_file(&binary).expect("fixture binary digests"),
        },
        package: "App".to_owned(),
        target: "App".to_owned(),
        input_files: vec!["Sources/App/main.swift".to_owned()],
        plugin_work_dir: "build/plugins/Gen/work".to_owned(),
        tool_fingerprint: "swiftc-fingerprint".to_owned(),
    };
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["build/plugins/Gen/plugin"],
        ToolResponse::plain(
            1,
            Vec::new(),
            b"sandbox-exec: /etc/passwd: Operation not permitted".to_vec(),
        ),
    )]);

    let error = run_build_tool_plugin(&spec, root.path(), &driver).expect_err("violation");
    assert_eq!(
        error.diagnostic().code(),
        Code::from_str("HBR-2802").expect("valid code")
    );
}

/// Builds a one-plugin fixture: the compiled binary, one target input,
/// the work directory, and a fake driver scripted for the plugin run and
/// one emitted build command that writes `Generated.swift`.
struct PhaseFixture {
    root: FixtureGuard,
    spec: PluginRunSpec,
    driver: FakeDriver,
    generated: &'static str,
}

impl PhaseFixture {
    fn new(name: &str, tool_fingerprint: &str) -> Self {
        let root = FixtureGuard::new(name);
        write(root.path(), "Sources/App/main.swift", "print(1)\n");
        let binary = write(
            root.path(),
            "build/plugins/Gen/plugin",
            "\x7fELF-fake-plugin",
        );
        let spec = PluginRunSpec {
            plugin: PluginExecutable {
                name: "GenPlugin".to_owned(),
                executable: "build/plugins/Gen/plugin".to_owned(),
                digest: Digest::of_file(&binary).expect("fixture binary digests"),
            },
            package: "App".to_owned(),
            target: "App".to_owned(),
            input_files: vec!["Sources/App/main.swift".to_owned()],
            plugin_work_dir: "build/plugins/Gen/work".to_owned(),
            tool_fingerprint: tool_fingerprint.to_owned(),
        };
        let generated = "build/plugins/Gen/work/Generated.swift";
        let output = format!(
            r#"{{"apiVersion":{PLUGIN_API_VERSION},"commands":[{{"displayName":"Generate models","executable":"Tools/gen","arguments":["--quiet"],"inputFiles":["Sources/App/main.swift"],"outputFiles":["{generated}"]}}],"diagnostics":[]}}"#
        );
        let driver = FakeDriver::new(vec![
            ScriptStep::new(
                &["build/plugins/Gen/plugin"],
                ToolResponse::plain(0, output.into_bytes(), Vec::new()),
            ),
            ScriptStep::new(
                &["Tools/gen"],
                ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(generated, b"generated model sources"),
        ]);
        PhaseFixture {
            root,
            spec,
            driver,
            generated,
        }
    }

    fn path(&self) -> &Path {
        self.root.path()
    }
}

// HM-53 A1: "A build tool plugin's buildCommand outputs become inputs to
// the owning target's compile action and are ordered before it."
#[test]
fn a1_build_command_outputs_become_ordered_compile_inputs() {
    let fixture = PhaseFixture::new("a1-ordering", "swiftc-fingerprint");
    let cas = CasStore::open(&fixture.path().join("cas")).expect("cas opens");
    let cache = ActionCache::open(&fixture.path().join("cache")).expect("cache opens");

    let plan = plugin_phase(
        &[&fixture.spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    )
    .expect("plugin phase succeeds");

    // The emitted command's output is the plan's first compile input and
    // carries the digest of what actually landed on disk.
    assert_eq!(plan.target_inputs.len(), 2, "plugin output + target source");
    let first = &plan.target_inputs[0];
    assert_eq!(first.path, fixture.generated);
    assert!(first.from_plugin, "the generated input is plugin-emitted");
    assert_eq!(
        first.digest,
        Digest::of_file(&fixture.path().join(fixture.generated)).expect("output digests"),
        "the compile input digest is the produced file's content digest"
    );
    // The target's own sources follow — ordered AFTER the plugin outputs.
    assert_eq!(plan.target_inputs[1].path, "Sources/App/main.swift");
    assert!(!plan.target_inputs[1].from_plugin);

    // The run's action key rides the plan: the compile preimage embeds it
    // (the macro-plugin edge convention — constructive-trace ordering).
    assert_eq!(plan.plugin_keys.len(), 1);
    assert_eq!(plan.plugin_keys[0], plan.runs[0].key);
    assert_eq!(plan.runs[0].output.commands.len(), 1);
}

/// A compile-input edit invalidates the plugin key: different input
/// digests build a different key and the phase re-runs the plugin and
/// its commands.
#[test]
fn plugin_phase_key_sensitivity_input_edit() {
    let mut fixture = PhaseFixture::new("a4-input-edit", "swiftc-fingerprint");
    let cas = CasStore::open(&fixture.path().join("cas")).expect("cas opens");
    let cache = ActionCache::open(&fixture.path().join("cache")).expect("cache opens");
    plugin_phase(
        &[&fixture.spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    )
    .expect("first phase");

    // Edit the target input the plugin consumed, then re-phase against a
    // fresh (empty) fake driver: the edited input changed the key, so the
    // phase re-runs and the driver has no scripted steps for it.
    write(fixture.path(), "Sources/App/main.swift", "print(2)\n");
    fixture.driver = FakeDriver::new(Vec::new());

    let second = plugin_phase(
        &[&fixture.spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    );
    // The edited input changed the key; the phase reports the honest
    // failure instead of replaying a stale result.
    assert!(second.is_err(), "an edited input must not hit the old key");
}

// HM-53 A4: "Plugin results are cached by plugin binary digest, input
// digests and tool fingerprints."
#[test]
fn a4_plugin_results_cached_by_binary_inputs_and_fingerprints() {
    let mut fixture = PhaseFixture::new("a4-cache", "swiftc-fingerprint");
    let cas = CasStore::open(&fixture.path().join("cas")).expect("cas opens");
    let cache = ActionCache::open(&fixture.path().join("cache")).expect("cache opens");

    let first = plugin_phase(
        &[&fixture.spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    )
    .expect("first run");
    assert!(!first.runs[0].from_cache);
    let first_invocations = fixture.driver.invocations().len();
    assert!(first_invocations >= 2, "plugin + emitted command ran");
    let generated_before =
        fs::read_to_string(fixture.path().join(fixture.generated)).expect("generated file");

    // The second phase over identical inputs replays from the cache:
    // zero driver invocations, outputs restored from CAS.
    fixture.driver = FakeDriver::new(Vec::new());
    let second = plugin_phase(
        &[&fixture.spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    )
    .expect("second run");
    assert!(second.runs[0].from_cache, "the result replays");
    assert!(
        fixture.driver.invocations().is_empty(),
        "a cache hit never spawns the plugin or its commands"
    );
    assert_eq!(second.plugin_keys, first.plugin_keys, "the key is stable");
    assert_eq!(
        fs::read_to_string(fixture.path().join(fixture.generated)).expect("replayed file"),
        generated_before,
        "the replay restores exactly the recorded outputs"
    );
    assert_eq!(second.target_inputs, first.target_inputs);

    // A different tool fingerprint builds a different key: the phase
    // re-runs (the empty fake refuses the unmatched argv — the honest
    // failure of a re-run, not a stale hit).
    let mut other_spec = fixture.spec.clone();
    other_spec.tool_fingerprint = "other-toolchain".to_owned();
    let miss = plugin_phase(
        &[&other_spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    );
    assert!(miss.is_err(), "a new fingerprint must miss, not replay");
}

/// The command execution is sandboxed too: the emitted command's policy
/// reads are its inputs plus its executable, writes are exactly its
/// declared outputs.
#[test]
fn emitted_command_declares_its_own_surface() {
    let fixture = PhaseFixture::new("command-surface", "swiftc-fingerprint");
    let cas = CasStore::open(&fixture.path().join("cas")).expect("cas opens");
    let cache = ActionCache::open(&fixture.path().join("cache")).expect("cache opens");

    let plan = plugin_phase(
        &[&fixture.spec],
        fixture.path(),
        &fixture.driver,
        &cas,
        &cache,
    )
    .expect("phase succeeds");

    let command = &plan.runs[0].commands[0];
    assert_eq!(command.display_name, "Generate models");
    assert_eq!(command.executable, "Tools/gen");
    assert_eq!(command.writes, ["build/plugins/Gen/work/Generated.swift"]);
    assert_eq!(command.reads, ["Sources/App/main.swift", "Tools/gen"]);
    assert!(command.from_cache.is_none(), "the first run executed");
}
