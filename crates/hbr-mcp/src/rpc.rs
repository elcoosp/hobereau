//! JSON-RPC 2.0 envelopes over the MCP stdio transport.
//!
//! MCP rides the newline-delimited JSON transport: every message is one
//! JSON document on a single line (messages never contain embedded
//! newlines — the shapes are rendered compactly), read line by line from
//! the reader and written line by line to the writer. The envelopes are
//! the JSON-RPC 2.0 shapes (request, notification, response); the
//! payloads stay `serde_json::Value` at this layer — the typed tool DTOs
//! live in [`crate::tools`] and the session decodes them per method.

use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The JSON-RPC 2.0 parse error code.
pub const RPC_PARSE_ERROR: i32 = -32700;
/// The JSON-RPC 2.0 invalid-request error code.
pub const RPC_INVALID_REQUEST: i32 = -32600;
/// The JSON-RPC 2.0 unknown-method error code (the server answers it
/// with the registry code in the `data` field, `HBR-2401`).
pub const RPC_METHOD_NOT_FOUND: i32 = -32601;
/// The JSON-RPC 2.0 invalid-params error code.
pub const RPC_INVALID_PARAMS: i32 = -32602;
/// The server's typed server-error code: every registry-mapped refusal
/// answers as `-32000` with `data.code` carrying the `HBR-24xx` value and
/// `data.message`/`data.remediation` the diagnostic text.
pub const RPC_SERVER_ERROR: i32 = -32000;

/// A request id: JSON-RPC allows numbers and strings; MCP clients use
/// both.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    /// A numeric id (the common shape).
    Number(i64),
    /// A string id.
    Text(String),
}

impl RequestId {
    /// The id as the JSON value the transport echoes back.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            RequestId::Number(n) => Value::from(*n),
            RequestId::Text(text) => Value::from(text.as_str()),
        }
    }
}

/// A JSON-RPC message: request, notification or response. The three
/// shapes are distinguished exactly as JSON-RPC 2.0 distinguishes them
/// (id present + method → request; method only → notification; id +
/// result/error → response).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Message {
    /// A client → server call expecting an answer.
    Request {
        /// Always `"2.0"`.
        jsonrpc: String,
        /// The call id.
        id: RequestId,
        /// The method name (`"tools/call"`).
        method: String,
        /// The params (may be absent for parameterless calls).
        #[serde(default, skip_serializing_if = "Value::is_null")]
        params: Value,
    },
    /// A client → server or server → client event with no answer.
    Notification {
        /// Always `"2.0"`.
        jsonrpc: String,
        /// The method name (`"notifications/cancelled"`).
        method: String,
        /// The params (may be absent for parameterless events).
        #[serde(default, skip_serializing_if = "Value::is_null")]
        params: Value,
    },
    /// A server → client answer to a request.
    Response {
        /// Always `"2.0"`.
        jsonrpc: String,
        /// The answered call id.
        id: RequestId,
        /// The result payload (present on success).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        /// The error payload (present on refusal).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<ResponseError>,
    },
}

/// The JSON-RPC 2.0 error object a refusal answers with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    /// The JSON-RPC or server error code.
    pub code: i32,
    /// The human message.
    pub message: String,
    /// The typed data: `code` carries the `HBR-24xx` value,
    /// `remediation` the diagnostic text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ResponseError {
    /// Builds the typed error from an [`crate::error::McpError`]: the input-shaped
    /// refusals (`ParamsInvalid`, `ToolUnknown`) answer the JSON-RPC
    /// invalid-params code `-32602`; every registry-mapped refusal keeps
    /// `-32000` with `data.code` carrying the `HBR-24xx` value and
    /// `data.message`/`data.remediation` the diagnostic text.
    #[must_use]
    pub fn from_diagnostic(error: &crate::error::McpError) -> Self {
        let diagnostic = error.diagnostic();
        let code = match error {
            crate::error::McpError::ParamsInvalid { .. }
            | crate::error::McpError::ToolUnknown { .. } => RPC_INVALID_PARAMS,
            _ => RPC_SERVER_ERROR,
        };
        ResponseError {
            code,
            message: diagnostic.message().to_owned(),
            data: Some(serde_json::json!({
                "code": format!("HBR-{:04}", error.code()),
                "remediation": diagnostic.remediation(),
            })),
        }
    }
}

/// Reads one message from the reader: the next non-empty line parsed as
/// JSON. `Ok(None)` is the clean end of stream (the peer hung up); a
/// line that does not parse resolves to the parse error the caller
/// answers with. Empty lines between frames are skipped (the transport
/// tolerates stray newlines).
///
/// # Errors
///
/// [`std::io::Error`] when the read itself fails.
pub fn read_message<R: BufRead>(
    reader: &mut R,
) -> std::io::Result<Option<Result<Message, String>>> {
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if trimmed.trim().is_empty() {
            continue;
        }
        return Ok(Some(
            serde_json::from_str(trimmed).map_err(|error| error.to_string()),
        ));
    }
}

/// Writes one message to the writer as one compact JSON line followed by
/// a newline, then flushes (MCP clients read line-delimited frames).
///
/// # Errors
///
/// [`std::io::Error`] when the write or flush fails.
pub fn write_message<W: Write>(writer: &mut W, message: &Message) -> std::io::Result<()> {
    let mut line = serde_json::to_string(message).map_err(std::io::Error::other)?;
    line.push('\n');
    writer.write_all(line.as_bytes())?;
    writer.flush()
}

#[must_use]
pub fn response_ok(id: &RequestId, result: Value) -> Message {
    Message::Response {
        jsonrpc: String::from("2.0"),
        id: id.clone(),
        result: Some(result),
        error: None,
    }
}

/// Builds the error response for `id`.
#[must_use]
pub fn response_err(id: &RequestId, error: ResponseError) -> Message {
    Message::Response {
        jsonrpc: String::from("2.0"),
        id: id.clone(),
        result: None,
        error: Some(error),
    }
}

/// Builds the parse/invalid-request error response when no id is
/// recoverable (JSON-RPC answers with a `null` id).
#[must_use]
pub fn response_err_no_id(code: i32, message: &str) -> Message {
    Message::Response {
        jsonrpc: String::from("2.0"),
        id: RequestId::Text(String::new()),
        result: None,
        error: Some(ResponseError {
            code,
            message: message.to_owned(),
            data: Some(serde_json::json!({ "code": "HBR-2401" })),
        }),
    }
}
