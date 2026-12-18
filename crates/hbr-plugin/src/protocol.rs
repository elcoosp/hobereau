//! The versioned JSON-RPC protocol plugins speak over stdio (HM-112
//! Scope: "Plugins are executables speaking versioned JSON-RPC over
//! stdio").
//!
//! The host drives one request per spawn: the executable receives the
//! JSON-RPC request on its stdin (one line), answers one JSON-RPC
//! response on its stdout, and exits. Two exchanges make a plugin build:
//!
//! 1. `initialize` — the version-and-capability handshake. The host
//!    sends its [`PROTOCOL_VERSION`] and the capability words it may
//!    exercise; the plugin answers the version it speaks (A3: negotiated,
//!    mismatches fail closed), its own version and the capabilities it
//!    provides.
//! 2. `plugin/perform` — one action's work. The host sends the action
//!    name, the declared input tokens with their digests and the declared
//!    output paths; the plugin answers the output contents (text or
//!    base64). The host materializes declared outputs into the worktree —
//!    a plugin never writes undeclared paths (the sandbox denies them
//!    anyway, ADR-0021).
//!
//! Envelopes follow `JSON-RPC 2.0` shapes: `{"jsonrpc":"2.0","id":N,
//! "method":…,"params":{…}}` in, `{"jsonrpc":"2.0","id":N,"result":{…}}`
//! (or `{"error":{…}}`) out. Everything is `camelCase` over the wire and
//! `snake_case` in the Rust API (the serde rename convention of the
//! other protocol crates).

use serde::{Deserialize, Serialize};

/// The protocol version this host speaks (HM-112 risk mitigation: "the
/// version field and capability negotiation from day one"). The plugin
/// answers the version it speaks; a mismatch refuses (`HBR-2203`).
pub const PROTOCOL_VERSION: u32 = 1;

/// The `initialize` request the host sends on the first spawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HelloRequest {
    /// The protocol version the host speaks.
    #[serde(rename = "protocolVersion")]
    pub protocol_version: u32,
    /// The capability words the host may exercise for this plugin.
    pub capabilities: Vec<String>,
}

/// The `initialize` response's `result`: what the plugin speaks.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HelloResult {
    /// The protocol version the plugin speaks (A3).
    #[serde(rename = "protocolVersion")]
    pub protocol_version: u32,
    /// The plugin's own version, when it reports one (informational).
    #[serde(rename = "pluginVersion")]
    pub plugin_version: Option<String>,
    /// The capability words the plugin provides. Well-formed words are
    /// validated by the caller ([`crate::manifest::Capability::parse`]).
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// The `plugin/perform` request: one action's declared surface and the
/// digests of its declared inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PerformRequest {
    /// The action name (`actions.<name>` in the declaration).
    pub action: String,
    /// The declared input tokens with their content digests, sorted.
    pub inputs: Vec<InputDigest>,
    /// The declared output paths, sorted (the plugin may only return
    /// these).
    pub outputs: Vec<String>,
}

/// One declared input's token and digest, as the perform request carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputDigest {
    /// The repo-relative token (`Sources/App.swift`).
    pub token: String,
    /// The BLAKE3 digest hex of the input's content.
    pub digest: String,
}

/// The `plugin/perform` response's `result`: the produced outputs and
/// anything the plugin wants on the build log.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PerformResult {
    /// The produced outputs, each one declared path with its content.
    #[serde(default)]
    pub outputs: Vec<OutputFile>,
    /// A short line for the build log (never parsed by the host).
    #[serde(default)]
    pub stdout: String,
}

/// One produced output: a declared path plus its bytes (text or base64).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct OutputFile {
    /// The declared output path the content belongs to.
    pub path: String,
    /// The output bytes as UTF-8 text (exactly one of `content` /
    /// `content_base64` must be present).
    #[serde(default)]
    pub content: Option<String>,
    /// The output bytes as standard base64 (exactly one of `content` /
    /// `content_base64` must be present).
    #[serde(rename = "contentBase64", default)]
    pub content_base64: Option<String>,
}

/// A JSON-RPC error object, as a refusing plugin answers.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RpcError {
    /// The JSON-RPC error code (the protocol does not assign codes; the
    /// plugin's own scheme rides verbatim into the diagnostic detail).
    pub code: i64,
    /// The refusal message.
    pub message: String,
}

/// The negotiated handshake the host builds from the `initialize` result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handshake {
    /// The protocol version the plugin speaks ([`PROTOCOL_VERSION`] when
    /// negotiation succeeded).
    pub protocol_version: u32,
    /// The plugin's own version, when reported.
    pub plugin_version: Option<String>,
    /// The capability words the plugin provides.
    pub capabilities: Vec<String>,
}

impl Handshake {
    /// Negotiates the handshake: the plugin's version must equal
    /// [`PROTOCOL_VERSION`] (HM-112 A3: "The protocol version is
    /// negotiated and mismatches fail closed with a fix" — the fix rides
    /// the diagnostic's remediation, `HBR-2203`).
    ///
    /// # Errors
    ///
    /// [`crate::PluginError::ProtocolVersion`] when the plugin speaks a
    /// different version.
    pub fn negotiate(plugin: &str, result: &HelloResult) -> Result<Self, crate::PluginError> {
        if result.protocol_version != PROTOCOL_VERSION {
            return Err(crate::PluginError::ProtocolVersion {
                plugin: plugin.to_owned(),
                plugin_version: result.protocol_version.to_string(),
                host_version: PROTOCOL_VERSION.to_string(),
            });
        }
        Ok(Handshake {
            protocol_version: result.protocol_version,
            plugin_version: result.plugin_version.clone(),
            capabilities: result.capabilities.clone(),
        })
    }
}
