//! The VS Code documents (HM-90 A3): the `launch.json` (the lldb-dap
//! debug configuration the generated init rides) and the `tasks.json`
//! (the hermetic build task) the checkout's `.vscode/` carries, plus
//! the structural schema validation the pin demands.
//!
//! The schemas are the documented VS Code shapes (the schemastore
//! `launch.json`/`tasks.json` schemas): a document is an object with a
//! `version` string and either `configurations` (launch) or `tasks`
//! (tasks), where each launch configuration requires the string
//! properties `type`, `request` and `name` (the lldb-dap extension
//! documents `type` 'Must be "lldb-dap"') and each task requires
//! `label` and `type`. The structural validator reads the required/
//! properties/type shape out of the recorded schema subset fixture —
//! the full JSON-Schema conditionals stay the T4 canary's job (the
//! recorded subset carries its provenance).
//!
//! Plan pin, quoted verbatim from `milestones/HM-90.md`:
//!
//! > **A3** "launch.json and tasks.json generated for VS Code validate
//! > against its schema."

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::error::{DeviceError, DeviceResult};

/// The VS Code documents' version string (the documented schema
/// versions: launch 0.2.0, tasks 2.0.0).
pub const LAUNCH_VERSION: &str = "0.2.0";
/// The tasks.json schema version.
pub const TASKS_VERSION: &str = "2.0.0";
/// The debug-adapter type the lldb-dap extension documents ('Must be
/// "lldb-dap"').
pub const LLDB_DAP_TYPE: &str = "lldb-dap";

/// One launch configuration: the lldb-dap launch the debug flow rides.
/// The property names are the documented lldb-dap launch properties
/// (program, args, cwd, env, initCommands, sourceMap, stopOnEntry,
/// console, preRunCommands).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LaunchConfiguration {
    /// The configuration's display name (`name`, required).
    pub name: String,
    /// The program the session debugs (`program`; the device-side or
    /// simulator-side binary path).
    pub program: String,
    /// The program arguments (`args`).
    pub args: Vec<String>,
    /// The working directory (`cwd`).
    pub cwd: Option<String>,
    /// The environment the debuggee rides (`env`).
    pub env: BTreeMap<String, String>,
    /// The init commands the session runs first (`initCommands`) — the
    /// generated lldb init's source-map rides here as sourced commands.
    pub init_commands: Vec<String>,
    /// The source-map pairs (`sourceMap`): the hermetic `@repo` token
    /// mapped onto the checkout.
    pub source_map: Vec<(String, String)>,
    /// Whether the session stops on entry (`stopOnEntry`) — the
    /// wait-for-debugger flows set it.
    pub stop_on_entry: bool,
    /// The debug console (`console`: `internalConsole`,
    /// `integratedTerminal`, `externalTerminal`).
    pub console: Option<String>,
    /// The commands the session runs before the program launches
    /// (`preRunCommands`).
    pub pre_run_commands: Vec<String>,
}

/// One build task: the hermetic build the checkout rides
/// (`tasks.json`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TaskConfiguration {
    /// The task's display name (`label`, required).
    pub label: String,
    /// The task type (`type`: `shell` or `process`).
    pub task_type: String,
    /// The command the task runs (`command`).
    pub command: String,
    /// The command's arguments (`args`).
    pub args: Vec<String>,
    /// The task group (`group`: `build`, `test`, …) — the build task
    /// rides the `build` group so ⇧⌘B picks it up.
    pub group: Option<String>,
    /// The problem matcher the task reports through (`problemMatcher`).
    pub problem_matcher: Option<String>,
}

/// Renders one launch configuration as the JSON object the schema
/// validates (deterministic: the property order is the documented
/// order, the map keys sort).
///
/// # Panics
///
/// Never: the render only serializes already-typed values.
#[must_use]
pub fn launch_config_value(config: &LaunchConfiguration) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("name".to_owned(), json!(config.name));
    object.insert("type".to_owned(), json!(LLDB_DAP_TYPE));
    object.insert("request".to_owned(), json!("launch"));
    object.insert("program".to_owned(), json!(config.program));
    if !config.args.is_empty() {
        object.insert("args".to_owned(), json!(config.args));
    }
    if let Some(cwd) = &config.cwd {
        object.insert("cwd".to_owned(), json!(cwd));
    }
    if !config.env.is_empty() {
        object.insert("env".to_owned(), json!(config.env));
    }
    if !config.init_commands.is_empty() {
        object.insert("initCommands".to_owned(), json!(config.init_commands));
    }
    if !config.source_map.is_empty() {
        let pairs: Vec<Value> = config
            .source_map
            .iter()
            .map(|(from, to)| json!([from, to]))
            .collect();
        object.insert("sourceMap".to_owned(), Value::Array(pairs));
    }
    if config.stop_on_entry {
        object.insert("stopOnEntry".to_owned(), json!(true));
    }
    if let Some(console) = &config.console {
        object.insert("console".to_owned(), json!(console));
    }
    if !config.pre_run_commands.is_empty() {
        object.insert("preRunCommands".to_owned(), json!(config.pre_run_commands));
    }
    Value::Object(object)
}

/// Renders the generated `launch.json` body (deterministic: the
/// configurations ride in the given order, the JSON is pretty-printed
/// with the two-space indent VS Code writes).
///
/// # Panics
///
/// Never: the render only serializes already-typed values.
#[must_use]
pub fn generate_launch_json(configs: &[LaunchConfiguration]) -> String {
    let document = json!({
        "version": LAUNCH_VERSION,
        "configurations": configs.iter().map(launch_config_value).collect::<Vec<_>>(),
    });
    render_document(&document)
}

/// Renders the generated `tasks.json` body (deterministic; the same
/// pretty-print).
///
/// # Panics
///
/// Never: the render only serializes already-typed values.
#[must_use]
pub fn generate_tasks_json(tasks: &[TaskConfiguration]) -> String {
    let task_values: Vec<Value> = tasks
        .iter()
        .map(|task| {
            let mut object = serde_json::Map::new();
            object.insert("label".to_owned(), json!(task.label));
            object.insert("type".to_owned(), json!(task.task_type));
            object.insert("command".to_owned(), json!(task.command));
            if !task.args.is_empty() {
                object.insert("args".to_owned(), json!(task.args));
            }
            if let Some(group) = &task.group {
                object.insert("group".to_owned(), json!(group));
            }
            if let Some(matcher) = &task.problem_matcher {
                object.insert("problemMatcher".to_owned(), json!(matcher));
            }
            Value::Object(object)
        })
        .collect();
    let document = json!({
        "version": TASKS_VERSION,
        "tasks": task_values,
    });
    render_document(&document)
}

/// The deterministic pretty-print the documents ride (two-space indent,
/// a trailing newline — the shape VS Code itself writes).
fn render_document(document: &Value) -> String {
    let mut body = serde_json::to_string_pretty(document).expect("the document serializes");
    body.push('\n');
    body
}

/// The structural schema validator (A3): the document must satisfy the
/// recorded schema subset's `type` (object/array/string), `required`
/// and `properties` shape — the subset of JSON-Schema the two documents
/// ride. Unknown document properties stay valid (the schemas are
/// open-world: `additionalProperties` stays unset in the parts the
/// documents exercise).
///
/// # Errors
///
/// [`DeviceError::VscodeDocumentInvalid`] naming the property path
/// that fails the schema shape.
pub fn validate_against_schema(document: &Value, schema: &Value) -> DeviceResult<()> {
    validate_value(document, schema, "$")
}

/// The recursive structural check: object/array/string types, required
/// properties, nested properties, item schemas.
fn validate_value(value: &Value, schema: &Value, path: &str) -> DeviceResult<()> {
    let expected_type = schema.get("type").and_then(Value::as_str);
    match expected_type {
        Some("object") => {
            let object = value
                .as_object()
                .ok_or_else(|| DeviceError::VscodeDocumentInvalid {
                    detail: format!("{path} must be an object"),
                })?;
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for key in required {
                    let key = key.as_str().unwrap_or_default();
                    if !object.contains_key(key) {
                        return Err(DeviceError::VscodeDocumentInvalid {
                            detail: format!("{path} is missing the required property {key:?}"),
                        });
                    }
                }
            }
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (key, property_schema) in properties {
                    if let Some(property) = object.get(key) {
                        validate_value(property, property_schema, &format!("{path}.{key}"))?;
                    }
                }
            }
            Ok(())
        }
        Some("array") => {
            let items = value
                .as_array()
                .ok_or_else(|| DeviceError::VscodeDocumentInvalid {
                    detail: format!("{path} must be an array"),
                })?;
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    validate_value(item, item_schema, &format!("{path}[{index}]"))?;
                }
            }
            Ok(())
        }
        Some("string") => {
            if value.as_str().is_none() {
                return Err(DeviceError::VscodeDocumentInvalid {
                    detail: format!("{path} must be a string"),
                });
            }
            if let Some(values) = schema.get("enum").and_then(Value::as_array)
                && !values.contains(value)
            {
                return Err(DeviceError::VscodeDocumentInvalid {
                    detail: format!("{path} must be one of the schema's enumerated values"),
                });
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Writes the `.vscode/` documents the checkout rides: `launch.json`
/// and `tasks.json` under `vscode_dir`, validating both against the
/// recorded schema subset before the write (the generated documents
/// never ship unvalidated).
///
/// # Panics
///
/// Never for generated documents: the renders serialize through the
/// same renderer the validation reads back.
///
/// # Errors
///
/// [`DeviceError::VscodeDocumentInvalid`] when a generated document
/// fails the schema shape; [`DeviceError::SpecInvalid`] when the
/// directory does not create.
pub fn write_vscode_documents(
    vscode_dir: &Path,
    configs: &[LaunchConfiguration],
    tasks: &[TaskConfiguration],
    launch_schema: &Value,
    tasks_schema: &Value,
) -> DeviceResult<Vec<PathBuf>> {
    let launch = generate_launch_json(configs);
    let tasks_json = generate_tasks_json(tasks);
    let launch_doc: Value = serde_json::from_str(&launch).expect("the generated doc parses");
    let tasks_doc: Value = serde_json::from_str(&tasks_json).expect("the generated doc parses");
    validate_against_schema(&launch_doc, launch_schema)?;
    validate_against_schema(&tasks_doc, tasks_schema)?;
    std::fs::create_dir_all(vscode_dir).map_err(|error| DeviceError::SpecInvalid {
        detail: format!("{} does not create: {error}", vscode_dir.display()),
    })?;
    let launch_path = vscode_dir.join("launch.json");
    let tasks_path = vscode_dir.join("tasks.json");
    std::fs::write(&launch_path, &launch).map_err(|error| DeviceError::SpecInvalid {
        detail: format!("{} does not write: {error}", launch_path.display()),
    })?;
    std::fs::write(&tasks_path, &tasks_json).map_err(|error| DeviceError::SpecInvalid {
        detail: format!("{} does not write: {error}", tasks_path.display()),
    })?;
    Ok(vec![launch_path, tasks_path])
}

#[cfg(test)]
mod tests {
    use super::{
        LLDB_DAP_TYPE, LaunchConfiguration, TaskConfiguration, generate_launch_json,
        generate_tasks_json, validate_against_schema,
    };
    use serde_json::json;
    use std::collections::BTreeMap;

    /// The recorded schema subset (see
    /// `fixtures/device/vscode-schema-subset.json` and its provenance):
    /// the structural shape the two documents ride.
    const LAUNCH_SCHEMA: &str =
        include_str!("../../../fixtures/device/vscode-launch-schema-subset.json");
    const TASKS_SCHEMA: &str =
        include_str!("../../../fixtures/device/vscode-tasks-schema-subset.json");

    #[test]
    fn the_generated_launch_json_validates_against_the_schema() {
        let mut env = BTreeMap::new();
        env.insert("HBR_TOKEN".to_owned(), "@repo".to_owned());
        let config = LaunchConfiguration {
            name: "Debug Runner (simulator)".to_owned(),
            program: "@repo/build/Runner.app/Runner".to_owned(),
            args: vec!["--fixture".to_owned()],
            cwd: Some("@repo".to_owned()),
            env,
            init_commands: vec!["command script import /fake/stub.py".to_owned()],
            source_map: vec![("@repo".to_owned(), "/fake/checkout".to_owned())],
            stop_on_entry: true,
            console: Some("integratedTerminal".to_owned()),
            pre_run_commands: Vec::new(),
        };
        let body = generate_launch_json(std::slice::from_ref(&config));
        let document: serde_json::Value = serde_json::from_str(&body).expect("the doc parses");
        let schema: serde_json::Value =
            serde_json::from_str(LAUNCH_SCHEMA).expect("the schema parses");
        validate_against_schema(&document, &schema).expect("the generated doc validates");
        // The documented type/request/name trio rides every config.
        let first = &document["configurations"][0];
        assert_eq!(first["type"], LLDB_DAP_TYPE);
        assert_eq!(first["request"], "launch");
        assert_eq!(first["name"], "Debug Runner (simulator)");
        assert_eq!(first["sourceMap"][0][0], "@repo");
        // Deterministic render.
        assert_eq!(body, generate_launch_json(std::slice::from_ref(&config)));
    }

    #[test]
    fn the_generated_tasks_json_validates_against_the_schema() {
        let task = TaskConfiguration {
            label: "hobereau build (hermetic)".to_owned(),
            task_type: "shell".to_owned(),
            command: "hobereau".to_owned(),
            args: vec![
                "build".to_owned(),
                "--scheme".to_owned(),
                "Runner".to_owned(),
            ],
            group: Some("build".to_owned()),
            problem_matcher: Some(String::new()),
        };
        let body = generate_tasks_json(std::slice::from_ref(&task));
        let document: serde_json::Value = serde_json::from_str(&body).expect("the doc parses");
        let schema: serde_json::Value =
            serde_json::from_str(TASKS_SCHEMA).expect("the schema parses");
        validate_against_schema(&document, &schema).expect("the generated doc validates");
        assert_eq!(document["tasks"][0]["label"], "hobereau build (hermetic)");
        assert_eq!(document["tasks"][0]["type"], "shell");
        assert_eq!(body, generate_tasks_json(std::slice::from_ref(&task)));
    }

    #[test]
    fn the_validator_refuses_structural_violations() {
        let schema: serde_json::Value =
            serde_json::from_str(LAUNCH_SCHEMA).expect("the schema parses");
        // A missing required property refuses.
        let missing = json!({"version": "0.2.0", "configurations": [{"name": "x"}]});
        let err = validate_against_schema(&missing, &schema)
            .expect_err("the config without type/request refuses");
        assert!(format!("{err}").contains("missing the required property"));
        // A wrong-typed property refuses.
        let wrong = json!({"version": 2, "configurations": []});
        let err =
            validate_against_schema(&wrong, &schema).expect_err("the non-string version refuses");
        assert!(format!("{err}").contains("must be a string"));
        // A wrong-typed array item refuses.
        let items = json!({"version": "0.2.0", "configurations": ["not an object"]});
        let err = validate_against_schema(&items, &schema)
            .expect_err("the non-object configuration refuses");
        assert!(format!("{err}").contains("must be an object"));
    }
}
