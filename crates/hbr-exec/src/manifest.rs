//! The llbuild build-manifest ingestion (HM-40, ADR-0018): the recorded
//! tool invocations of an Apple build, read from the build description
//! bundle the XCBuild/Swift Build engine persists
//! (`XCBuildData/<signature>.xcbuilddata/manifest.json`, the JSON-encoded
//! llbuild build-system file).
//!
//! ADR-0018 decision 1: the llbuild manifest is the argv-oracle capture
//! source — every `tool = "shell"` command's `args` array is the recorded
//! tool argv, `description` is the human task label, `working-directory`
//! the spawn directory — and the grammar is the documented llbuild
//! build-system file format (swift-llbuild `docs/buildsystem.rst`; the
//! swift-build writer cites it verbatim). Non-shell commands (`phony`,
//! `mkdir`, `symlink`, custom llbuild tools) carry no external tool argv
//! and are skipped, never recorded.
//!
//! Failure mapping (P2: never silently skip): a document without a
//! `commands` section, a `shell` command without a non-empty string
//! `args` array, or a non-JSON document is
//! [`ExecError::ManifestInvalid`] (`HBR-1012`) — a manifest-shaped file
//! that yields no invocations is an error, never an empty capture.

use serde_json::Value;

use crate::error::ExecError;

/// One recorded tool invocation: the TU it compiles, the tool it ran and
/// the argv it ran with, verbatim (normalization happens at diff time,
/// never at capture time — ADR-0018 decision 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestInvocation {
    /// The translation unit the invocation belongs to: the
    /// `-module-name` value when the argv carries one, else the
    /// command's `description` label, else the llbuild command id.
    pub tu: String,
    /// The tool the invocation ran (`args[0]`'s basename — the recorded
    /// path is absolute, the oracle joins on the bare tool name).
    pub tool: String,
    /// The recorded argv, verbatim (`args[0]` is the tool path).
    pub argv: Vec<String>,
    /// The recorded spawn directory, verbatim (`working-directory`).
    pub working_directory: Option<String>,
    /// The recorded human task label (`description`).
    pub description: Option<String>,
}

/// Parses the JSON-encoded llbuild build manifest text into the recorded
/// tool invocations, in command-key order (the writer emits them sorted;
/// a foreign order is kept verbatim — the recording stays the raw
/// evidence).
///
/// # Errors
///
/// [`ExecError::ManifestInvalid`] for a non-JSON document, a missing
/// `commands` section, or a `shell` command whose `args` is missing, not
/// an array of strings, or empty.
pub fn parse_llbuild_manifest(text: &str) -> Result<Vec<ManifestInvocation>, ExecError> {
    let invalid = |detail: String| Err(ExecError::ManifestInvalid { detail });
    let document: Value = match serde_json::from_str(text) {
        Ok(document) => document,
        Err(detail) => {
            return invalid(format!("the build manifest is not valid JSON: {detail}"));
        }
    };
    let Some(commands) = document.get("commands").and_then(Value::as_object) else {
        return invalid(String::from(
            "the build manifest carries no commands section (fail closed)",
        ));
    };
    let mut invocations = Vec::new();
    for (id, command) in commands {
        let Some(tool) = command.get("tool").and_then(Value::as_str) else {
            // The grammar allows commands without an explicit tool only
            // as far as llbuild does; a command with no tool field is not
            // a subprocess definition — skip it with the others.
            continue;
        };
        if tool != "shell" {
            // `phony`, `mkdir`, `symlink` and the custom llbuild tools
            // carry no external tool argv (ADR-0018): skipped.
            continue;
        }
        let Some(recorded) = command.get("args").and_then(Value::as_array) else {
            return invalid(format!("the shell command {id} carries no args array"));
        };
        let mut argv = Vec::with_capacity(recorded.len());
        for entry in recorded {
            let Some(arg) = entry.as_str() else {
                return invalid(format!(
                    "the shell command {id} carries a non-string args entry"
                ));
            };
            argv.push(String::from(arg));
        }
        if argv.is_empty() {
            return invalid(format!(
                "the shell command {id} carries an empty args array"
            ));
        }
        let working_directory = command
            .get("working-directory")
            .and_then(Value::as_str)
            .map(String::from);
        let description = command
            .get("description")
            .and_then(Value::as_str)
            .map(String::from);
        let tu = tu_of(&argv, description.as_deref()).unwrap_or_else(|| id.clone());
        let tool = argv[0]
            .rsplit('/')
            .next()
            .unwrap_or(argv[0].as_str())
            .to_owned();
        invocations.push(ManifestInvocation {
            tu,
            tool,
            argv,
            working_directory,
            description,
        });
    }
    Ok(invocations)
}

/// The TU identity of one invocation: the `-module-name` value (either
/// spelling), else the `description` label, else the caller's command-id
/// fallback.
fn tu_of(argv: &[String], description: Option<&str>) -> Option<String> {
    let mut index = 0;
    while index < argv.len() {
        let arg = argv[index].as_str();
        if let Some(value) = arg.strip_prefix("-module-name=") {
            return Some(value.to_owned());
        }
        if arg == "-module-name" {
            return argv.get(index + 1).cloned();
        }
        index += 1;
    }
    description.map(String::from)
}
