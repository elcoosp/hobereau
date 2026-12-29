//! The DAP adapter (HM-90 A2): `hobereau dap` speaks the Debug Adapter
//! Protocol to a client and spawns `lldb-dap` with the generated
//! configuration. The adapter is the thin bridge the scope names: it
//! owns the DAP wire framing (the VS Code base-protocol
//! `Content-Length` framing), answers the client's `initialize`
//! handshake with the adapter capabilities, merges the generated launch
//! configuration (the debug flow's source-map and init commands, HM-90
//! A1) into the client's `launch` request, spawns `lldb-dap` through
//! the [`DebuggerSpawn`] seam and relays the debugger's responses and
//! events back to the client.
//!
//! The protocol facts (verified this session — see the fixture
//! provenance): a DAP session's frames are `Content-Length: N` headers
//! over the JSON bodies (`{"seq": ..., "type": "request"|"response"|
//! "event", ...}`); initialization happens first ("the debug adapter
//! must respond to the initialize request with any capabilities" — the
//! DAP overview); the launch configuration properties are the
//! documented lldb-dap set (`program`, `args`, `cwd`, `env`,
//! `initCommands`, `sourceMap`, `stopOnEntry`, `console` — the
//! `type`/`request`/`name` trio required).
//!
//! Plan pin, quoted verbatim from `milestones/HM-90.md`:
//!
//! > **A2** "hobereau dap speaks DAP to a client and spawns lldb-dap
//! > with the generated configuration (protocol replay test)."

use serde_json::{Value, json};

use crate::error::{DeviceError, DeviceResult};
use crate::vscode::LaunchConfiguration;

/// The argv0 the adapter spawns (`lldb-dap`).
pub const LLDB_DAP_ARGV0: &str = "lldb-dap";

/// The DAP header prefix the base protocol frames with.
pub const CONTENT_LENGTH_HEADER: &str = "Content-Length";

/// A DAP message: the parsed JSON body (the framing is the transport's
/// job; the adapter speaks bodies).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapMessage {
    /// The message's JSON body.
    pub body: Value,
}

impl DapMessage {
    /// The message's `type` field (`request`/`response`/`event`).
    #[must_use]
    pub fn message_type(&self) -> Option<&str> {
        self.body.get("type").and_then(Value::as_str)
    }

    /// The request's `command` (or the response's echoed command).
    #[must_use]
    pub fn command(&self) -> Option<&str> {
        self.body.get("command").and_then(Value::as_str)
    }

    /// The response's `request_seq` (which request it answers).
    #[must_use]
    pub fn request_seq(&self) -> Option<u32> {
        self.body
            .get("request_seq")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    }
}

/// Encodes a DAP frame: the `Content-Length: N` header, the empty
/// separator line, then the body bytes (the VS Code base-protocol
/// framing LSP and DAP share).
///
/// # Panics
///
/// Never: the length conversion is guarded.
#[must_use]
pub fn encode_frame(body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(body.len() + 32);
    frame.extend_from_slice(format!("{CONTENT_LENGTH_HEADER}: {}\r\n\r\n", body.len()).as_bytes());
    frame.extend_from_slice(body);
    frame
}

/// Decodes the first DAP frame from `buffer`: returns the body bytes
/// and the total frame length (header + body), or `None` when the
/// buffer does not yet hold a complete frame (the streaming reader
/// keeps reading). A complete header that does not carry
/// `Content-Length` refuses typed (the base protocol has no other
/// required header on DAP's stdio transport).
///
/// # Errors
///
/// [`DeviceError::DapFrameUnreadable`] when the buffer starts with a
/// malformed header or names an implausible length.
pub fn decode_frame(buffer: &[u8]) -> DeviceResult<Option<(Vec<u8>, usize)>> {
    // A buffer without the terminator may be a partial header; the
    // streaming reader keeps reading (None = not yet a full frame).
    let Some(header_end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let header = std::str::from_utf8(&buffer[..header_end]).map_err(|error| {
        DeviceError::DapFrameUnreadable {
            detail: format!("the frame header does not read as text: {error}"),
        }
    })?;
    let mut length: Option<usize> = None;
    for line in header.split("\r\n") {
        let Some((name, value)) = line.split_once(": ") else {
            continue;
        };
        if name == CONTENT_LENGTH_HEADER {
            length = Some(value.trim().parse::<usize>().map_err(|error| {
                DeviceError::DapFrameUnreadable {
                    detail: format!("the Content-Length value {value:?} does not parse: {error}"),
                }
            })?);
        }
    }
    let Some(length) = length else {
        return Err(DeviceError::DapFrameUnreadable {
            detail: format!("the frame header carries no {CONTENT_LENGTH_HEADER}"),
        });
    };
    if length > 1 << 24 {
        return Err(DeviceError::DapFrameUnreadable {
            detail: format!("the Content-Length {length} is implausible"),
        });
    }
    let body_start = header_end + 4;
    if buffer.len() < body_start + length {
        return Ok(None);
    }
    Ok(Some((
        buffer[body_start..body_start + length].to_vec(),
        body_start + length,
    )))
}

/// The bidirectional DAP transport: the client side (the IDE) and the
/// debugger side (`lldb-dap`) both ride it.
pub trait DapTransport {
    /// Sends one framed message body.
    ///
    /// # Errors
    ///
    /// [`DeviceError::DapFrameUnreadable`] when the transport refuses.
    fn send(&mut self, body: &[u8]) -> DeviceResult<()>;

    /// Receives the next complete message body (blocking), or `None`
    /// when the peer closed the session.
    ///
    /// # Errors
    ///
    /// [`DeviceError::DapFrameUnreadable`] when a frame does not read.
    fn recv(&mut self) -> DeviceResult<Option<Vec<u8>>>;
}

/// The debugger spawn seam: the real spawn (`lldb-dap` with piped
/// stdio) is the toolchain lane; the T2 lane journals the planned argv
/// and replays the recorded debugger session.
pub trait DebuggerSpawn {
    /// Spawns the debugger over its stdio transport.
    ///
    /// # Errors
    ///
    /// [`DeviceError::LldbDapUnavailable`] when the spawn cannot run
    /// (the host carries no lldb-dap, or the replay refuses).
    fn spawn(&mut self, argv: &[String]) -> DeviceResult<Box<dyn DapTransport>>;
}

/// The adapter capabilities the initialize response carries (the
/// documented boolean capability set the hobereau bridge honors).
#[must_use]
pub fn adapter_capabilities() -> Value {
    json!({
        "supportsConfigurationDoneRequest": true,
        "supportsTerminateRequest": true,
        "supportsSetVariable": true,
        "supportSuspendDebuggee": true,
        "supportTerminateDebuggee": true,
    })
}

/// The DAP adapter: the client transport, the spawn seam and the
/// generated launch configuration the `launch` request merges.
pub struct DapAdapter<C: DapTransport, S: DebuggerSpawn> {
    client: C,
    spawn: S,
    /// The generated launch configuration (the debug flow's product):
    /// the source-map, the init commands and the program ride the
    /// client's `launch` arguments.
    generated: LaunchConfiguration,
    /// The argv the adapter plans for the debugger (the argv0 plus the
    /// documented arguments; the empty tail keeps the argv explicit).
    argv_tail: Vec<String>,
}

/// The session report the adapter returns when the client closes the
/// session: the planned debugger argv, the merged launch arguments the
/// debugger received, and the relay counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DapSessionReport {
    /// The debugger argv the spawn seam received.
    pub debugger_argv: Vec<String>,
    /// The merged launch arguments the debugger's launch request rode.
    pub launch_arguments: Value,
    /// The client messages the adapter handled.
    pub client_messages: u32,
    /// The debugger messages relayed to the client.
    pub relayed_to_client: u32,
}

impl<C: DapTransport, S: DebuggerSpawn> DapAdapter<C, S> {
    /// Builds the adapter over the client transport, the spawn seam and
    /// the generated configuration.
    #[must_use]
    pub fn new(
        client: C,
        spawn: S,
        generated: LaunchConfiguration,
        argv_tail: Vec<String>,
    ) -> Self {
        Self {
            client,
            spawn,
            generated,
            argv_tail,
        }
    }

    /// Runs the session until the client closes: the initialize
    /// handshake (the capabilities response), the launch (the spawn +
    /// the merged arguments + the relay loop). The adapter owns
    /// `initialize` and `launch`; every other client request forwards
    /// to the debugger once it is running.
    ///
    /// # Errors
    ///
    /// [`DeviceError::DapFrameUnreadable`] when a frame does not read;
    /// [`DeviceError::LldbDapUnavailable`] when the spawn refuses;
    /// [`DeviceError::DapHandshakeInvalid`] when the client's first
    /// request is not `initialize` or a launch arrives without one.
    pub fn serve(&mut self) -> DeviceResult<DapSessionReport> {
        let mut report = DapSessionReport {
            debugger_argv: Vec::new(),
            launch_arguments: Value::Null,
            client_messages: 0,
            relayed_to_client: 0,
        };
        let mut debugger: Option<Box<dyn DapTransport>> = None;
        let mut initialized = false;
        while let Some(body) = self.client.recv()? {
            report.client_messages += 1;
            let message = parse_message(&body)?;
            match (message.message_type(), message.command()) {
                (Some("request"), Some("initialize")) => {
                    let response = json!({
                        "seq": 1,
                        "type": "response",
                        "request_seq": message.body.get("seq").cloned().unwrap_or(json!(0)),
                        "success": true,
                        "command": "initialize",
                        "body": adapter_capabilities(),
                    });
                    self.client.send(&render(&response))?;
                    initialized = true;
                }
                (Some("request"), Some("launch")) => {
                    if !initialized {
                        return Err(DeviceError::DapHandshakeInvalid {
                            detail: "the client sent launch before initialize".to_owned(),
                        });
                    }
                    let merged = merge_launch_arguments(&message.body, &self.generated);
                    let argv: Vec<String> = std::iter::once(LLDB_DAP_ARGV0.to_owned())
                        .chain(self.argv_tail.iter().cloned())
                        .collect();
                    let mut transport = self.spawn.spawn(&argv)?;
                    report.debugger_argv = argv;
                    // The initialize handshake with the debugger, then
                    // the merged launch request.
                    let debugger_initialize = json!({
                        "seq": 1,
                        "type": "request",
                        "command": "initialize",
                        "arguments": {"adapterID": "hobereau"},
                    });
                    transport.send(&render(&debugger_initialize))?;
                    let reply = recv_message(transport.as_mut())?;
                    self.client.send(&render(&reply.body))?;
                    report.relayed_to_client += 1;
                    let launch_request = json!({
                        "seq": 2,
                        "type": "request",
                        "command": "launch",
                        "arguments": merged,
                    });
                    report.launch_arguments = merged;
                    transport.send(&render(&launch_request))?;
                    // Relay the debugger's messages until the launch
                    // response rides through.
                    loop {
                        let reply = recv_message(transport.as_mut())?;
                        self.client.send(&render(&reply.body))?;
                        report.relayed_to_client += 1;
                        if reply.message_type() == Some("response")
                            && reply.command() == Some("launch")
                        {
                            break;
                        }
                    }
                    debugger = Some(transport);
                }
                (Some("request"), Some(command)) => {
                    // A client request after launch forwards to the
                    // debugger; its reply relays back.
                    let Some(transport) = debugger.as_mut() else {
                        return Err(DeviceError::DapHandshakeInvalid {
                            detail: format!(
                                "the client sent {command} before the launch handled it"
                            ),
                        });
                    };
                    transport.send(&body)?;
                    let reply = recv_message(transport.as_mut())?;
                    self.client.send(&render(&reply.body))?;
                    report.relayed_to_client += 1;
                }
                _ => {
                    return Err(DeviceError::DapFrameUnreadable {
                        detail: "the client message carries no request/response type".to_owned(),
                    });
                }
            }
        }
        Ok(report)
    }
}

/// Parses a DAP body: it must be a JSON object carrying a `type`.
fn parse_message(body: &[u8]) -> DeviceResult<DapMessage> {
    crate::check_json_size(body.len())
        .map_err(|detail| DeviceError::DapFrameUnreadable { detail })?;
    let body: Value =
        serde_json::from_slice(body).map_err(|error| DeviceError::DapFrameUnreadable {
            detail: format!("the message body does not parse as JSON: {error}"),
        })?;
    let message = DapMessage { body };
    if message.message_type().is_none() {
        return Err(DeviceError::DapFrameUnreadable {
            detail: "the message body carries no type".to_owned(),
        });
    }
    Ok(message)
}

/// Receives one framed message through the transport.
fn recv_message(transport: &mut dyn DapTransport) -> DeviceResult<DapMessage> {
    let Some(body) = transport.recv()? else {
        return Err(DeviceError::DapFrameUnreadable {
            detail: "the peer closed the session mid-handshake".to_owned(),
        });
    };
    parse_message(&body)
}

/// Renders a message to its compact JSON body bytes.
fn render(message: &Value) -> Vec<u8> {
    serde_json::to_vec(message).expect("the DAP message serializes")
}

/// Merges the generated configuration into the client's launch
/// arguments (A2's "the generated configuration"): the adapter-owned
/// fields (program, sourceMap, initCommands, stopOnEntry, cwd, env)
/// ride the generated values unless the client named the same field —
/// the client's explicit values win (the IDE user sees what they
/// asked for); the generated source-map rides as a fallback when the
/// client named none.
///
/// # Panics
///
/// Never: the merge only reads already-parsed JSON values.
#[must_use]
pub fn merge_launch_arguments(client_request: &Value, generated: &LaunchConfiguration) -> Value {
    let client_arguments = client_request
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut merged = serde_json::Map::new();
    // The required trio keeps the generated identity.
    merged.insert("type".to_owned(), json!(crate::vscode::LLDB_DAP_TYPE));
    merged.insert("request".to_owned(), json!("launch"));
    merged.insert("name".to_owned(), json!(generated.name));
    // The program: the client's explicit value wins, else the
    // generated one.
    let program = client_arguments
        .get("program")
        .cloned()
        .unwrap_or_else(|| json!(generated.program));
    merged.insert("program".to_owned(), program);
    // The optional generated fields: the client wins when present.
    for key in ["args", "cwd", "env", "stopOnEntry", "console"] {
        if let Some(value) = client_arguments.get(key) {
            merged.insert(key.to_owned(), value.clone());
        }
    }
    if !generated.args.is_empty() && !client_arguments.contains_key("args") {
        merged.insert("args".to_owned(), json!(generated.args));
    }
    if let Some(cwd) = &generated.cwd
        && !client_arguments.contains_key("cwd")
    {
        merged.insert("cwd".to_owned(), json!(cwd));
    }
    if !generated.env.is_empty() && !client_arguments.contains_key("env") {
        merged.insert("env".to_owned(), json!(generated.env));
    }
    if generated.stop_on_entry && !client_arguments.contains_key("stopOnEntry") {
        merged.insert("stopOnEntry".to_owned(), json!(true));
    }
    if let Some(console) = &generated.console
        && !client_arguments.contains_key("console")
    {
        merged.insert("console".to_owned(), json!(console));
    }
    // The adapter-owned commands and map: the generated init commands
    // ride first, the client's extras after; the source-map falls back
    // to the generated pairs.
    let mut init_commands: Vec<Value> = generated
        .init_commands
        .iter()
        .map(|command| json!(command))
        .collect();
    if let Some(Value::Array(client_commands)) = client_arguments.get("initCommands") {
        init_commands.extend(client_commands.iter().cloned());
    }
    if !init_commands.is_empty() {
        merged.insert("initCommands".to_owned(), Value::Array(init_commands));
    }
    let source_map = if let Some(map) = client_arguments.get("sourceMap") {
        map.clone()
    } else {
        let pairs: Vec<Value> = generated
            .source_map
            .iter()
            .map(|(from, to)| json!([from, to]))
            .collect();
        Value::Array(pairs)
    };
    if source_map != Value::Array(Vec::new()) {
        merged.insert("sourceMap".to_owned(), source_map);
    }
    if !generated.pre_run_commands.is_empty() {
        merged.insert(
            "preRunCommands".to_owned(),
            json!(generated.pre_run_commands),
        );
    }
    Value::Object(merged)
}

/// The real `lldb-dap` spawn: the piped-stdio child rides the
/// sanctioned `hbr-exec` `DapProcess` seam (HM-07 A1: the only
/// process-spawn sites live in hbr-exec — HM-90 adds the live-child
/// shape the DAP bridge needs).
pub struct LldbDapProcess {
    process: hbr_exec::dap_process::DapProcess,
}

impl LldbDapProcess {
    /// Spawns `lldb-dap` (the argv's argv0 must be the binary; the
    /// adapter plans it) with piped stdio.
    ///
    /// # Errors
    ///
    /// [`DeviceError::LldbDapUnavailable`] when the binary is missing
    /// or the spawn fails (the sandbox hosts carry no lldb-dap — the
    /// refusal is the honest not-run state).
    pub fn spawn(argv: &[String]) -> DeviceResult<Self> {
        let process = hbr_exec::dap_process::DapProcess::spawn(argv).map_err(|diagnostic| {
            DeviceError::LldbDapUnavailable {
                detail: diagnostic.message().to_owned(),
            }
        })?;
        Ok(Self { process })
    }
}

impl DapTransport for LldbDapProcess {
    fn send(&mut self, body: &[u8]) -> DeviceResult<()> {
        self.process
            .send(&encode_frame(body))
            .map_err(|diagnostic| DeviceError::LldbDapUnavailable {
                detail: diagnostic.message().to_owned(),
            })
    }

    fn recv(&mut self) -> DeviceResult<Option<Vec<u8>>> {
        self.process
            .recv_frame()
            .map_err(|diagnostic| DeviceError::LldbDapUnavailable {
                detail: diagnostic.message().to_owned(),
            })
    }
}

/// The replay client transport: the recorded client session (the frame
/// log's `client` side) drives the adapter's `serve`.
pub struct ReplayDapTransport {
    frames: std::collections::VecDeque<Vec<u8>>,
    /// The journal of the bodies this side received (the adapter's
    /// responses).
    journal: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl ReplayDapTransport {
    /// Builds the replay transport from the recorded bodies (each an
    /// already-parsed JSON value; the framing layer the session rides
    /// is exercised separately by the encode/decode pins).
    ///
    /// # Panics
    ///
    /// Never for well-formed JSON values: the bodies serialize through
    /// the same renderer the adapter's responses ride.
    ///
    /// # Errors
    ///
    /// Never: the constructor infallibly builds the replay queue.
    #[must_use]
    pub fn from_bodies(
        bodies: &[Value],
        journal: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
    ) -> Self {
        Self {
            frames: bodies
                .iter()
                .map(|body| serde_json::to_vec(body).expect("the recorded body serializes"))
                .collect(),
            journal,
        }
    }
}

impl DapTransport for ReplayDapTransport {
    fn send(&mut self, body: &[u8]) -> DeviceResult<()> {
        crate::check_json_size(body.len())
            .map_err(|detail| DeviceError::DapFrameUnreadable { detail })?;
        let message: Value =
            serde_json::from_slice(body).map_err(|error| DeviceError::DapFrameUnreadable {
                detail: format!("the adapter sent an unparseable body: {error}"),
            })?;
        self.journal
            .lock()
            .expect("the journal never poisons")
            .push(message);
        Ok(())
    }

    fn recv(&mut self) -> DeviceResult<Option<Vec<u8>>> {
        Ok(self.frames.pop_front())
    }
}

/// The replay debugger spawn: journals the planned argv and returns a
/// replay transport over the recorded debugger session.
pub struct ReplayDebuggerSpawn {
    /// The argv journal.
    pub argv: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    /// The recorded debugger-side bodies (the initialize reply, the
    /// launch response, the events).
    pub debugger_bodies: Vec<Value>,
    /// The debugger-side journal (what the adapter sent it).
    pub journal: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl DebuggerSpawn for ReplayDebuggerSpawn {
    fn spawn(&mut self, argv: &[String]) -> DeviceResult<Box<dyn DapTransport>> {
        self.argv
            .lock()
            .expect("the argv journal never poisons")
            .push(argv.to_vec());
        Ok(Box::new(ReplayDapTransport::from_bodies(
            &self.debugger_bodies,
            self.journal.clone(),
        )))
    }
}
