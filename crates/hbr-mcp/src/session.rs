//! The MCP session: the protocol dispatch over one workspace (HM-108).
//!
//! The session owns the real seams: the CLI verb dispatch
//! ([`hbr_cli::cli::run_argv_with_output`]) for the query verbs, the real
//! pipeline with an externally cancellable token for `build`, the
//! simctl runner for `run`/`screenshot`, the journal reader for
//! `diagnostics`/profile resources and the registry for `explain_code`.
//! Read-only by default: the write-capable tools are denied unless the
//! `[mcp] allow` list in `.hobereau/mcp.toml` names them (A2), every
//! output is redacted (registered secrets and the checkout root never
//! appear) and paged (A3), and every tool call's input validates against
//! its declared schema before anything runs (A1).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use hbr_events::{Event, JournalReader, Redactor};
use hbr_exec::ToolDriver;
use hbr_graph::CancelToken;
use serde_json::Value;

use crate::error::{McpError, McpResult, codes};
use crate::rpc::{self, Message, RequestId};
use crate::schema;
use crate::tools::{self, Paging, ToolKind, ToolSpec, decode_bool_arg, decode_string_arg};

/// The MCP protocol versions the server negotiates (the documented spec
/// revisions; the newest is answered when the client names an unknown
/// one).
const KNOWN_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
/// The version the server answers with for an unknown client version.
const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";

/// The env-variable suffixes whose VALUES are registered as secrets with
/// the redactor at session open (the credential-bearing names the
/// workspace's signing/notary seams read). A registered secret never
/// appears in any tool output (A3).
const SECRET_ENV_SUFFIXES: [&str; 6] = [
    "PASSWORD",
    "SECRET",
    "TOKEN",
    "AUTH_KEY",
    "PRIVATE_KEY",
    "IDENTITY_PASSPHRASE",
];

/// The hard cap on one rendered string field (A3: outputs are bounded;
/// a longer value truncates with the `truncated` marker).
const MAX_STRING_FIELD_BYTES: usize = 8192;

/// The `[mcp]` config document (`.hobereau/mcp.toml`): the write-tool
/// allow list. The server is read-only until a human edits the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpConfig {
    /// The write-capable tool names a human enabled. Read-only tools are
    /// always served; a name here that is not a served tool is ignored.
    pub allow: BTreeSet<String>,
}

impl McpConfig {
    /// Loads `.hobereau/mcp.toml` from `root`. A missing file is the
    /// default (read-only); a malformed file fails closed
    /// ([`McpError::ConfigInvalid`]) rather than widening the surface.
    ///
    /// # Errors
    ///
    /// [`McpError::ConfigInvalid`] when the document does not parse or
    /// `allow` is not a list of strings.
    pub fn load(root: &Path) -> McpResult<Self> {
        let path = root.join(".hobereau").join("mcp.toml");
        if !path.is_file() {
            return Ok(McpConfig::default());
        }
        let text = std::fs::read_to_string(&path).map_err(|error| McpError::ConfigInvalid {
            detail: format!("{} does not read ({error})", path.display()),
        })?;
        let value: Value = toml::from_str::<toml::Value>(&text)
            .map_err(|error| McpError::ConfigInvalid {
                detail: format!("TOML parse failed: {error}"),
            })
            .and_then(|parsed| {
                serde_json::to_value(parsed).map_err(|error| McpError::ConfigInvalid {
                    detail: format!("config conversion failed: {error}"),
                })
            })?;
        let Some(mcp) = value.get("mcp") else {
            return Ok(McpConfig::default());
        };
        let Some(allow) = mcp.get("allow") else {
            return Ok(McpConfig::default());
        };
        let Some(names) = allow.as_array() else {
            return Err(McpError::ConfigInvalid {
                detail: "[mcp] allow must be a list of tool names".to_owned(),
            });
        };
        let mut set = BTreeSet::new();
        for name in names {
            let Some(name) = name.as_str() else {
                return Err(McpError::ConfigInvalid {
                    detail: "[mcp] allow must be a list of tool names".to_owned(),
                });
            };
            set.insert(name.to_owned());
        }
        Ok(McpConfig { allow: set })
    }
}

/// The session configuration: everything the real seams need.
#[derive(Clone)]
pub struct McpSessionConfig {
    /// The workspace root: the sandbox every path argument resolves
    /// against and the `--repo` the verb dispatch passes.
    pub root: PathBuf,
    /// The environment the verb dispatch and the config layers receive
    /// (scrubbed upstream; test callers inject fakes).
    pub env: BTreeMap<String, String>,
    /// The tool driver the verb dispatch and the device seam ride
    /// (`None` = the [`hbr_exec::RealDriver`] the binary installs).
    pub driver: Option<Arc<dyn ToolDriver>>,
    /// The build call's cancellation token (tests inject one they share
    /// with their scripted driver; production mints a fresh token per
    /// call when `None`).
    pub build_cancel: Option<CancelToken>,
    /// The cache root override (tests pin a scratch; production resolves
    /// `cache.dir` through the layered configuration).
    pub cache_dir: Option<PathBuf>,
    /// The MCP config override (tests construct one directly; production
    /// reads `.hobereau/mcp.toml`).
    pub mcp_config: Option<McpConfig>,
}

impl std::fmt::Debug for McpSessionConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpSessionConfig")
            .field("root", &self.root)
            .field("env", &self.env)
            .field("driver", &self.driver.is_some())
            .field("build_cancel", &self.build_cancel.is_some())
            .field("cache_dir", &self.cache_dir)
            .field("mcp_config", &self.mcp_config)
            .finish()
    }
}

/// A build tool call the session started on a worker thread: the answer
/// arrives on the receiver when the pipeline settles (or the
/// cancellation sweep shortens it).
pub struct SpawnedCall {
    /// The tool call's request id (the response echoes it).
    pub id: RequestId,
    /// The response channel (exactly one message arrives).
    pub rx: mpsc::Receiver<Message>,
}

/// What one inbound message produced: the immediate replies and, for a
/// build call, the spawned work.
pub struct HandleOutcome {
    /// The messages to write back to the client in order.
    pub replies: Vec<Message>,
    /// The spawned build call, if the message was one.
    pub spawned: Option<SpawnedCall>,
}

/// The MCP session over one workspace root.
pub struct McpSession {
    /// The configuration the session opened with.
    config: McpSessionConfig,
    /// The canonical workspace root (the sandbox prefix).
    root: PathBuf,
    /// The resolved cache root (the journals live under `journals/`).
    cache_dir: PathBuf,
    /// The `[mcp] allow` set (the A2 gate).
    allow: BTreeSet<String>,
    /// The registered-secret redactor (A3).
    redactor: Redactor,
    /// `true` after a successful `initialize` (the protocol handshake).
    initialized: bool,
    /// The in-flight build calls' cancellation tokens, keyed by the
    /// rendered request id (A4).
    in_flight: BTreeMap<String, CancelToken>,
}

impl McpSession {
    /// Opens a session: loads the `[mcp] allow` config, resolves the
    /// cache root through the layered configuration and registers the
    /// env-carried secrets with the redactor.
    ///
    /// # Errors
    ///
    /// [`McpError::ConfigInvalid`] when `.hobereau/mcp.toml` is malformed.
    pub fn open(config: &McpSessionConfig) -> McpResult<Self> {
        let mcp_config = match &config.mcp_config {
            Some(over) => over.clone(),
            None => McpConfig::load(&config.root)?,
        };
        let root = config
            .root
            .canonicalize()
            .unwrap_or_else(|_| config.root.clone());
        let cache_dir = match &config.cache_dir {
            Some(dir) => dir.clone(),
            None => resolve_cache_dir(&config.root, &config.env),
        };
        let mut redactor = Redactor::new();
        for (name, value) in &config.env {
            if value.is_empty() {
                continue;
            }
            if SECRET_ENV_SUFFIXES
                .iter()
                .any(|suffix| name.ends_with(suffix))
            {
                let _ = redactor.register_with_forms(value.clone());
            }
        }
        Ok(McpSession {
            config: config.clone(),
            root,
            cache_dir,
            allow: mcp_config.allow,
            redactor,
            initialized: false,
            in_flight: BTreeMap::new(),
        })
    }

    /// The root the session serves (the sandbox prefix).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The effective allow set (the A2 gate's state).
    #[must_use]
    pub fn allow(&self) -> &BTreeSet<String> {
        &self.allow
    }

    /// Handles one inbound message: a request answers, a notification
    /// acts silently. A build `tools/call` spawns a worker and returns
    /// the [`SpawnedCall`] instead of an immediate reply.
    #[must_use]
    pub fn handle(&mut self, message: &Message) -> HandleOutcome {
        match message {
            Message::Request {
                id, method, params, ..
            } => self.handle_request(id, method, params),
            Message::Notification { method, params, .. } => {
                self.handle_notification(method, params);
                HandleOutcome {
                    replies: Vec::new(),
                    spawned: None,
                }
            }
            Message::Response { .. } => HandleOutcome {
                replies: Vec::new(),
                spawned: None,
            },
        }
    }

    /// Cancels the in-flight call the rendered request id names: the
    /// registered token cancels, and the scheduler run the worker
    /// carries is cancelled through the real HM-13 machinery (A4).
    /// `false` names no in-flight call.
    pub fn cancel_request(&mut self, id: &Value) -> bool {
        let key = id.to_string();
        if let Some(token) = self.in_flight.get(&key) {
            // The sweep's per-group errors are best-effort (a child that
            // already exited is not an error); the cancelled flag is the
            // contract the worker observes.
            let _ = token.cancel();
            return true;
        }
        false
    }

    /// `true` after the `exit` notification (the serve loop's stop).
    #[must_use]
    pub fn should_exit(&self) -> bool {
        false
    }

    /// The request half of [`McpSession::handle`].
    fn handle_request(&mut self, id: &RequestId, method: &str, params: &Value) -> HandleOutcome {
        // The protocol handshake gates every method but `initialize`
        // (MCP clients initialize first; refusing everything else with
        // the typed refusal keeps the surface honest).
        if !self.initialized && method != "initialize" {
            return HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError::from_diagnostic(&McpError::ProtocolInvalid {
                        detail: format!("{method} before initialize"),
                    }),
                )],
                spawned: None,
            };
        }
        match method {
            "initialize" => HandleOutcome {
                replies: vec![rpc::response_ok(id, Self::initialize_result(params))],
                spawned: None,
            },
            "ping" => HandleOutcome {
                replies: vec![rpc::response_ok(id, serde_json::json!({}))],
                spawned: None,
            },
            "tools/list" => HandleOutcome {
                replies: vec![rpc::response_ok(id, Self::tools_list_result())],
                spawned: None,
            },
            "tools/call" => self.tools_call(id, params),
            "resources/list" => HandleOutcome {
                replies: vec![rpc::response_ok(id, self.resources_list_result())],
                spawned: None,
            },
            "resources/templates/list" => HandleOutcome {
                replies: vec![rpc::response_ok(id, Self::resource_templates_result())],
                spawned: None,
            },
            "resources/read" => self.resources_read(id, params),
            other => HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError {
                        code: rpc::RPC_METHOD_NOT_FOUND,
                        message: format!("the method {other:?} is not served"),
                        data: Some(serde_json::json!({ "code": "HBR-2401" })),
                    },
                )],
                spawned: None,
            },
        }
    }

    /// The notification half: `initialized` completes the handshake,
    /// `cancelled` cancels the named in-flight call, `exit` is not an
    /// MCP method (the transport ends on hangup).
    fn handle_notification(&mut self, method: &str, params: &Value) {
        match method {
            "notifications/initialized" => self.initialized = true,
            "notifications/cancelled" => {
                if let Some(request_id) = params.get("requestId") {
                    self.cancel_request(request_id);
                }
            }
            _ => {}
        }
    }

    /// The `initialize` result: the negotiated protocol version, the
    /// served capabilities and the server info.
    fn initialize_result(params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(LATEST_PROTOCOL_VERSION);
        let negotiated = if KNOWN_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            LATEST_PROTOCOL_VERSION
        };
        serde_json::json!({
            "protocolVersion": negotiated,
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": {},
            },
            "serverInfo": {
                "name": "hobereau-mcp",
                "version": env!("CARGO_PKG_VERSION"),
            },
        })
    }

    /// The `tools/list` result: every spec with its two schemas (A1's
    /// golden-stable document).
    fn tools_list_result() -> Value {
        let list: Vec<Value> = tools::tool_specs()
            .iter()
            .map(|spec| {
                serde_json::json!({
                    "name": spec.name,
                    "title": spec.title,
                    "description": spec.description,
                    "kind": match spec.kind {
                        ToolKind::ReadOnly => "read-only",
                        ToolKind::Write => "write",
                    },
                    "inputSchema": spec.input_schema,
                    "outputSchema": spec.output_schema,
                })
            })
            .collect();
        serde_json::json!({ "tools": list })
    }

    /// The `tools/call` half: decode `{name, arguments}`, gate, validate,
    /// execute. `build` spawns a worker; everything else answers inline.
    fn tools_call(&mut self, id: &RequestId, params: &Value) -> HandleOutcome {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError::from_diagnostic(&McpError::ProtocolInvalid {
                        detail: "tools/call params carry no tool name".to_owned(),
                    }),
                )],
                spawned: None,
            };
        };
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
        let Some(spec) = tools::tool_specs().iter().find(|s| s.name == name) else {
            return HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError::from_diagnostic(&McpError::ToolUnknown {
                        detail: name.to_owned(),
                    }),
                )],
                spawned: None,
            };
        };
        // A2 first: a write-capable tool not in the allow list is a typed
        // denial as the tool result (isError + the registry code), never
        // a silent no-op and never an execution.
        if spec.kind == ToolKind::Write && !self.allow.contains(name) {
            let error = McpError::ToolDenied {
                tool: name.to_owned(),
                detail: "the [mcp] allow list in .hobereau/mcp.toml does not name it".to_owned(),
            };
            return HandleOutcome {
                replies: vec![Self::tool_error_result(id, &error)],
                spawned: None,
            };
        }
        // A1's live half: the input validates against the declared
        // schema before anything runs.
        if let Err(error) = schema::validate(&args, &spec.input_schema) {
            return HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError::from_diagnostic(&McpError::ParamsInvalid { detail: error }),
                )],
                spawned: None,
            };
        }
        if name == "build" {
            return self.spawn_build(id, &args);
        }
        match self.exec_tool(spec, &args) {
            Ok(value) => HandleOutcome {
                replies: vec![rpc::response_ok(id, Self::tool_result_value(&value))],
                spawned: None,
            },
            Err(error) => HandleOutcome {
                replies: vec![Self::tool_error_result(id, &error)],
                spawned: None,
            },
        }
    }

    /// The success tool-result envelope: the compact JSON of the tool
    /// output as the single text content item (the token-efficient
    /// shape agents parse).
    fn tool_result_value(value: &Value) -> Value {
        let rendered = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
        serde_json::json!({
            "content": [{ "type": "text", "text": rendered }],
            "isError": false,
        })
    }

    /// The typed-refusal tool-result envelope: `isError: true`, the
    /// diagnostic message as the text content and the registry code +
    /// remediation in the structured `data` field (the MCP tool-result shape) (A2's
    /// typed denial shape).
    fn tool_error_result(id: &RequestId, error: &McpError) -> Message {
        let diagnostic = error.diagnostic();
        let rendered = serde_json::json!({
            "code": format!("HBR-{:04}", error.code()),
            "message": diagnostic.message(),
            "remediation": diagnostic.remediation(),
        });
        rpc::response_ok(
            id,
            serde_json::json!({
                "content": [{ "type": "text", "text": rendered.to_string() }],
                "isError": true,
                "data": rendered,
            }),
        )
    }

    /// Runs a non-build tool through its real seam.
    fn exec_tool(&mut self, spec: &ToolSpec, args: &Value) -> McpResult<Value> {
        match spec.name {
            "test" => self.tool_test(args),
            "list_targets" => self.tool_list_targets(args),
            "show_settings" => self.tool_show_settings(args),
            "why" => self.tool_why(args),
            "diagnostics" => self.tool_diagnostics(args),
            "clean" => self.tool_clean(),
            "run" => self.tool_run(args),
            "screenshot" => self.tool_screenshot(args),
            "explain_code" => self.tool_explain_code(args),
            "doctor" => self.tool_doctor(args),
            "profile_summary" => self.tool_profile_summary(args),
            other => Err(McpError::ToolUnknown {
                detail: other.to_owned(),
            }),
        }
    }

    /// The shared verb dispatch: `hobereau --json --repo <root> <verb...>`
    /// through the real argv surface, with the session's driver and env.
    fn run_verb(&self, verb: &[&str]) -> McpResult<(i32, String, String)> {
        let root = self.root.display().to_string();
        let mut argv: Vec<&str> = vec!["hobereau", "--json", "--repo", root.as_str()];
        argv.extend_from_slice(verb);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let exit = hbr_cli::cli::run_argv_with_output(
            &argv,
            self.config.driver.clone(),
            Some(&self.config.env),
            &mut out,
            &mut err,
        )
        .map_err(|error| McpError::ProtocolInvalid {
            detail: error.to_string(),
        })?;
        Ok((
            exit,
            String::from_utf8_lossy(&out).to_string(),
            String::from_utf8_lossy(&err).to_string(),
        ))
    }

    /// Wraps one verb run into the output envelope: the exit code, the
    /// verdict, the CLI's one-final-object JSON (or the raw stdout tail
    /// when no object rendered) and a bounded stderr tail.
    fn verb_envelope(&self, tool: &str, exit: i32, stdout: &str, stderr: &str) -> Value {
        let output = match serde_json::from_str::<Value>(stdout.trim()) {
            Ok(value) => value,
            Err(_) => Value::Object(serde_json::Map::new()),
        };
        let mut envelope = serde_json::json!({
            "tool": tool,
            "exit": exit,
            "ok": exit == 0,
            "output": output,
            "stderr_tail": bound_string(stderr),
        });
        self.redact_value(&mut envelope);
        envelope
    }

    fn tool_test(&self, args: &Value) -> McpResult<Value> {
        let mut verb = vec!["test"];
        if decode_bool_arg(args, "list")?.unwrap_or(false) {
            verb.push("--list");
        }
        let target = decode_string_arg(args, "target")?;
        if let Some(name) = &target {
            verb.push("--target");
            verb.push(name.as_str());
        }
        let (exit, stdout, stderr) = self.run_verb(&verb)?;
        Ok(self.verb_envelope("test", exit, &stdout, &stderr))
    }

    fn tool_list_targets(&self, args: &Value) -> McpResult<Value> {
        let paging = Paging::from_args(args)?;
        let (exit, stdout, stderr) = self.run_verb(&["list"])?;
        let mut envelope = self.verb_envelope("list_targets", exit, &stdout, &stderr);
        // The paged half: the lowered target table walks by page.
        if let Some(targets) = envelope
            .get_mut("output")
            .and_then(|out| out.get_mut("targets"))
            .and_then(Value::as_array_mut)
        {
            let total = targets.len();
            let page: Vec<Value> = paging.slice(targets).to_vec();
            *targets = page;
            envelope["paging"] = paging.render(total);
        }
        Ok(envelope)
    }

    fn tool_show_settings(&self, args: &Value) -> McpResult<Value> {
        let mut verb = vec!["show-settings"];
        let target = decode_string_arg(args, "target")?;
        if let Some(name) = &target {
            verb.push("--target");
            verb.push(name.as_str());
        }
        let (exit, stdout, stderr) = self.run_verb(&verb)?;
        Ok(self.verb_envelope("show_settings", exit, &stdout, &stderr))
    }

    fn tool_why(&self, args: &Value) -> McpResult<Value> {
        let query = decode_string_arg(args, "query")?.unwrap_or_default();
        let (exit, stdout, stderr) = self.run_verb(&["why", query.as_str()])?;
        Ok(self.verb_envelope("why", exit, &stdout, &stderr))
    }

    fn tool_doctor(&self, args: &Value) -> McpResult<Value> {
        let mut verb = vec!["doctor"];
        if decode_bool_arg(args, "settings_coverage")?.unwrap_or(false) {
            verb.push("--settings-coverage");
        }
        let (exit, stdout, stderr) = self.run_verb(&verb)?;
        Ok(self.verb_envelope("doctor", exit, &stdout, &stderr))
    }

    fn tool_clean(&self) -> McpResult<Value> {
        let (exit, stdout, stderr) = self.run_verb(&["clean"])?;
        Ok(self.verb_envelope("clean", exit, &stdout, &stderr))
    }

    fn tool_profile_summary(&self, args: &Value) -> McpResult<Value> {
        let journal = decode_string_arg(args, "journal")?.unwrap_or_default();
        let path = self.resolve_journal_path(&journal)?;
        let path_text = path.display().to_string();
        let (exit, stdout, stderr) = self.run_verb(&["profile", path_text.as_str()])?;
        Ok(self.verb_envelope("profile_summary", exit, &stdout, &stderr))
    }

    /// The diagnostics tool: the named build id's journal (or the
    /// latest) through the real reader, its Diagnostic events paged.
    fn tool_diagnostics(&self, args: &Value) -> McpResult<Value> {
        let paging = Paging::from_args(args)?;
        let requested = decode_string_arg(args, "build_id")?;
        let path = match &requested {
            Some(build_id) => {
                let path = self.resolve_journal_path(build_id)?;
                if !path.is_file() {
                    return Err(McpError::JournalUnreadable {
                        detail: format!("no journal carries build id {build_id:?}"),
                    });
                }
                path
            }
            None => self.latest_journal()?,
        };
        let entries =
            JournalReader::read_all(&path).map_err(|error| McpError::JournalUnreadable {
                detail: error.to_string(),
            })?;
        let build_id = entries
            .first()
            .map(|entry| entry.build_id.as_str().to_owned())
            .unwrap_or_default();
        let mut diagnostics: Vec<Value> = Vec::new();
        for entry in &entries {
            if let Event::Diagnostic {
                action_id,
                code,
                message,
            } = &entry.event
            {
                diagnostics.push(serde_json::json!({
                    "ts_ms": entry.ts_ms,
                    "action_id": action_id,
                    "code": code,
                    "message": message,
                }));
            }
        }
        let total = diagnostics.len();
        let page: Vec<Value> = paging.slice(&diagnostics).to_vec();
        let mut value = serde_json::json!({
            "tool": "diagnostics",
            "build_id": build_id,
            "diagnostics": page,
            "paging": paging.render(total),
        });
        self.redact_value(&mut value);
        Ok(value)
    }

    /// The `explain_code` tool: the registry through the real
    /// `hbr_cli::explain::explain` seam.
    fn tool_explain_code(&self, args: &Value) -> McpResult<Value> {
        let code = decode_string_arg(args, "code")?.unwrap_or_default();
        let explained = hbr_cli::explain::explain(&code).map_err(|error| match error {
            hbr_cli::error::CliError::Usage { detail } => McpError::ParamsInvalid {
                detail: format!("{code:?} is not an HBR-xxxx diagnostic code: {detail}"),
            },
            other => McpError::ResourceUnknown {
                detail: other.to_string(),
            },
        })?;
        let mut value = match explained {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        // The CLI seam labels the object with its verb; the MCP contract
        // carries the tool name instead.
        value.remove("command");
        value.insert("tool".to_owned(), Value::from("explain_code"));
        let mut out = Value::Object(value);
        self.redact_value(&mut out);
        Ok(out)
    }

    /// The run tool: the real simctl seam (`launch --console-pty`).
    /// Write-capable (A2-gated): it launches a process on a device.
    fn tool_run(&self, args: &Value) -> McpResult<Value> {
        let udid = decode_string_arg(args, "udid")?.unwrap_or_default();
        let bundle_id = decode_string_arg(args, "bundle_id")?.unwrap_or_default();
        let runner = hbr_device::SimctlRunner::new(ArcDriver(self.driver_or_real()));
        let console = runner
            .launch_console(&udid, &bundle_id, &BTreeMap::new())
            .map_err(|error| McpError::DeviceUnavailable {
                detail: error.to_string(),
            })?;
        let mut value = serde_json::json!({
            "tool": "run",
            "udid": udid,
            "bundle_id": bundle_id,
            "console": bound_string(&console),
        });
        self.redact_value(&mut value);
        Ok(value)
    }

    /// The screenshot tool: the real simctl seam (`screenshot`) into a
    /// sandboxed workspace path, the PNG bytes served base64-encoded.
    fn tool_screenshot(&self, args: &Value) -> McpResult<Value> {
        let udid = decode_string_arg(args, "udid")?.unwrap_or_default();
        let out = decode_string_arg(args, "out")?.unwrap_or_default();
        let path = self.resolve_in_root(&out)?;
        let runner = hbr_device::SimctlRunner::new(ArcDriver(self.driver_or_real()));
        runner
            .screenshot(&udid, &path)
            .map_err(|error| McpError::DeviceUnavailable {
                detail: error.to_string(),
            })?;
        let bytes = std::fs::read(&path).map_err(|error| McpError::DeviceUnavailable {
            detail: format!("{} does not read ({error})", path.display()),
        })?;
        let encoded = base64_encode(&bytes);
        let truncated = encoded.len() > MAX_STRING_FIELD_BYTES;
        let served = if truncated {
            encoded
                .chars()
                .take(MAX_STRING_FIELD_BYTES)
                .collect::<String>()
        } else {
            encoded
        };
        let relative = out
            .strip_prefix(&self.root.display().to_string())
            .unwrap_or(out.as_str());
        let mut value = serde_json::json!({
            "tool": "screenshot",
            "written": format!("@repo/{}", relative.trim_start_matches('/')),
            "bytes": bytes.len(),
            "png_base64": served,
        });
        if truncated {
            value["truncated"] = Value::Bool(true);
        }
        self.redact_value(&mut value);
        Ok(value)
    }

    /// Spawns the build tool call on a worker thread: the real pipeline
    /// with the session-owned cancellation token (A4). The response
    /// arrives on the returned channel.
    fn spawn_build(&mut self, id: &RequestId, args: &Value) -> HandleOutcome {
        let _ = args; // the default selection; the plan scope names no build args
        let token = self.config.build_cancel.clone().unwrap_or_default();
        self.in_flight.insert(id_value_string(id), token.clone());
        let (tx, rx) = mpsc::channel::<Message>();
        let pipeline = self.build_pipeline();
        let selection = hbr_cli::query::Selection::default();
        let response_id = id.clone();
        let response_token = token.clone();
        let root = self.root.clone();
        let env = self.config.env.clone();
        std::thread::spawn(move || {
            let mut err = Vec::new();
            let result = hbr_cli::pipeline::build_selected_with_cancel(
                &pipeline,
                &selection,
                None,
                hbr_compile::Profile::Default,
                false,
                &mut err,
                &response_token,
            );
            let cancelled = response_token.is_cancelled();
            let value = match result {
                Ok(report) => {
                    // A cancelled run is a first-class outcome (the
                    // pipeline returns the report with verdict
                    // "cancelled"); it is not an `ok` build.
                    let ok = report.get("verdict") != Some(&Value::from("cancelled"));
                    let mut value = serde_json::json!({
                        "tool": "build",
                        "ok": ok,
                        "cancelled": cancelled,
                        "report": report,
                        "stderr_tail": bound_string(&String::from_utf8_lossy(&err)),
                    });
                    redact_value_with(&mut value, &[&root], &redactor_for(&env));
                    value
                }
                Err(error) => {
                    // The CLI error's diagnostic carries the real cause
                    // (its registry code + message); the MCP envelope
                    // surfaces it, never a bare "the build failed".
                    let diagnostic = error.diagnostic();
                    let mut value = serde_json::json!({
                        "tool": "build",
                        "ok": false,
                        "cancelled": cancelled,
                        "report": {},
                        "error": {
                            "code": format!("HBR-{:04}", codes::BUILD_LAUNCH_FAILED),
                            "underlying": diagnostic.code().to_string(),
                            "message": diagnostic.message(),
                        },
                        "stderr_tail": bound_string(&String::from_utf8_lossy(&err)),
                    });
                    redact_value_with(&mut value, &[&root], &redactor_for(&env));
                    value
                }
            };
            let rendered =
                serde_json::to_string(&value).unwrap_or_else(|_| "{\"tool\":\"build\"}".to_owned());
            let _ = tx.send(rpc::response_ok(
                &response_id,
                serde_json::json!({
                    "content": [{ "type": "text", "text": rendered }],
                    "isError": false,
                }),
            ));
        });
        HandleOutcome {
            replies: Vec::new(),
            spawned: Some(SpawnedCall { id: id.clone(), rx }),
        }
    }

    /// The pipeline the build tool runs: the session's root, env and
    /// driver over the layered configuration's cache root.
    fn build_pipeline(&self) -> hbr_cli::pipeline::Pipeline {
        hbr_cli::pipeline::Pipeline {
            root: self.root.clone(),
            driver: self.driver_or_real(),
            env: self.config.env.clone(),
            jobs: decode_jobs(&self.config.env),
            cache_dir: self.cache_dir.clone(),
            backend: hbr_link::BackendConfig::Auto,
            verify_cas: false,
            swift_incremental: hbr_compile::SwiftIncremental::Off,
            chaos: None,
            progress: None,
            // The MCP build tool never enables unstable features: the
            // tier is fail-closed (HBR-0934), so the MCP caller gets the
            // stable surface only (HM-125 A3).
            unstable_features: Vec::new(),
        }
    }

    /// The session's driver, or the real spawn driver.
    fn driver_or_real(&self) -> Arc<dyn ToolDriver> {
        self.config
            .driver
            .clone()
            .unwrap_or_else(|| Arc::new(hbr_exec::RealDriver::new()))
    }

    /// The `resources/list` result: the journals, the plan, the
    /// diagnostics and the code docs.
    fn resources_list_result(&self) -> Value {
        let mut resources: Vec<Value> = vec![
            serde_json::json!({
                "uri": "hobereau://plan",
                "name": "The deterministic plan dump",
                "mimeType": "application/json",
            }),
            serde_json::json!({
                "uri": "hobereau://diagnostics",
                "name": "The latest journal's diagnostics",
                "mimeType": "application/json",
            }),
            serde_json::json!({
                "uri": "hobereau://docs/codes",
                "name": "The diagnostic registry's codes",
                "mimeType": "application/json",
            }),
        ];
        for (build_id, _path) in self.list_journals() {
            resources.push(serde_json::json!({
                "uri": format!("hobereau://journal/{build_id}"),
                "name": format!("Build journal {build_id}"),
                "mimeType": "application/x-ndjson",
            }));
        }
        serde_json::json!({ "resources": resources })
    }

    /// The resource templates (the journal URI parameterizes the build id).
    fn resource_templates_result() -> Value {
        serde_json::json!({
            "resourceTemplates": [
                {
                    "uriTemplate": "hobereau://journal/{build_id}",
                    "name": "Build journal",
                    "mimeType": "application/x-ndjson",
                }
            ]
        })
    }

    /// The `resources/read` half: plan, diagnostics, docs/codes or a
    /// named journal.
    fn resources_read(&mut self, id: &RequestId, params: &Value) -> HandleOutcome {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError::from_diagnostic(&McpError::ProtocolInvalid {
                        detail: "resources/read params carry no uri".to_owned(),
                    }),
                )],
                spawned: None,
            };
        };
        match self.read_resource(uri) {
            Ok((mime, text)) => HandleOutcome {
                replies: vec![rpc::response_ok(
                    id,
                    serde_json::json!({
                        "contents": [
                            { "uri": uri, "mimeType": mime, "text": text }
                        ]
                    }),
                )],
                spawned: None,
            },
            Err(error) => HandleOutcome {
                replies: vec![rpc::response_err(
                    id,
                    rpc::ResponseError::from_diagnostic(&error),
                )],
                spawned: None,
            },
        }
    }

    /// Reads one resource: the plan dump, the diagnostics, the registry
    /// codes or a build journal (bounded to the last 200 entries).
    fn read_resource(&self, uri: &str) -> McpResult<(&'static str, String)> {
        if uri == "hobereau://plan" {
            let (exit, stdout, _stderr) = self.run_verb(&["plan"])?;
            return if exit == 0 {
                let mut value: Value = serde_json::from_str(stdout.trim()).unwrap_or_default();
                self.redact_value(&mut value);
                Ok(("application/json", value.to_string()))
            } else {
                Err(McpError::ResourceUnknown {
                    detail: "the plan dump did not render; run doctor first".to_owned(),
                })
            };
        }
        if uri == "hobereau://diagnostics" {
            let value = self.tool_diagnostics(&Value::Object(serde_json::Map::new()))?;
            return Ok(("application/json", value.to_string()));
        }
        if uri == "hobereau://docs/codes" {
            let registry = hbr_diag::registry();
            let mut codes: Vec<Value> = Vec::new();
            for entry in registry.entries() {
                codes.push(serde_json::json!({
                    "code": entry.code().to_string(),
                    "name": entry.name(),
                    "crate": entry.crate_name(),
                }));
            }
            let mut value = serde_json::json!({ "codes": codes });
            self.redact_value(&mut value);
            return Ok(("application/json", value.to_string()));
        }
        if let Some(build_id) = uri.strip_prefix("hobereau://journal/") {
            let path = self.resolve_journal_path(build_id)?;
            let entries =
                JournalReader::read_all(&path).map_err(|error| McpError::JournalUnreadable {
                    detail: error.to_string(),
                })?;
            let total = entries.len();
            let skipped = total.saturating_sub(200);
            let kept: Vec<String> = entries
                .into_iter()
                .skip(skipped)
                .map(|entry| serde_json::to_string(&entry).unwrap_or_default())
                .collect();
            let mut value = serde_json::json!({
                "build_id": build_id,
                "entries_kept": kept.len(),
                "entries_total": total,
                "truncated": skipped > 0,
                "entries": kept,
            });
            self.redact_value(&mut value);
            return Ok(("application/x-ndjson", value.to_string()));
        }
        Err(McpError::ResourceUnknown {
            detail: uri.to_owned(),
        })
    }

    /// The journals directory listing: `(build_id, path)`, sorted by the
    /// time-sortable build id (ADR-0007). An absent directory is an
    /// empty list — no journal yet is the honest state, not an error.
    fn list_journals(&self) -> Vec<(String, PathBuf)> {
        let dir = self.cache_dir.join("journals");
        let mut journals = Vec::new();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return journals;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(build_id) = name.strip_suffix(".ndjson") {
                journals.push((build_id.to_owned(), entry.path()));
            }
        }
        journals.sort_by(|a, b| a.0.cmp(&b.0));
        journals
    }

    /// The latest journal by build id, or the typed unreadable refusal.
    fn latest_journal(&self) -> McpResult<PathBuf> {
        let journals = self.list_journals();
        journals
            .last()
            .map(|(_, path)| path.clone())
            .ok_or_else(|| McpError::JournalUnreadable {
                detail: "the journals directory carries no journal yet".to_owned(),
            })
    }

    /// Resolves a journal argument (a build id) to its path inside the
    /// journals directory; the build id must be a bare name (no path
    /// separators — the sandbox rule).
    fn resolve_journal_path(&self, build_id: &str) -> McpResult<PathBuf> {
        if build_id.is_empty()
            || build_id.contains('/')
            || build_id.contains('\\')
            || build_id.contains("..")
        {
            return Err(McpError::PathOutsideRoot {
                detail: format!("journal {build_id:?} is not a bare build id"),
            });
        }
        Ok(self
            .cache_dir
            .join("journals")
            .join(format!("{build_id}.ndjson")))
    }

    /// Resolves a path argument against the workspace root (the
    /// repo-only sandbox): absolute paths must sit under the root,
    /// relative paths join it; `..` never escapes.
    fn resolve_in_root(&self, text: &str) -> McpResult<PathBuf> {
        let candidate = Path::new(text);
        let joined = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.root.join(candidate)
        };
        if joined.to_string_lossy().contains("..") {
            return Err(McpError::PathOutsideRoot {
                detail: format!("{text:?} resolves outside the workspace root"),
            });
        }
        // An argument may arrive under either spelling of the root — the
        // canonical sandbox root, or the root as configured (macOS temp
        // roots live under the `/var` symlink) — and resolves to the
        // canonical form either way.
        for base in [&self.root, &self.config.root] {
            if let Ok(tail) = joined.strip_prefix(base) {
                return Ok(self.root.join(tail));
            }
        }
        if let Ok(canonical) = joined.canonicalize()
            && let Ok(tail) = canonical.strip_prefix(&self.root)
        {
            return Ok(self.root.join(tail));
        }
        Err(McpError::PathOutsideRoot {
            detail: format!("{text:?} resolves outside the workspace root"),
        })
    }

    /// Walks every string of `value`: registered secrets scrub, the
    /// checkout root renders as `@repo/` (A3).
    fn redact_value(&self, value: &mut Value) {
        // Both spellings: the canonical sandbox root and the root as
        // configured (macOS temp roots live under the `/var` symlink).
        redact_value_with(value, &[&self.root, &self.config.root], &self.redactor);
    }

    /// The resource list the tests pin against the schema (the stable
    /// URI set minus the journals, whose ids are wall-clock-derived).
    #[must_use]
    pub fn static_resource_uris() -> [&'static str; 3] {
        [
            "hobereau://plan",
            "hobereau://diagnostics",
            "hobereau://docs/codes",
        ]
    }
}

/// The request id as the map key (its JSON rendering — what the
/// `cancelled` notification's `requestId` carries).
fn id_value_string(id: &RequestId) -> String {
    id.to_value().to_string()
}

/// The env-carried secrets registered for one env map (the worker
/// threads build their own redactor; the rules match
/// [`McpSession::open`]).
fn redactor_for(env: &BTreeMap<String, String>) -> Redactor {
    let mut redactor = Redactor::new();
    for (name, value) in env {
        if value.is_empty() {
            continue;
        }
        if SECRET_ENV_SUFFIXES
            .iter()
            .any(|suffix| name.ends_with(suffix))
        {
            let _ = redactor.register_with_forms(value.clone());
        }
    }
    redactor
}

/// The A3 walk: every string in the value loses its secrets and its
/// checkout-root prefix.
fn redact_value_with(value: &mut Value, roots: &[&Path], redactor: &Redactor) {
    match value {
        Value::String(text) => {
            // The anchor first: a secret whose letters sit inside the
            // root path must not break the re-anchor.
            let mut anchored = text.clone();
            for root in roots {
                let root_text = root.display().to_string();
                if !root_text.is_empty() {
                    anchored = anchored.replace(&root_text, "@repo");
                }
            }
            *text = redactor.redact_text(&anchored);
        }
        Value::Array(items) => {
            for item in items {
                redact_value_with(item, roots, redactor);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                redact_value_with(item, roots, redactor);
            }
        }
        _ => {}
    }
}

/// Bounds one string field (A3): longer values truncate with an
/// ellipsis marker.
fn bound_string(text: &str) -> String {
    if text.len() <= MAX_STRING_FIELD_BYTES {
        return text.to_owned();
    }
    let mut cut = MAX_STRING_FIELD_BYTES;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…[truncated]", &text[..cut])
}

/// The base64 encoder for the screenshot bytes (std-only; the alphabet
/// is the standard one, padded).
fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) as usize & 0x3f] as char);
        out.push(TABLE[(triple >> 12) as usize & 0x3f] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) as usize & 0x3f] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple as usize & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

/// The cache root through the layered configuration (the same seam the
/// CLI resolves: defaults, the manifest's text layer, the HBR_* env),
/// with `~` expanded against `$HOME`.
fn resolve_cache_dir(root: &Path, env: &BTreeMap<String, String>) -> PathBuf {
    let mut layered = hbr_model::LayeredConfig::new();
    layered.push_defaults_layer();
    let manifest = std::fs::read_to_string(root.join("hobereau.toml")).unwrap_or_default();
    if !manifest.is_empty() {
        let _ = layered.push_text_layer("hobereau.toml", Some("hobereau.toml"), &manifest);
    }
    layered.push_env_layer(env);
    if let Ok(resolved) = layered.resolve()
        && let Some(entry) = resolved.effective.get("cache.dir")
        && let hbr_model::ConfigValue::Text(dir) = &entry.value
    {
        return expand_home(dir);
    }
    expand_home("~/.cache/hobereau")
}

/// Expands a leading `~` against `$HOME` (the cache.dir contract).
fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    PathBuf::from(path)
}

/// `build.jobs` from the env layer (the pipeline's bounded concurrency;
/// `0` = `num_cpus`, the pipeline handles the `max(1)`).
fn decode_jobs(env: &BTreeMap<String, String>) -> usize {
    env.get("HBR_BUILD_JOBS")
        .and_then(|jobs| jobs.parse::<usize>().ok())
        .unwrap_or(0)
}

/// The `Arc<dyn ToolDriver>` adapter: [`hbr_device::SimctlRunner`] is
/// generic over a concrete driver, and the workspace trait's blanket
/// impl covers `&T` for concrete `T`; this adapter wraps the arc's
/// shared reference as a concrete driver value.
struct ArcDriver(Arc<dyn ToolDriver>);

impl ToolDriver for ArcDriver {
    fn run(
        &self,
        req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        self.0.run(req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_diag::Diagnostic;
    use hbr_exec::{ToolRequest, ToolResponse};

    /// A refusing driver: the device seam's honest Linux answer (the
    /// redaction unit tests never spawn a real tool).
    struct RefusingDriver;

    impl ToolDriver for RefusingDriver {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Err(Diagnostic::new(
                hbr_diag::Code::new(2406),
                "no device or simulator answers",
                "boot a simulator first",
            ))
        }
    }

    /// HM-108 A3, property: whatever the input strings are, every
    /// INJECTED occurrence of a registered secret is scrubbed and the
    /// absolute checkout path never renders — the walk re-anchors
    /// values, it never drops them. The random strategies keep the
    /// secret's alphabet disjoint from the ambient data's (a tail that
    /// merely shares a substring with the secret is data, not a leak),
    /// so any coincidence is a real scrub failure.
    #[test]
    fn a3_outputs_never_carry_registered_secrets_or_the_checkout_root() {
        fn walk_case(secret: &str, tail: &str, filler: &str) {
            let root = std::env::temp_dir().join("hbr-mcp-a3-root");
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("root dir");
            let mut redactor = Redactor::new();
            let registered = !secret.is_empty();
            if registered {
                let _ = redactor.register_with_forms(secret.to_owned());
            }
            let mut value = serde_json::json!({
                "message": format!("{filler}{secret}{tail}"),
                "nested": {
                    "path": format!("{}/{}/{}", root.display(), tail, filler),
                },
                "list": [format!("{secret}{}", root.display()), filler],
            });
            redact_value_with(&mut value, &[root.as_path()], &redactor);
            let rendered = value.to_string();
            if registered {
                let message = value["message"].as_str().expect("message string");
                assert!(
                    !message.contains(secret),
                    "the injected secret never renders: {rendered}"
                );
                let first = value["list"][0].as_str().expect("list string");
                assert!(
                    !first.contains(secret),
                    "the list secret never renders: {first}"
                );
            }
            assert!(
                !rendered.contains(&root.display().to_string()),
                "the checkout root never renders: {rendered}"
            );
            assert!(rendered.contains("@repo"), "the anchor renders: {rendered}");
            let _ = std::fs::remove_dir_all(&root);
        }

        // Deterministic shapes first (including the empty-secret skip
        // and a secret that sits inside both ambient strings).
        walk_case("s3cr3t", "Sources/Hello.swift", "prefix ");
        walk_case("", "a", "");
        walk_case("HUNTER", "hunter2 file", "the HUNTER2 note ");

        // The property: random secrets (uppercase-only alphabet, disjoint
        // from the ambient data's), random tails and fillers.
        proptest::prelude::proptest!(|(secret in "[A-Z]{1,24}", tail in "[a-z0-9/._-]{0,40}", filler in "[a-z0-9 .-]{0,20}")| {
            walk_case(&secret, &tail, &filler);
        });
    }

    /// A3's bounding: a string over the cap truncates with the marker
    /// and stays renderable (no panic, no cut code point).
    #[test]
    fn a3_bound_string_truncates_at_the_cap() {
        let long = "x".repeat(MAX_STRING_FIELD_BYTES + 100);
        let bounded = bound_string(&long);
        assert!(bounded.len() < MAX_STRING_FIELD_BYTES + 40, "bounded");
        assert!(bounded.ends_with("[truncated]"));
        // A multi-byte cut stays on a char boundary.
        let wide = "ü".repeat(MAX_STRING_FIELD_BYTES / 2 + 10);
        let bounded = bound_string(&wide);
        assert!(bounded.ends_with("[truncated]"));
    }

    /// The base64 encoder matches the recorded RFC 4648 vectors (the
    /// screenshot payload's alphabet contract).
    #[test]
    fn base64_matches_the_rfc_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    /// The screenshot tool resolves its `out` against the root and
    /// refuses escapes typed (HBR-2404) before the device seam runs.
    #[test]
    fn sandbox_resolution_refuses_escapes_typed() {
        let root = std::env::temp_dir().join("hbr-mcp-sandbox-root");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let config = McpSessionConfig {
            root: root.clone(),
            env: BTreeMap::new(),
            driver: Some(Arc::new(RefusingDriver)),
            build_cancel: None,
            cache_dir: Some(root.join("cache")),
            mcp_config: Some(McpConfig::default()),
        };
        let session = McpSession::open(&config).expect("session opens");
        // The session canonicalizes its sandbox root (macOS temp roots
        // live under the `/var` symlink), so compare canonical paths.
        let canonical_root = root.canonicalize().expect("the root canonicalizes");

        // Inside the root resolves (relative or absolute).
        let inside = session
            .resolve_in_root("shots/one.png")
            .expect("relative inside");
        assert!(inside.starts_with(&canonical_root));
        let absolute = session
            .resolve_in_root(&root.join("shots/two.png").display().to_string())
            .expect("absolute inside");
        assert!(absolute.starts_with(&canonical_root));

        // The escapes refuse typed.
        for escape in [
            "../outside.png".to_owned(),
            root.parent()
                .expect("parent")
                .join("elsewhere.png")
                .display()
                .to_string(),
            "/etc/hobereau.png".to_owned(),
        ] {
            let error = session
                .resolve_in_root(&escape)
                .err()
                .unwrap_or_else(|| panic!("{escape} must refuse"));
            assert_eq!(error.code(), 2404, "{escape}: {error}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
