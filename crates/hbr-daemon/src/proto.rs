//! Protocol v1 (HM-56 scope): length-prefixed serde frames over the unix
//! socket, the `PROTO_VERSION` handshake and the request/response/event
//! frame set. The wire is `serde_json` with camelCase keys; every frame is
//! one `u32` little-endian byte length followed by exactly that many JSON
//! bytes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::DaemonError;

/// The protocol version the client speaks and a freshly spawned server
/// answers with. A mismatch triggers the A4 transparent restart.
pub const PROTO_VERSION: u16 = 1;

/// The frame size cap (`HBR-1804` beyond it): a build's stdout rides one
/// frame, so the cap stays generous, but a runaway peer cannot stream
/// unbounded bytes at the daemon.
pub const MAX_FRAME_BYTES: u32 = 64 * 1024 * 1024;

/// The client → server frames (protocol v1). The FIRST frame on every
/// connection is `Hello`; everything else before the server's `Welcome` is
/// a typed `HBR-1804` refusal.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    /// The handshake: the client's [`PROTO_VERSION`].
    Hello {
        /// The client's protocol version.
        version: u16,
    },
    /// Host one build in the daemon (A1).
    Build {
        /// The build request (argv tail, env, cwd — execution data, never
        /// cache identity).
        request: BuildRequest,
    },
    /// Ask for the status document (the `daemon-status-v1` JSON).
    Status,
    /// Ask the daemon to exit cleanly (A3: socket and lock removed).
    Stop,
    /// Ask for the last `tail` log lines from the daemon's ring.
    Logs {
        /// How many lines to return.
        tail: usize,
    },
}

/// The daemon-hosted build request: the client's argv tail, its exact
/// environment, its working directory and an optional wall-clock budget.
/// Execution data only — nothing here enters a key or a persisted state
/// (A.6: absolute paths never enter keys; this struct is never hashed).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BuildRequest {
    /// The client argv after the binary name (`["build", "--json"]`).
    pub argv_tail: Vec<String>,
    /// The client's environment, exactly (the child receives this plus the
    /// no-daemon guard, nothing else).
    pub env: BTreeMap<String, String>,
    /// The client's working directory (the build's cwd).
    pub cwd: String,
    /// Optional whole-run budget in seconds (`None` waits unbounded).
    pub timeout_secs: Option<u64>,
}

/// The server → client frames (protocol v1). `Welcome` is always the first
/// reply; `BuildDone` (or `Refused`) ends a build exchange; `Stopped` ends
/// a `Stop` exchange before the daemon exits.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    /// The handshake reply: the server's protocol version and pid.
    Welcome {
        /// The server's protocol version (the client compares with its own
        /// and drives the A4 restart on mismatch).
        version: u16,
        /// The server process id (status/provenance display only).
        pid: u32,
    },
    /// One live progress line of a daemon-hosted build (the "event
    /// streaming" of protocol v1: the child's stderr, forwarded as it
    /// appears).
    Output {
        /// The line (newline stripped).
        line: String,
    },
    /// The build exchange is over: the child's exit code and its captured
    /// stdout bytes (verbatim, so the client's stdout is byte-identical to
    /// the in-process run).
    BuildDone {
        /// The child's exit code.
        exit: i32,
        /// The child's stdout, verbatim (UTF-8; non-UTF-8 bytes are
        /// lossily rendered, the build's stdout is always UTF-8 JSON).
        stdout: String,
        /// Extra provenance when the child died by signal.
        detail: Option<String>,
    },
    /// The warm fast path answered up to date (HM-58 A1): the daemon's
    /// state generation was stable (no watcher events since the last
    /// build) and the build fingerprint matched the last-recorded one, so
    /// zero stat calls ran and no build child spawned. The fingerprint hex
    /// is the provenance the client echoes (the consult is a no-op exit 0).
    UpToDate {
        /// The matching build fingerprint (hex).
        fingerprint: String,
    },
    /// The status document reply (the `daemon-status-v1` JSON object).
    StatusReply {
        /// The status document.
        reply: serde_json::Value,
    },
    /// The log ring reply.
    LogsReply {
        /// The last `tail` lines, oldest first.
        lines: Vec<String>,
    },
    /// The daemon exits after this frame (A3 cleanup has already run).
    Stopped {
        /// Whether the socket file was removed.
        removed_socket: bool,
        /// Whether the lock file was removed.
        removed_lock: bool,
    },
    /// A typed refusal (the registry code plus the human text).
    Refused {
        /// The registry code (`HBR-18xx`).
        code: u16,
        /// The diagnostic message.
        message: String,
        /// The remediation line.
        remediation: String,
    },
}

/// Reads exactly one length-prefixed frame from `reader`.
///
/// # Errors
///
/// [`DaemonError::FrameInvalid`] on a short read, an oversized length or a
/// non-JSON payload; [`DaemonError::Io`] propagates IO failures.
pub fn read_frame<R: std::io::Read>(
    reader: &mut R,
    scratch: &mut Vec<u8>,
) -> Result<Vec<u8>, DaemonError> {
    let mut length_bytes = [0u8; 4];
    reader.read_exact(&mut length_bytes)?;
    let length = u32::from_le_bytes(length_bytes);
    if length > MAX_FRAME_BYTES {
        return Err(DaemonError::FrameInvalid {
            detail: format!("frame length {length} exceeds the {MAX_FRAME_BYTES}-byte cap"),
        });
    }
    scratch.clear();
    scratch.resize(length as usize, 0);
    reader.read_exact(scratch)?;
    Ok(scratch.clone())
}

/// Reads one frame and decodes it as `T`.
///
/// # Errors
///
/// [`DaemonError::FrameInvalid`] when the payload is not valid JSON for
/// `T`.
pub fn read_frame_as<T: serde::de::DeserializeOwned, R: std::io::Read>(
    reader: &mut R,
    scratch: &mut Vec<u8>,
) -> Result<T, DaemonError> {
    let bytes = read_frame(reader, scratch)?;
    serde_json::from_slice(&bytes).map_err(|error| DaemonError::FrameInvalid {
        detail: format!("frame is not a valid message: {error}"),
    })
}

/// Writes one length-prefixed frame to `writer`.
///
/// # Errors
///
/// [`DaemonError::FrameInvalid`] when the encoded frame exceeds the cap;
/// [`DaemonError::Io`] propagates IO failures.
pub fn write_frame<T: Serialize, W: std::io::Write>(
    writer: &mut W,
    frame: &T,
) -> Result<(), DaemonError> {
    let payload = serde_json::to_vec(frame).map_err(|error| DaemonError::FrameInvalid {
        detail: format!("frame does not serialize: {error}"),
    })?;
    let length = u32::try_from(payload.len()).map_err(|_| DaemonError::FrameInvalid {
        detail: format!("frame payload of {} bytes exceeds the cap", payload.len()),
    })?;
    if length > MAX_FRAME_BYTES {
        return Err(DaemonError::FrameInvalid {
            detail: format!("frame length {length} exceeds the {MAX_FRAME_BYTES}-byte cap"),
        });
    }
    writer.write_all(&length.to_le_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame round-trips through the length prefix byte-identically.
    #[test]
    fn frame_round_trip() {
        let frame = ClientFrame::Build {
            request: BuildRequest {
                argv_tail: vec!["build".to_owned(), "--json".to_owned()],
                env: BTreeMap::from([("HBR_X".to_owned(), "1".to_owned())]),
                cwd: "/tmp/scratch".to_owned(),
                timeout_secs: Some(90),
            },
        };
        let mut buffer = Vec::new();
        write_frame(&mut buffer, &frame).expect("the frame writes");
        let mut reader = std::io::Cursor::new(buffer);
        let mut scratch = Vec::new();
        let decoded: ClientFrame =
            read_frame_as(&mut reader, &mut scratch).expect("the frame reads");
        match decoded {
            ClientFrame::Build { request } => {
                assert_eq!(request.argv_tail, ["build", "--json"]);
                assert_eq!(request.env["HBR_X"], "1");
                assert_eq!(request.timeout_secs, Some(90));
            }
            other => panic!("the wrong frame decoded: {other:?}"),
        }
    }

    /// An oversized length is refused before any payload is read.
    #[test]
    fn oversized_length_is_refused() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(MAX_FRAME_BYTES + 1).to_le_bytes());
        bytes.extend_from_slice(b"junk");
        let mut reader = std::io::Cursor::new(bytes);
        let mut scratch = Vec::new();
        let error = read_frame(&mut reader, &mut scratch).unwrap_err();
        assert!(matches!(error, DaemonError::FrameInvalid { .. }));
        assert_eq!(
            error.diagnostic().remediation(),
            "speak protocol v1: one length-prefixed frame per message within the size cap"
        );
    }

    /// The handshake frames carry their versions as typed keys.
    #[test]
    fn handshake_frames_serialize_versions() {
        let hello = ClientFrame::Hello {
            version: PROTO_VERSION,
        };
        let json = serde_json::to_value(&hello).expect("the frame is JSON");
        assert_eq!(json["type"], "hello");
        assert_eq!(json["version"], PROTO_VERSION);
        let welcome = ServerFrame::Welcome {
            version: PROTO_VERSION,
            pid: 4242,
        };
        let json = serde_json::to_value(&welcome).expect("the frame is JSON");
        assert_eq!(json["type"], "welcome");
        assert_eq!(json["pid"], 4242);
    }
}
