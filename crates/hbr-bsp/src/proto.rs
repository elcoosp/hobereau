//! The typed BSP DTOs: the standard Build Server Protocol surface the
//! server speaks (initialize, workspace/buildTargets, buildTarget/sources,
//! buildTarget/prepare, buildTarget/compile, task progress) plus the
//! SourceKit-LSP extensions this milestone documents
//! (`textDocument/sourceKitOptions`, `build/sourceKitOptionsChanged`,
//! `textDocument/registerForChanges`).
//!
//! Serde uses the protocol's camelCase wire names; the recorded-session
//! fixtures and the replay harness pin these shapes against the
//! sourcekit-lsp dialect (HM-106 A1).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A build target handle (`bsp://<project>/<target>`; the URIs the
/// server emits are deterministic and the clients echo them back).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildTargetIdentifier {
    /// The target URI.
    #[serde(rename = "uri")]
    pub uri: String,
}

/// A text document handle (a `file://` URI).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextDocument {
    /// The document URI (`file://@repo/Sources/...` in the anchored
    /// fixtures; concrete on the wire).
    #[serde(rename = "uri")]
    pub uri: String,
    /// The language id (`swift`, `c`, ...) when the client carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// `true` when the document is generated (BSP sources items).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generate: Option<bool>,
}

/// A task id (BSP task progress: parents chain a build's tasks).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskId {
    /// The task identifier (`"build"`, an action key, ...).
    #[serde(rename = "id")]
    pub id: String,
    /// The parent task id when the task nests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// `initialize` params (the subset the clients send that the server
/// answers).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    /// The client's display name (`sourcekit-lsp`).
    #[serde(default)]
    pub display_name: String,
    /// The client's version string.
    #[serde(default)]
    pub version: String,
    /// The BSP version the client targets.
    #[serde(default)]
    pub bsp_version: String,
    /// The client's capabilities (forwarded, not interpreted).
    #[serde(default)]
    pub capabilities: Value,
    /// The workspace root URI.
    #[serde(default)]
    pub root_uri: String,
}

/// `initialize` result: the server identity and capabilities.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    /// The server name (`hobereau-bsp`), carried as `displayName` on
    /// the wire (the BSP `build/initialize` result's field — SourceKit-LSP
    /// decodes `displayName` as a required key).
    #[serde(default, rename = "displayName")]
    pub name: String,
    /// The server version.
    #[serde(default)]
    pub version: String,
    /// The BSP version the server speaks.
    #[serde(default)]
    pub bsp_version: String,
    /// The server capabilities.
    #[serde(default)]
    pub capabilities: ServerCapabilities,
    /// The result data kind (`"sourceKit"` for the SourceKit-LSP
    /// extensions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_kind: Option<String>,
    /// The typed result data (SourceKit-LSP's initialize-build response
    /// data when `dataKind` is `"sourceKit"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// The server capabilities block of the initialize result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    /// The compile provider: the language ids the server compiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compile_provider: Option<CompileProvider>,
    /// The inverse-source provider (`buildTarget/inverseSources`).
    #[serde(
        rename = "inverseSourcesProvider",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub inverse_source_provider: Option<bool>,
    /// The sources provider (`buildTarget/sources`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources_provider: Option<bool>,
}

/// The languages `buildTarget/compile` covers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileProvider {
    /// The language ids (`swift`, `c`, `cpp`, `objective-c`,
    /// `objective-c++`).
    #[serde(default)]
    pub language_ids: Vec<String>,
}

/// `workspace/buildTargets` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceBuildTargetsResult {
    /// The workspace's targets (sorted by URI — determinism).
    #[serde(default)]
    pub targets: Vec<BuildTarget>,
}

/// One build target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildTarget {
    /// The target handle.
    #[serde(default)]
    pub id: BuildTargetIdentifier,
    /// The human name (the target's name from the real model).
    #[serde(default)]
    pub display_name: String,
    /// The target's base directory URI (the workspace root here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_directory: Option<String>,
    /// The BSP tags (`["library"]`, `["application"]`, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The target capabilities.
    #[serde(default)]
    pub capabilities: BuildTargetCapabilities,
    /// The language ids the target compiles (a required BSP field, so
    /// always serialized — SourceKit-LSP rejects a target that omits it).
    #[serde(default)]
    pub language_ids: Vec<String>,
    /// The dependency target handles (sorted; a required BSP field).
    #[serde(default)]
    pub dependencies: Vec<BuildTargetIdentifier>,
}

/// What a target can do (hobereau plans builds; test/run stay false
/// until their rows land).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildTargetCapabilities {
    /// The target compiles.
    #[serde(default)]
    pub can_compile: CapabilityFlag,
    /// The target tests (not yet — the fence).
    #[serde(default)]
    pub can_test: CapabilityFlag,
    /// The target runs (not yet — the fence).
    #[serde(default)]
    pub can_run: CapabilityFlag,
    /// The target debugs (not yet — the fence; a required BSP field, so
    /// always serialized).
    #[serde(default)]
    pub can_debug: CapabilityFlag,
}

/// A BSP capability boolean, serialized transparently as a JSON bool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CapabilityFlag(pub bool);

impl Default for BuildTargetCapabilities {
    fn default() -> Self {
        BuildTargetCapabilities {
            can_compile: CapabilityFlag(true),
            can_test: CapabilityFlag(false),
            can_run: CapabilityFlag(false),
            can_debug: CapabilityFlag(false),
        }
    }
}

/// `buildTarget/sources` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcesParams {
    /// The targets to list.
    #[serde(default)]
    pub targets: Vec<BuildTargetIdentifier>,
}

/// `buildTarget/sources` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcesResult {
    /// One item per requested target (sorted).
    #[serde(default)]
    pub items: Vec<SourcesItem>,
}

/// The sources of one target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcesItem {
    /// The target the files belong to.
    #[serde(default)]
    pub target: BuildTargetIdentifier,
    /// The files (sorted by URI — determinism).
    #[serde(default)]
    pub sources: Vec<SourceItem>,
}

/// The BSP `SourceItemKind` value for a normal file (`1`; `2` is a
/// directory). The wire form is the integer, as SourceKit-LSP's Swift
/// decoder requires.
pub const SOURCE_ITEM_KIND_FILE: u8 = 1;

/// One source item of a target (`buildTarget/sources`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceItem {
    /// The file's URI.
    #[serde(default)]
    pub uri: String,
    /// The `SourceItemKind` integer (`1` = file, `2` = directory).
    #[serde(default)]
    pub kind: u8,
    /// `true` when the build generates the source (never here).
    #[serde(default)]
    pub generated: bool,
}

/// `textDocument/sourceKitOptions` params (the SourceKit-LSP extension:
/// `BuildSettingsParams` — the text document plus its owning target).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceKitOptionsParams {
    /// The file to compute options for.
    #[serde(default)]
    pub text_document: TextDocument,
    /// The file's owning target.
    #[serde(default)]
    pub target: BuildTargetIdentifier,
}

/// `textDocument/sourceKitOptions` result (`BuildSettingsResponse`): the
/// compiler arguments — the REAL planned argv with the hermeticity tokens
/// resolved — and the working directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceKitOptionsResult {
    /// The arguments to pass to the compiler to build this file.
    #[serde(default)]
    pub compiler_arguments: Vec<String>,
    /// The working directory (the workspace root; `None` would mean
    /// "build without a working directory", which the planning stack
    /// never produces).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
}

/// `build/sourceKitOptionsChanged` params (the push notification the
/// server emits for registered files whose options changed).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceKitOptionsChangedParams {
    /// The file whose options changed.
    #[serde(default)]
    pub text_document: TextDocument,
    /// The recomputed options (`None` would mean the file no longer
    /// builds — hobereau always recomputes, so the options ride).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<SourceKitOptionsResult>,
    /// The change reason (`"settings-changed"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `textDocument/registerForChanges` action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegisterAction {
    /// Start pushing option changes for the document.
    #[default]
    #[serde(rename = "register")]
    Register,
    /// Stop pushing.
    #[serde(rename = "unregister")]
    Unregister,
}

/// `textDocument/registerForChanges` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterForChangesParams {
    /// The document (the per-file registration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_document: Option<TextDocument>,
    /// The target scope when the client registers a whole target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<BuildTargetIdentifier>,
    /// Register or unregister.
    #[serde(default)]
    pub action: RegisterAction,
}

/// `buildTarget/prepare` params (the SourceKit-LSP extension: prepare the
/// targets so semantic analysis can run).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareParams {
    /// The targets to prepare.
    #[serde(default)]
    pub targets: Vec<BuildTargetIdentifier>,
    /// The request id to correlate task notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_id: Option<String>,
}

/// `buildTarget/prepare` result (an empty object per the extension).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrepareResult {}

/// `buildTarget/compile` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileParams {
    /// The targets to compile.
    #[serde(default)]
    pub targets: Vec<BuildTargetIdentifier>,
    /// The request id to correlate task notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_id: Option<String>,
    /// Extra arguments (forwarded to the build).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<String>,
}

/// `buildTarget/compile` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileReport {
    /// The compiled target.
    #[serde(default)]
    pub target: BuildTargetIdentifier,
    /// The per-file items (empty until file-level reports land).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<CompileItem>,
    /// The correlated request id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_id: Option<String>,
    /// The human verdict line.
    #[serde(default)]
    pub message: String,
}

/// One compiled file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileItem {
    /// The compiled document.
    #[serde(default)]
    pub source: TextDocument,
    /// The data kind (`"compile-report"` when data rides).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_kind: Option<String>,
    /// The file-level report data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// `build/taskStart` params.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStartParams {
    /// The task that started.
    #[serde(default)]
    pub task_id: TaskId,
    /// The event time (observational wall clock, milliseconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<u64>,
    /// The human message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The task data (`dataKind` keys it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// The data kind (`"compile-report"` for compile tasks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_kind: Option<String>,
}

/// `build/taskProgress` params.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskProgressParams {
    /// The progressing task.
    #[serde(default)]
    pub task_id: TaskId,
    /// The event time (observational).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<u64>,
    /// The progress message (the journal line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The task data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// The data kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_kind: Option<String>,
}

/// The task finish status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    /// The task succeeded (or was served from cache).
    #[default]
    #[serde(rename = "succeeded")]
    Succeeded,
    /// The task failed.
    #[serde(rename = "failed")]
    Failed,
    /// The task was cancelled.
    #[serde(rename = "cancelled")]
    Cancelled,
}

/// `build/taskFinish` params.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFinishParams {
    /// The finished task.
    #[serde(default)]
    pub task_id: TaskId,
    /// The event time (observational).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<u64>,
    /// The finish status.
    #[serde(default)]
    pub status: TaskStatus,
    /// The human message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The task data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// The data kind (`"compile-report"` for compile tasks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_kind: Option<String>,
}

/// `window/logMessage` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogMessageParams {
    /// The message text.
    #[serde(default)]
    pub message: String,
    /// The log kind (`1` = error, `2` = warning, `3` = info, `4` = log).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wire names are the protocol's camelCase spellings and the enum
    /// values the exact strings SourceKit-LSP decodes.
    #[test]
    fn wire_shapes_use_the_protocol_names() {
        let initialize = serde_json::to_value(InitializeResult {
            name: String::from("hobereau-bsp"),
            version: String::from("0.1.0"),
            bsp_version: String::from("2.0.0"),
            capabilities: ServerCapabilities {
                compile_provider: Some(CompileProvider {
                    language_ids: vec![String::from("swift")],
                }),
                inverse_source_provider: Some(true),
                sources_provider: Some(true),
            },
            data_kind: Some(String::from("sourceKit")),
            data: Some(serde_json::json!({"sourceKitOptionsProvider": true})),
        })
        .expect("serializes");
        assert_eq!(initialize["displayName"], "hobereau-bsp");
        assert_eq!(initialize["bspVersion"], "2.0.0");
        assert_eq!(initialize["dataKind"], "sourceKit");
        assert_eq!(
            initialize["capabilities"]["compileProvider"]["languageIds"][0],
            "swift"
        );
        assert_eq!(
            initialize["capabilities"]["inverseSourcesProvider"], true,
            "the inverse sources key keeps the protocol spelling"
        );
        assert!(
            initialize.get("name").is_none(),
            "displayName replaces name"
        );

        let target = serde_json::to_value(BuildTarget {
            id: BuildTargetIdentifier {
                uri: String::from("bsp://App/App"),
            },
            display_name: String::from("App"),
            base_directory: None,
            tags: vec![String::from("application")],
            capabilities: BuildTargetCapabilities::default(),
            language_ids: vec![String::from("swift")],
            dependencies: Vec::new(),
        })
        .expect("serializes");
        assert_eq!(target["displayName"], "App");
        assert_eq!(target["languageIds"][0], "swift");
        assert_eq!(target["capabilities"]["canCompile"], true);
        assert_eq!(target["capabilities"]["canDebug"], false);
    }

    /// The request/result DTOs round-trip through their wire form.
    #[test]
    fn dto_round_trips() {
        let params = SourceKitOptionsParams {
            text_document: TextDocument {
                uri: String::from("file:///repo/Sources/App/main.swift"),
                kind: Some(String::from("swift")),
                generate: None,
            },
            target: BuildTargetIdentifier {
                uri: String::from("bsp://App/App"),
            },
        };
        let value = serde_json::to_value(&params).expect("serializes");
        assert_eq!(value["textDocument"]["uri"], params.text_document.uri);
        assert_eq!(value["target"]["uri"], "bsp://App/App");
        let back: SourceKitOptionsParams = serde_json::from_value(value).expect("decodes");
        assert_eq!(back, params);

        let result = SourceKitOptionsResult {
            compiler_arguments: vec![String::from("swiftc"), String::from("-c")],
            working_directory: Some(String::from("/repo")),
        };
        let value = serde_json::to_value(&result).expect("serializes");
        assert_eq!(value["compilerArguments"][0], "swiftc");
        assert_eq!(value["workingDirectory"], "/repo");
        let back: SourceKitOptionsResult = serde_json::from_value(value).expect("decodes");
        assert_eq!(back, result);

        let source = SourceItem {
            uri: String::from("file:///repo/Sources/App/main.swift"),
            kind: SOURCE_ITEM_KIND_FILE,
            generated: false,
        };
        let value = serde_json::to_value(&source).expect("serializes");
        assert_eq!(value["kind"], 1);
        assert_eq!(value["generated"], false);
    }

    /// The enum spellings (`register`, `succeeded`, `failed`) match the
    /// protocol; a missing registration action defaults to register.
    #[test]
    fn enum_spellings_match_the_protocol() {
        assert_eq!(
            serde_json::to_value(RegisterAction::Register).expect("serializes"),
            serde_json::json!("register")
        );
        assert_eq!(
            serde_json::to_value(RegisterAction::Unregister).expect("serializes"),
            serde_json::json!("unregister")
        );
        assert_eq!(
            serde_json::to_value(TaskStatus::Succeeded).expect("serializes"),
            serde_json::json!("succeeded")
        );
        assert_eq!(
            serde_json::to_value(TaskStatus::Failed).expect("serializes"),
            serde_json::json!("failed")
        );
        let params: RegisterForChangesParams = serde_json::from_value(serde_json::json!({
            "textDocument": {"uri": "file:///repo/Sources/App/main.swift"}
        }))
        .expect("defaults action");
        assert_eq!(params.action, RegisterAction::Register);
    }
}
