//! The `SwiftPM` plugin seam (HM-53, docs/ARCHITECTURE.md §A.5 importer
//! lane): the typed `PluginInput`/`PluginOutput` wire protocol between
//! the runner and a build-tool plugin, the unsupported-API-version gate
//! (A3: a plugin speaking a newer protocol yields a typed diagnostic
//! naming the version) and the byte-deterministic input rendering the
//! cache keys on (A4).
//!
//! The plugin wire protocol is `SwiftPM`-internal API (HM-53 risk
//! table), so the runner pins the protocol shape it speaks: the input
//! document carries the supported [`PLUGIN_API_VERSION`], the target
//! identity and its declared inputs; the output document echoes the
//! version the plugin was built for and enumerates the emitted build
//! commands and diagnostics. A plugin whose version leaves the
//! supported `1..=PLUGIN_API_VERSION` range refuses with
//! `HBR-0526` before any command is consumed; a document that does not
//! match the schema refuses with `HBR-0527`. All paths ride the
//! hermetic token space (`@repo/…`, `@plugin/…`) — never absolute paths
//! (§6).

use std::path::Path;

use hbr_cas::{
    ActionCache, ActionKey, CasStore, Domain, KeyBuilder, ManifestEntry, OutputManifest,
};
use hbr_fs::PathToken;
use serde::Deserialize;
use serde::Serialize;

use crate::error::{SwiftpmError, SwiftpmResult};

/// The plugin API version this runner speaks (HM-53). A plugin built
/// against a newer protocol refuses with a typed diagnostic naming the
/// version it required (A3).
pub const PLUGIN_API_VERSION: u32 = 1;

/// The input document the runner hands the plugin: the supported API
/// version, the package and target identity, the target's declared
/// input files and the plugin's writable work directory — all as
/// hermetic tokens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInput {
    /// The API version the runner speaks ([`PLUGIN_API_VERSION`]).
    pub api_version: u32,
    /// The package name.
    pub package: String,
    /// The target the plugin runs for.
    pub target: String,
    /// The target's declared input files (hermetic tokens, sorted).
    pub input_files: Vec<String>,
    /// The plugin's writable work directory (hermetic token).
    pub plugin_work_dir: String,
}

/// Renders the input document bytes the runner writes into the plugin's
/// work directory. Byte-deterministic: struct field order is the wire
/// order and every collection rides the document verbatim (the caller
/// sorts), so the same input renders the same bytes on every host (A4's
/// key material).
///
/// # Panics
///
/// Panics when `serde_json` refuses to serialize `input` — impossible
/// for a document of strings, integers and string lists, and stated
/// here so the determinism contract is explicit.
#[must_use]
pub fn plugin_input_json(input: &PluginInput) -> String {
    serde_json::to_string(input).expect("plugin input cannot fail to serialize")
}

/// One `buildCommand` (or `prebuildCommand`) the plugin emitted: the
/// executable to run (hermetic token), its arguments and the declared
/// input/output files.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginBuildCommand {
    /// The human-readable command name diagnostics carry.
    pub display_name: String,
    /// The executable token (`@repo/Tools/gen`, `@cas/<digest>`).
    pub executable: String,
    /// The argument tokens, verbatim.
    pub arguments: Vec<String>,
    /// The declared input files (hermetic tokens).
    pub input_files: Vec<String>,
    /// The declared output files (hermetic tokens, inside the plugin
    /// work directory — A2).
    pub output_files: Vec<String>,
}

/// The severity of a plugin-emitted diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginDiagnosticSeverity {
    /// A warning — surfaced, never fatal.
    Warning,
    /// A remark — surfaced, never fatal.
    Remark,
    /// An error — the plugin phase fails.
    Error,
}

/// One diagnostic the plugin emitted while deciding its commands.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginDiagnostic {
    /// The severity.
    pub severity: PluginDiagnosticSeverity,
    /// The message text.
    pub message: String,
}

/// The output document the plugin writes to stdout: the API version the
/// plugin was built for and the commands plus diagnostics it emitted.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginOutput {
    /// The API version the plugin requires.
    pub api_version: u32,
    /// The emitted build commands, in plugin order.
    pub commands: Vec<PluginBuildCommand>,
    /// The emitted diagnostics, in plugin order.
    pub diagnostics: Vec<PluginDiagnostic>,
}

/// Parses and version-gates one `PluginOutput` document.
///
/// # Errors
///
/// [`SwiftpmError::PluginOutputInvalid`] (`HBR-0527`) when the bytes do
/// not match the schema, and
/// [`SwiftpmError::PluginApiUnsupported`] (`HBR-0526`) — naming the
/// version — when the plugin requires an API version outside the
/// supported range `1..=PLUGIN_API_VERSION` (A3: a newer protocol is
/// never silently consumed, and version 0 is not a protocol).
pub fn parse_plugin_output(bytes: &[u8]) -> SwiftpmResult<PluginOutput> {
    let output: PluginOutput =
        serde_json::from_slice(bytes).map_err(|error| SwiftpmError::PluginOutputInvalid {
            detail: error.to_string(),
        })?;
    if output.api_version == 0 || output.api_version > PLUGIN_API_VERSION {
        return Err(SwiftpmError::PluginApiUnsupported {
            version: output.api_version,
        });
    }
    Ok(output)
}

/// One compiled plugin executable the phase runs: the identity, the
/// repo-relative binary path and the binary's content digest (the A4
/// key material — an edited plugin re-runs, a cached one replays).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginExecutable {
    /// The plugin target name.
    pub name: String,
    /// The repo-relative path of the compiled plugin binary.
    pub executable: String,
    /// The binary's BLAKE3 content digest.
    pub digest: hbr_cas::Digest,
}

/// One sandboxed build-tool plugin run: everything the run declares and
/// keys on. Paths are repo-relative (the child's cwd is the run root);
/// nothing here is absolute, wall-clock or host-derived (§6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRunSpec {
    /// The compiled plugin executable.
    pub plugin: PluginExecutable,
    /// The package name (rides the input document).
    pub package: String,
    /// The owning target the plugin runs for.
    pub target: String,
    /// The owning target's input files, repo-relative. Sorted here —
    /// the declared read set and the key never depend on caller order.
    pub input_files: Vec<String>,
    /// The plugin's writable work directory, repo-relative (A2: the
    /// only declared write surface).
    pub plugin_work_dir: String,
    /// The probed fingerprint of the toolchain that compiled the plugin
    /// binary (A4: tool fingerprints key the result).
    pub tool_fingerprint: String,
}

/// The outcome of one sandboxed plugin run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRunOutcome {
    /// The parsed (and version-gated) plugin output.
    pub output: PluginOutput,
    /// The declared policy the run executed under (A2 evidence: the
    /// writes are exactly the plugin work directory).
    pub policy: hbr_trust::SandboxPolicy,
    /// The content digest of the `PluginInput` document the run wrote
    /// (A4 key material — an input change re-runs).
    pub input_digest: hbr_cas::Digest,
}

/// The declared sandbox policy for one build-tool plugin run (A2):
/// reads are the owning target's input files plus the plugin binary;
/// the writes are exactly the plugin work directory. The trust model
/// denies everything else — network included — by default.
///
/// # Errors
///
/// [`SwiftpmError::PluginProfileRefused`] (the trust model's `HBR-2806`
/// — codes are never minted twice) when a declared path is absolute,
/// escaping or empty.
pub fn plugin_sandbox_policy(spec: &PluginRunSpec) -> SwiftpmResult<hbr_trust::SandboxPolicy> {
    let mut reads = spec.input_files.clone();
    reads.push(spec.plugin.executable.clone());
    reads.sort();
    reads.dedup();
    let writes = [spec.plugin_work_dir.clone()];
    hbr_trust::SandboxPolicy::from_declared(&reads, &writes).map_err(|error| {
        SwiftpmError::PluginProfileRefused {
            detail: error.to_string(),
        }
    })
}

/// Compiles one plugin's sources against `PackagePlugin` through the
/// [`hbr_exec::ToolDriver`] seam and digests the produced binary. The
/// synthesized argv is the honest phase-1 subset of the real
/// `swiftc` plugin build (`swiftc -emit-executable -parse-as-library
/// -package-name <pkg> -enable-experimental-feature PackagePlugin
/// <sources> -o <binary>`); the `PackagePlugin` module directory rides
/// the toolchain fingerprint, not an absolute path in the key.
///
/// # Errors
///
/// [`SwiftpmError::PluginRunFailed`] (`HBR-0528`) when the compile
/// subprocess fails, [`SwiftpmError::PluginProfileRefused`] when the
/// produced binary never materialized.
pub fn compile_plugin_script(
    name: &str,
    sources: &[String],
    package: &str,
    out_binary: &str,
    root: &Path,
    driver: &dyn hbr_exec::ToolDriver,
) -> SwiftpmResult<PluginExecutable> {
    let mut argv = vec![
        "swiftc".to_owned(),
        "-emit-executable".to_owned(),
        "-parse-as-library".to_owned(),
        "-package-name".to_owned(),
        package.to_owned(),
        "-enable-experimental-feature".to_owned(),
        "PackagePlugin".to_owned(),
    ];
    argv.extend(sources.iter().cloned());
    argv.push("-o".to_owned());
    argv.push(out_binary.to_owned());
    let request = hbr_exec::ToolRequest::new(
        &argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        "plugin-compile",
    );
    let response = driver
        .run(&request)
        .map_err(|diagnostic| SwiftpmError::PluginRunFailed {
            plugin: name.to_owned(),
            exit: -1,
            detail: diagnostic.message().to_owned(),
        })?;
    if response.exit != 0 {
        return Err(SwiftpmError::PluginRunFailed {
            plugin: name.to_owned(),
            exit: response.exit,
            detail: stderr_tail(&response),
        });
    }
    let path = root.join(out_binary);
    let digest =
        hbr_cas::Digest::of_file(&path).map_err(|error| SwiftpmError::PluginProfileRefused {
            detail: format!("the compiled plugin {out_binary} never materialized: {error}"),
        })?;
    Ok(PluginExecutable {
        name: name.to_owned(),
        executable: out_binary.to_owned(),
        digest,
    })
}

/// Runs one build-tool plugin under the HM-52 declared sandbox (A2)
/// through the [`hbr_exec::ToolDriver`] seam: writes the
/// byte-deterministic [`PluginInput`] document into the work directory,
/// executes the plugin binary with the wrapped argv and the scrubbed
/// empty env, and parses the version-gated [`PluginOutput`] from the
/// child's stdout.
///
/// # Errors
///
/// [`SwiftpmError::PluginProfileRefused`] (`HBR-2806`) when the declared
/// surface is not a policy, [`SwiftpmError::PluginViolation`] (the trust
/// model's `HBR-2802`) when the failure carries a recognizable sandbox
/// refusal, [`SwiftpmError::PluginRunFailed`] (`HBR-0528`) on any other
/// failed run, [`SwiftpmError::PluginOutputInvalid`] (`HBR-0527`) /
/// [`SwiftpmError::PluginApiUnsupported`] (`HBR-0526`) from the output
/// parse.
pub fn run_build_tool_plugin(
    spec: &PluginRunSpec,
    root: &Path,
    driver: &dyn hbr_exec::ToolDriver,
) -> SwiftpmResult<PluginRunOutcome> {
    let policy = plugin_sandbox_policy(spec)?;
    let input = PluginInput {
        api_version: PLUGIN_API_VERSION,
        package: spec.package.clone(),
        target: spec.target.clone(),
        input_files: spec.input_files.clone(),
        plugin_work_dir: spec.plugin_work_dir.clone(),
    };
    let input_json = plugin_input_json(&input);
    let input_path = format!("{}/plugin-input.json", spec.plugin_work_dir);
    let absolute = root.join(&input_path);
    if let Some(parent) = absolute.parent() {
        std::fs::create_dir_all(parent).map_err(|error| SwiftpmError::PluginProfileRefused {
            detail: format!("the plugin work directory is unusable: {error}"),
        })?;
    }
    std::fs::write(&absolute, input_json.as_bytes()).map_err(|error| {
        SwiftpmError::PluginProfileRefused {
            detail: format!("the input document is unwritable: {error}"),
        }
    })?;
    let input_digest = hbr_cas::Digest::of_bytes(input_json.as_bytes());

    let argv = vec![spec.plugin.executable.clone(), input_path.clone()];
    let argv = policy.wrap_argv(&argv, root);
    let mut request = hbr_exec::ToolRequest::new(
        &argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        "plugin",
    );
    // §6: the driver never merges the parent environment — the plugin
    // child receives the empty scrubbed whitelist, exactly.
    request.env = std::collections::BTreeMap::new();
    let response = driver
        .run(&request)
        .map_err(|diagnostic| SwiftpmError::PluginRunFailed {
            plugin: spec.plugin.name.clone(),
            exit: -1,
            detail: diagnostic.message().to_owned(),
        })?;
    if response.exit != 0 {
        if let Some(violation) = hbr_trust::scan_stderr(&response.stderr) {
            return Err(SwiftpmError::PluginViolation {
                plugin: spec.plugin.name.clone(),
                detail: hbr_trust::violation_detail(&violation),
            });
        }
        return Err(SwiftpmError::PluginRunFailed {
            plugin: spec.plugin.name.clone(),
            exit: response.exit,
            detail: stderr_tail(&response),
        });
    }
    let output = parse_plugin_output(&response.stdout)?;
    Ok(PluginRunOutcome {
        output,
        policy,
        input_digest,
    })
}

/// The last stderr line a failed run carries into diagnostics (the
/// `ScriptSpec` convention: the tail names the cause, never the dump).
fn stderr_tail(response: &hbr_exec::ToolResponse) -> String {
    let stderr = String::from_utf8_lossy(&response.stderr);
    stderr
        .lines()
        .next_back()
        .unwrap_or("no stderr captured")
        .to_owned()
}

/// One emitted build command as the phase executed it: the plugin's
/// declaration plus the declared sandbox surface the execution ran
/// under (A2) and whether the result replayed from CAS (A4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCommandRecord {
    /// The human-readable command name diagnostics carry.
    pub display_name: String,
    /// The repo-relative executable.
    pub executable: String,
    /// The argument tokens, verbatim.
    pub arguments: Vec<String>,
    /// The declared input files, repo-relative.
    pub input_files: Vec<String>,
    /// The declared output files, repo-relative.
    pub output_files: Vec<String>,
    /// The declared read surface of the execution (the inputs plus the
    /// executable — sorted).
    pub reads: Vec<String>,
    /// The declared write surface of the execution (exactly the outputs
    /// — sorted).
    pub writes: Vec<String>,
    /// `None` when the command executed; `Some(true)` when the phase
    /// replayed the recorded result from CAS.
    pub from_cache: Option<bool>,
    /// The `(path, digest)` pairs of the declared outputs, in
    /// declaration order — the A1 compile inputs.
    pub outputs: Vec<(String, hbr_cas::Digest)>,
}

/// One attached plugin's phase result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRunRecord {
    /// The parsed plugin output (its diagnostics ride here for the
    /// consumer to surface).
    pub output: PluginOutput,
    /// The executed commands, in plugin order.
    pub commands: Vec<PluginCommandRecord>,
    /// The CAS action key the result is cached under (A4: plugin binary
    /// digest, input digests and tool fingerprints).
    pub key: ActionKey,
    /// Whether the whole result replayed from CAS.
    pub from_cache: bool,
}

/// One compile input of the owning target, in the order the compile
/// action must consume it (A1: the plugin outputs first, the target's
/// own sources after).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetInput {
    /// The repo-relative path.
    pub path: String,
    /// The content digest of what landed (or was replayed).
    pub digest: hbr_cas::Digest,
    /// `true` when a plugin's build command produced the input.
    pub from_plugin: bool,
}

/// The plugin phase of one target: every attached plugin ran (or
/// replayed) sandboxed and the emitted build-command outputs are the
/// target's compile inputs, ordered before the target's own sources.
/// The compile stage consumes [`PluginPhasePlan::target_inputs`] and
/// embeds [`PluginPhasePlan::plugin_keys`] in its preimage — the
/// macro-plugin edge convention (HM-44): the plugin actions are graph
/// dependencies of the compile through constructive traces, so the
/// plugin outputs are ordered before the compile consumes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPhasePlan {
    /// One record per attached plugin, in attachment order.
    pub runs: Vec<PluginRunRecord>,
    /// The owning target's compile inputs, ordered: plugin outputs
    /// first (A1), then the target's own inputs.
    pub target_inputs: Vec<TargetInput>,
    /// The action keys the compile preimage embeds, in attachment
    /// order.
    pub plugin_keys: Vec<ActionKey>,
}

/// Runs the plugin phase of one target: every attached plugin executes
/// sandboxed under its declared policy (A2) and its emitted build
/// commands execute with their own declared surface; the results cache
/// under the `Domain::Plugin` action key (A4 — a hit replays the
/// recorded outputs through the [`CasStore`] and never spawns the
/// plugin or its commands).
///
/// # Errors
///
/// [`SwiftpmError::PluginProfileRefused`] (`HBR-2806`) when a declared
/// surface is not a policy, [`SwiftpmError::PluginRunFailed`]
/// (`HBR-0528`) on a failed plugin/command run or an unreadable
/// declared input, [`SwiftpmError::PluginViolation`] (`HBR-2802`) on a
/// recognizable sandbox refusal, and the protocol diagnostics
/// (`HBR-0526`/`HBR-0527`) from the output parse.
pub fn plugin_phase(
    specs: &[&PluginRunSpec],
    root: &Path,
    driver: &dyn hbr_exec::ToolDriver,
    cas: &CasStore,
    cache: &ActionCache,
) -> SwiftpmResult<PluginPhasePlan> {
    let mut runs = Vec::with_capacity(specs.len());
    let mut plugin_keys = Vec::with_capacity(specs.len());
    let mut target_inputs: Vec<TargetInput> = Vec::new();
    for spec in specs {
        let record = run_cached_plugin(spec, root, driver, cas, cache)?;
        for command in &record.commands {
            for (path, digest) in &command.outputs {
                target_inputs.push(TargetInput {
                    path: path.clone(),
                    digest: *digest,
                    from_plugin: true,
                });
            }
        }
        plugin_keys.push(record.key.clone());
        runs.push(record);
    }
    // The owning target's own inputs follow the plugin outputs (A1).
    for spec in specs {
        for (path, digest) in declared_input_digests(spec, root)? {
            target_inputs.push(TargetInput {
                path,
                digest,
                from_plugin: false,
            });
        }
    }
    Ok(PluginPhasePlan {
        runs,
        target_inputs,
        plugin_keys,
    })
}

/// Runs (or replays) one attached plugin: the consult first, the
/// sandboxed run plus command executions on a miss, the manifest
/// replay on a hit.
fn run_cached_plugin(
    spec: &PluginRunSpec,
    root: &Path,
    driver: &dyn hbr_exec::ToolDriver,
    cas: &CasStore,
    cache: &ActionCache,
) -> SwiftpmResult<PluginRunRecord> {
    let policy = plugin_sandbox_policy(spec)?;
    let digests = declared_input_digests(spec, root)?;
    let key = plugin_action_key(spec, &policy, root, &digests);

    if let Some(manifest) = cache
        .get(&key)
        .map_err(|error| replay_failed(&spec.plugin.name, error))?
    {
        manifest
            .replay(cas, root)
            .map_err(|error| replay_failed(&spec.plugin.name, error))?;
        return replayed_record(spec, root, key, &manifest);
    }

    let outcome = run_build_tool_plugin(spec, root, driver)?;
    let output_json =
        serde_json::to_string(&outcome.output).expect("plugin output cannot fail to serialize");
    let output_bytes = output_json.into_bytes();
    let output_path = format!("{}/plugin-output.json", spec.plugin_work_dir);
    write_work_file(root, &output_path, &output_bytes)?;
    cas.put_content(&output_bytes)
        .map_err(|error| replay_failed(&spec.plugin.name, error))?;

    let mut commands = Vec::with_capacity(outcome.output.commands.len());
    let mut manifest = OutputManifest::new();
    manifest.push(ManifestEntry {
        path: output_path.clone(),
        digest: hbr_cas::Digest::of_bytes(&output_bytes),
        mode: 0o644,
    });
    for command in &outcome.output.commands {
        let outputs = execute_command(command, root, driver)?;
        for (path, digest) in &outputs {
            let bytes = std::fs::read(root.join(path)).map_err(|error| {
                SwiftpmError::PluginProfileRefused {
                    detail: format!("the declared output {path:?} is unreadable: {error}"),
                }
            })?;
            cas.put_content(&bytes)
                .map_err(|error| replay_failed(&spec.plugin.name, error))?;
            manifest.push(ManifestEntry {
                path: path.clone(),
                digest: *digest,
                mode: file_mode(&root.join(path)),
            });
        }
        commands.push(PluginCommandRecord {
            display_name: command.display_name.clone(),
            executable: command.executable.clone(),
            arguments: command.arguments.clone(),
            input_files: command.input_files.clone(),
            output_files: command.output_files.clone(),
            reads: declared_command_reads(command),
            writes: command.output_files.clone(),
            from_cache: None,
            outputs,
        });
    }
    cache
        .put(&key, &manifest)
        .map_err(|error| replay_failed(&spec.plugin.name, error))?;
    Ok(PluginRunRecord {
        output: outcome.output,
        commands,
        key,
        from_cache: false,
    })
}

/// Rebuilds the run record from a replayed manifest: the first entry is
/// the `PluginOutput` document, the following entries are the commands'
/// outputs in declaration order. The manifest that names anything else
/// is refused — a lying manifest never replays as if honest.
fn replayed_record(
    spec: &PluginRunSpec,
    root: &Path,
    key: ActionKey,
    manifest: &OutputManifest,
) -> SwiftpmResult<PluginRunRecord> {
    let output_path = format!("{}/plugin-output.json", spec.plugin_work_dir);
    let Some(entry) = manifest.entries.iter().find(|e| e.path == output_path) else {
        return Err(SwiftpmError::PluginProfileRefused {
            detail: format!(
                "the recorded manifest of {} is missing its output document",
                spec.plugin.name
            ),
        });
    };
    let bytes = std::fs::read(root.join(&entry.path)).map_err(|error| {
        SwiftpmError::PluginProfileRefused {
            detail: format!("the replayed output document is unreadable: {error}"),
        }
    })?;
    let output = parse_plugin_output(&bytes)?;
    let mut replayed = manifest
        .entries
        .iter()
        .filter(|e| e.path != output_path)
        .map(|e| (e.path.clone(), e.digest));
    let mut commands = Vec::with_capacity(output.commands.len());
    for command in &output.commands {
        let mut outputs = Vec::with_capacity(command.output_files.len());
        for path in &command.output_files {
            let Some((recorded, digest)) = replayed.next() else {
                return Err(SwiftpmError::PluginProfileRefused {
                    detail: format!(
                        "the recorded manifest of {} is missing the output {path:?}",
                        spec.plugin.name
                    ),
                });
            };
            if &recorded != path {
                return Err(SwiftpmError::PluginProfileRefused {
                    detail: format!(
                        "the recorded manifest of {} names {recorded:?} where {path:?} was \
                         declared",
                        spec.plugin.name
                    ),
                });
            }
            outputs.push((path.clone(), digest));
        }
        commands.push(PluginCommandRecord {
            display_name: command.display_name.clone(),
            executable: command.executable.clone(),
            arguments: command.arguments.clone(),
            input_files: command.input_files.clone(),
            output_files: command.output_files.clone(),
            reads: declared_command_reads(command),
            writes: command.output_files.clone(),
            from_cache: Some(true),
            outputs,
        });
    }
    Ok(PluginRunRecord {
        output,
        commands,
        key,
        from_cache: true,
    })
}

/// Executes one emitted build command through the [`hbr_exec::ToolDriver`]
/// seam under its own declared surface: reads are the command's inputs
/// plus its executable, writes are exactly its declared outputs (A2).
/// Returns the `(path, digest)` pairs of the outputs that landed.
fn execute_command(
    command: &PluginBuildCommand,
    root: &Path,
    driver: &dyn hbr_exec::ToolDriver,
) -> SwiftpmResult<Vec<(String, hbr_cas::Digest)>> {
    let policy = hbr_trust::SandboxPolicy::from_declared(
        &declared_command_reads(command),
        &command.output_files,
    )
    .map_err(|error| SwiftpmError::PluginProfileRefused {
        detail: error.to_string(),
    })?;
    let mut argv = vec![command.executable.clone()];
    argv.extend(command.arguments.iter().cloned());
    let argv = policy.wrap_argv(&argv, root);
    let request = hbr_exec::ToolRequest::new(
        &argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        "plugin-command",
    );
    let response = driver
        .run(&request)
        .map_err(|diagnostic| SwiftpmError::PluginRunFailed {
            plugin: command.display_name.clone(),
            exit: -1,
            detail: diagnostic.message().to_owned(),
        })?;
    if response.exit != 0 {
        if let Some(violation) = hbr_trust::scan_stderr(&response.stderr) {
            return Err(SwiftpmError::PluginViolation {
                plugin: command.display_name.clone(),
                detail: hbr_trust::violation_detail(&violation),
            });
        }
        return Err(SwiftpmError::PluginRunFailed {
            plugin: command.display_name.clone(),
            exit: response.exit,
            detail: stderr_tail(&response),
        });
    }
    let mut outputs = Vec::with_capacity(command.output_files.len());
    for path in &command.output_files {
        let digest = hbr_cas::Digest::of_file(&root.join(path)).map_err(|error| {
            SwiftpmError::PluginProfileRefused {
                detail: format!("the declared output {path:?} never materialized: {error}"),
            }
        })?;
        outputs.push((path.clone(), digest));
    }
    Ok(outputs)
}

/// The declared read surface of one emitted command: its inputs plus
/// its executable, deduplicated and sorted.
#[must_use]
fn declared_command_reads(command: &PluginBuildCommand) -> Vec<String> {
    let mut reads = command.input_files.clone();
    reads.push(command.executable.clone());
    reads.sort();
    reads.dedup();
    reads
}

/// Hashes every declared input of the run (refusing before any consult
/// — a missing input is never cached as if present).
fn declared_input_digests(
    spec: &PluginRunSpec,
    root: &Path,
) -> SwiftpmResult<Vec<(String, hbr_cas::Digest)>> {
    let mut inputs = Vec::with_capacity(spec.input_files.len());
    for path in &spec.input_files {
        let digest = hbr_cas::Digest::of_file(&root.join(path)).map_err(|error| {
            SwiftpmError::PluginRunFailed {
                plugin: spec.plugin.name.clone(),
                exit: -1,
                detail: format!("the declared input {path:?} is unreadable: {error}"),
            }
        })?;
        inputs.push((path.clone(), digest));
    }
    Ok(inputs)
}

/// The `Domain::Plugin` action key (A4): the tool fingerprint, the
/// plugin binary digest, the sandbox profile digest, every declared
/// input digest and the plugin API version — a fingerprint, binary,
/// input or policy change re-runs.
fn plugin_action_key(
    spec: &PluginRunSpec,
    policy: &hbr_trust::SandboxPolicy,
    root: &Path,
    inputs: &[(String, hbr_cas::Digest)],
) -> ActionKey {
    let mut builder = KeyBuilder::new(Domain::Plugin)
        .toolchain_fingerprint(spec.tool_fingerprint.clone())
        .setting("plugin.binary", spec.plugin.digest.to_hex())
        .setting("sandbox.profile", policy.profile_digest(root).to_hex())
        .setting("plugin.api.version", PLUGIN_API_VERSION.to_string());
    for (path, digest) in inputs {
        let token = PathToken::new(path)
            .unwrap_or_else(|_| PathToken::new("plugin-input").expect("fallback token"));
        builder = builder.input(token, *digest);
    }
    builder.build().key()
}

/// Writes one file under the plugin work directory.
fn write_work_file(root: &Path, rel: &str, bytes: &[u8]) -> SwiftpmResult<()> {
    let absolute = root.join(rel);
    if let Some(parent) = absolute.parent() {
        std::fs::create_dir_all(parent).map_err(|error| SwiftpmError::PluginProfileRefused {
            detail: format!("the plugin work directory is unusable: {error}"),
        })?;
    }
    std::fs::write(&absolute, bytes).map_err(|error| SwiftpmError::PluginProfileRefused {
        detail: format!("{rel:?} is unwritable: {error}"),
    })
}

/// The file's permission bits on unix, the manifest default elsewhere
/// (the T2 goldens run on both platforms).
fn file_mode(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::symlink_metadata(path).map_or(0o644, |meta| meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0o644
    }
}

/// Maps a CAS failure on the plugin lane into the typed run failure.
fn replay_failed(plugin: &str, error: impl std::fmt::Display) -> SwiftpmError {
    SwiftpmError::PluginRunFailed {
        plugin: plugin.to_owned(),
        exit: -1,
        detail: error.to_string(),
    }
}
