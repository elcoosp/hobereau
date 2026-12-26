//! JSON-RPC 2.0 envelopes and the LSP base-protocol framing.
//!
//! BSP rides the Language Server Protocol's base protocol: every message
//! is one JSON document preceded by `Content-Length: <n>\r\n\r\n`. The
//! envelopes are the JSON-RPC 2.0 shapes (request, notification,
//! response); the payloads stay `serde_json::Value` at this layer — the
//! typed BSP DTOs live in [`crate::proto`] and the session decodes them
//! per method.

use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The JSON-RPC 2.0 parse error code.
pub const RPC_PARSE_ERROR: i32 = -32700;
/// The JSON-RPC 2.0 invalid-request error code.
pub const RPC_INVALID_REQUEST: i32 = -32600;
/// The JSON-RPC 2.0 unknown-method error code (the BSP server answers it
/// with the registry code in the `data` field, `HBR-2105`).
pub const RPC_METHOD_NOT_FOUND: i32 = -32601;
/// The JSON-RPC 2.0 invalid-params error code.
pub const RPC_INVALID_PARAMS: i32 = -32602;
/// The BSP server's typed server-error code: every registry-mapped
/// refusal answers as `-32000` with `data.code` carrying the `HBR-21xx`
/// value and `data.message`/`data.remediation` the diagnostic text.
pub const RPC_SERVER_ERROR: i32 = -32000;

/// A request id: JSON-RPC allows numbers and strings; BSP clients use
/// numbers.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    /// A numeric id (the common shape).
    Number(i64),
    /// A string id.
    Text(String),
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
        /// The method name (`"workspace/buildTargets"`).
        method: String,
        /// The params (may be absent for parameterless calls).
        #[serde(default, skip_serializing_if = "Value::is_null")]
        params: Value,
    },
    /// A client → server or server → client event with no answer.
    Notification {
        /// Always `"2.0"`.
        jsonrpc: String,
        /// The method name (`"build/taskStart"`).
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

impl Message {
    /// Builds a request from raw parts.
    #[must_use]
    pub fn request(id: i64, method: &str, params: Value) -> Self {
        Message::Request {
            jsonrpc: String::from("2.0"),
            id: RequestId::Number(id),
            method: method.to_owned(),
            params,
        }
    }

    /// Builds a notification from raw parts.
    #[must_use]
    pub fn notification(method: &str, params: Value) -> Self {
        Message::Notification {
            jsonrpc: String::from("2.0"),
            method: method.to_owned(),
            params,
        }
    }

    /// Builds a successful response.
    #[must_use]
    pub fn success(id: RequestId, result: Value) -> Self {
        Message::Response {
            jsonrpc: String::from("2.0"),
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Builds an error response.
    #[must_use]
    pub fn failure(id: RequestId, error: ResponseError) -> Self {
        Message::Response {
            jsonrpc: String::from("2.0"),
            id,
            result: None,
            error: Some(error),
        }
    }

    /// Decodes one envelope from a JSON value (the replay fixtures carry
    /// the raw JSON).
    ///
    /// # Errors
    ///
    /// [`serde_json::Error`] when the value is none of the three shapes.
    pub fn from_value(value: &Value) -> serde_json::Result<Self> {
        serde_json::from_value(value.clone())
    }

    /// The message kind label (`"request"`, `"notification"`,
    /// `"response"`) for transcript rendering.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Message::Request { .. } => "request",
            Message::Notification { .. } => "notification",
            Message::Response { .. } => "response",
        }
    }

    /// The request/notification method (responses carry none).
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        match self {
            Message::Request { method, .. } | Message::Notification { method, .. } => Some(method),
            Message::Response { .. } => None,
        }
    }
}

/// The JSON-RPC error object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    /// The JSON-RPC (or server) error code.
    pub code: i32,
    /// The human message.
    pub message: String,
    /// The structured data: the registry code rides `data.code`
    /// (`HBR-2105` etc.), the remediation in `data.remediation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ResponseError {
    /// Builds a JSON-RPC error object from the crate's diagnostic
    /// contract (the `HBR-21xx` code, message and remediation ride
    /// `data`).
    #[must_use]
    pub fn from_diagnostic(diagnostic: &hbr_diag::Diagnostic) -> Self {
        ResponseError {
            code: RPC_SERVER_ERROR,
            message: diagnostic.message().to_owned(),
            data: Some(serde_json::json!({
                "code": diagnostic.code().raw(),
                "remediation": diagnostic.remediation(),
            })),
        }
    }

    /// Builds the method-not-found refusal.
    #[must_use]
    pub fn method_not_found(method: &str) -> Self {
        ResponseError {
            code: RPC_METHOD_NOT_FOUND,
            message: format!("the method is not served: {method}"),
            data: Some(serde_json::json!({
                "code": crate::error::BspError::ProtocolInvalid {
                    detail: format!("unknown method {method}"),
                }
                .diagnostic()
                .code()
                .raw(),
                "remediation": "send the documented BSP method and parameter shapes; \
                                the server answers JSON-RPC 2.0 error objects with the \
                                registry code in the data field",
            })),
        }
    }
}

/// The base-protocol header's content-length key.
const CONTENT_LENGTH: &str = "Content-Length:";

/// The maximum body size one framed message may declare (HM-118 A2): a
/// larger `Content-Length` refuses before the body buffer is allocated.
const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Reads one framed JSON-RPC message (the LSP base protocol:
/// `Content-Length` header, CRLFs, then the body).
///
/// # Errors
///
/// [`std::io::Error`] on transport failures and on a malformed header;
/// `Ok(None)` marks the peer's clean hangup.
pub fn read_message<R: BufRead>(reader: &mut R) -> std::io::Result<Option<Message>> {
    let mut length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            // The peer hung up; an unfinished header is a clean EOF for a
            // replay harness that closes after `exit`.
            return Ok(None);
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            // The header/body separator: the headers are done.
            break;
        }
        if let Some(value) = trimmed.strip_prefix(CONTENT_LENGTH) {
            length = value.trim().parse::<usize>().ok();
        }
        // Unknown headers (Content-Type) are skipped per the base
        // protocol.
    }
    let length = length.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the frame carries no Content-Length header",
        )
    })?;
    // HM-118 A2: the frame length is attacker-controlled wire data; the
    // body buffer is allocated only under the parse limit (a larger frame
    // refuses typed, before any allocation).
    if length > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "the frame Content-Length {length} exceeds the {MAX_FRAME_BYTES}-byte parse limit"
            ),
        ));
    }
    let mut body = vec![0_u8; length];
    reader.read_exact(&mut body)?;
    let message: Message = serde_json::from_slice(&body)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()))?;
    Ok(Some(message))
}

/// Writes one framed JSON-RPC message.
///
/// # Errors
///
/// [`std::io::Error`] when the sink fails.
pub fn write_message<W: Write>(writer: &mut W, message: &Message) -> std::io::Result<()> {
    let body = serde_json::to_vec(message)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()))?;
    write!(writer, "{CONTENT_LENGTH} {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request round-trips through the framing byte-exactly shaped:
    /// header, blank line, body; and reads back into the same message.
    #[test]
    fn frames_round_trip() {
        let original = Message::request(7, "workspace/buildTargets", serde_json::json!({}));
        let mut buffer = Vec::new();
        write_message(&mut buffer, &original).expect("write");
        let text = String::from_utf8(buffer).expect("utf-8");
        assert!(
            text.starts_with("Content-Length: "),
            "the base-protocol header rides: {text}"
        );
        assert!(text.contains("\r\n\r\n"), "header/body separator");
        let mut reader = std::io::BufReader::new(text.as_bytes());
        let read = read_message(&mut reader).expect("read").expect("frame");
        assert_eq!(read, original);
    }

    /// A peer hangup reads as `None`; a body shorter than its declared
    /// length is an error, never a partial message.
    #[test]
    fn eof_and_malformed_frames_fail_closed() {
        let mut empty = std::io::BufReader::new(&b""[..]);
        assert!(matches!(read_message(&mut empty), Ok(None)));
        let broken = b"Content-Length: 99\r\n\r\n{}";
        let mut reader = std::io::BufReader::new(&broken[..]);
        assert!(read_message(&mut reader).is_err());
        let no_header = b"\r\n\r\n{}\r\n";
        let mut reader = std::io::BufReader::new(&no_header[..]);
        assert!(read_message(&mut reader).is_err());
    }

    /// Unknown headers are skipped (the base protocol allows Content-Type),
    /// an unparseable Content-Length and a non-JSON body both refuse.
    #[test]
    fn headers_and_bodies_fail_closed() {
        let body = br#"{"jsonrpc":"2.0","method":"exit"}"#;
        let mut wire = format!(
            "Content-Type: application/vscode-jsonrpc\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        wire.extend_from_slice(body);
        let mut reader = std::io::BufReader::new(&wire[..]);
        let message = read_message(&mut reader)
            .expect("unknown headers skipped")
            .expect("frame");
        assert!(matches!(message, Message::Notification { .. }));

        let bad_length = b"Content-Length: not-a-number\r\n\r\n{}";
        let mut reader = std::io::BufReader::new(&bad_length[..]);
        assert!(read_message(&mut reader).is_err());

        let bad_body = b"Content-Length: 4\r\n\r\n{nop";
        let mut reader = std::io::BufReader::new(&bad_body[..]);
        let error = read_message(&mut reader).expect_err("non-JSON body refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    /// The error builders carry the registry code and remediation in
    /// `data`, and an unknown method uses the JSON-RPC method-not-found
    /// code.
    #[test]
    fn error_builders_carry_the_registry_contract() {
        let from_diagnostic = ResponseError::from_diagnostic(
            &crate::error::BspError::TargetUnknown {
                detail: String::from("bsp://x/Ghost"),
            }
            .diagnostic(),
        );
        assert_eq!(from_diagnostic.code, RPC_SERVER_ERROR);
        assert_eq!(from_diagnostic.data.as_ref().expect("data")["code"], 2102);
        assert!(
            from_diagnostic.data.as_ref().expect("data")["remediation"]
                .as_str()
                .is_some_and(|text| text.starts_with("refresh")),
            "remediation carries the lowercase-verb contract"
        );
        let unknown = ResponseError::method_not_found("no/such");
        assert_eq!(unknown.code, RPC_METHOD_NOT_FOUND);
        assert_eq!(unknown.data.as_ref().expect("data")["code"], 2105);
    }

    /// The three JSON-RPC shapes decode to their enum arms, and a
    /// notification without params stays a notification.
    #[test]
    fn shapes_decode() {
        let request = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"m","params":{}});
        assert!(matches!(
            Message::from_value(&request),
            Ok(Message::Request {
                id: RequestId::Number(1),
                ..
            })
        ));
        let notification =
            serde_json::json!({"jsonrpc":"2.0","method":"build/taskStart","params":{}});
        assert!(matches!(
            Message::from_value(&notification),
            Ok(Message::Notification { .. })
        ));
        let response = serde_json::json!({"jsonrpc":"2.0","id":1,"result":{"ok":true}});
        assert!(matches!(
            Message::from_value(&response),
            Ok(Message::Response {
                result: Some(_),
                error: None,
                ..
            })
        ));
        let error_response =
            serde_json::json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"x"}});
        assert!(matches!(
            Message::from_value(&error_response),
            Ok(Message::Response {
                result: None,
                error: Some(_),
                ..
            })
        ));
    }
}
