//! Recorded-session replay (HM-106 A1): a recorded sourcekit-lsp session
//! (the client's frames and the server's recorded responses) feeds the
//! REAL session through [`replay_session`]; every produced frame must
//! equal the recorded counterpart after [`normalize_roots`] anchors the
//! recorded host's checkout path to `@repo` — the same discipline the
//! argv-oracle's normalizer applies, because recorded hosts differ and
//! the transcript must compare portable.
//!
//! The T3 recording lane (nightly macOS) produces the fixtures; the
//! checked-in fixture is the scripted stand-in the gates replay.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::BspError;
use crate::rpc::Message;
use crate::session::BspSession;

/// A recorded session: the client frames in order and the server frames
/// the recorded server produced for them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordedSession {
    /// The recorded client → server frames (requests and notifications).
    #[serde(default)]
    pub client: Vec<Message>,
    /// The recorded server → client frames (responses and notifications).
    #[serde(default)]
    pub server: Vec<Message>,
    /// The fixture's provenance (the recording host's stamp, or the
    /// scripted-fixture marker).
    #[serde(default)]
    pub recorded_by: String,
}

impl RecordedSession {
    /// Loads a recorded session from a JSON document.
    ///
    /// # Errors
    ///
    /// [`BspError::ProtocolInvalid`] when the document does not parse
    /// into the session shape.
    pub fn load(path: &Path) -> crate::error::BspResult<Self> {
        let text = std::fs::read_to_string(path).map_err(|error| BspError::ProtocolInvalid {
            detail: format!("the recording does not read ({error})"),
        })?;
        serde_json::from_str(&text).map_err(|error| BspError::ProtocolInvalid {
            detail: format!("the recording is not a session document: {error}"),
        })
    }
}

/// Feeds the recorded client frames through the real session and returns
/// the produced server frames (ordered).
#[must_use]
pub fn replay_session(session: &mut BspSession, recorded: &RecordedSession) -> Vec<Message> {
    let mut produced = Vec::new();
    for frame in &recorded.client {
        produced.extend(session.handle(frame));
    }
    produced
}

/// Asserts the produced frames equal the recorded server frames after the
/// documented root normalization, returning the divergence detail.
///
/// # Errors
///
/// [`BspError::ReplayMismatch`] naming the first diverging frame.
pub fn compare_replay(produced: &[Message], recorded: &[Message]) -> crate::error::BspResult<()> {
    if produced.len() != recorded.len() {
        return Err(BspError::ReplayMismatch {
            detail: format!(
                "frame count: recorded {}, produced {}",
                recorded.len(),
                produced.len()
            ),
        });
    }
    for (index, (left, right)) in produced.iter().zip(recorded.iter()).enumerate() {
        if left != right {
            return Err(BspError::ReplayMismatch {
                detail: format!("frame {index} diverged: recorded {left:?}, produced {right:?}"),
            });
        }
    }
    Ok(())
}

/// Normalizes the host-specific roots inside a frame's URIs and paths:
/// the workspace root substitutes `@repo`, the SDK root substitutes
/// `@sdk` — the argv-oracle's anchoring discipline, applied to a whole
/// JSON-RPC frame.
/// # Panics
///
/// Panics only if a frame fails to serialize or a normalized frame fails
/// to re-parse — both are programmer errors the rpc tests pin.
#[must_use]
pub fn normalize_roots(message: &Message, root: &Path, sdk_root: Option<&Path>) -> Message {
    let value = serde_json::to_value(message).expect("frame serializes");
    let normalized = normalize_value(value, root, sdk_root);
    serde_json::from_value(normalized).expect("normalized frame re-parses")
}

/// Walks a JSON value substituting the roots (strings only, in place).
fn normalize_value(
    value: serde_json::Value,
    root: &Path,
    sdk_root: Option<&Path>,
) -> serde_json::Value {
    match value {
        serde_json::Value::String(text) => {
            let mut text = text.replace(&root.to_string_lossy().to_string(), "@repo");
            if let Some(sdk) = sdk_root {
                text = text.replace(&sdk.to_string_lossy().to_string(), "@sdk");
            }
            serde_json::Value::String(text)
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items
                .into_iter()
                .map(|item| normalize_value(item, root, sdk_root))
                .collect(),
        ),
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, normalize_value(item, root, sdk_root)))
                .collect(),
        ),
        other => other,
    }
}

/// Renders the full transcript (client frames, recorded server frames,
/// produced frames) as the deterministic golden text.
///
/// # Panics
///
/// Panics only if a frame fails to serialize (a programmer error the
/// rpc tests pin).
#[must_use]
pub fn render_transcript(recorded: &RecordedSession, produced: &[Message]) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "# hm106 replay transcript (recorded_by: {})",
        recorded.recorded_by
    );
    let render = |text: &mut String, label: &str, frames: &[Message]| {
        let _ = writeln!(text, "## {label}");
        for frame in frames {
            let value = serde_json::to_value(frame).expect("frame serializes");
            let line = serde_json::to_string(&value).expect("canonical line");
            let _ = writeln!(text, "{line}");
        }
    };
    render(&mut text, "client", &recorded.client);
    render(&mut text, "recorded-server", &recorded.server);
    render(&mut text, "produced-server", produced);
    text
}

/// Compares against the checked-in golden (regenerate only with
/// `HBR_UPDATE_GOLDENS=1` — the repo's golden contract).
///
/// # Errors
///
/// # Panics
///
/// Panics only when the goldens directory has no parent (a programmer
/// error: the path is built in-crate).
///
/// # Errors
///
/// [`BspError::ReplayMismatch`] when the transcript diverges from the
/// golden.
pub fn assert_golden(transcript: &str, name: &str) -> crate::error::BspResult<()> {
    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(name);
    let update = std::env::var("HBR_UPDATE_GOLDENS").is_ok_and(|value| value == "1");
    if update || !golden_path.is_file() {
        let parent = golden_path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(|error| BspError::ReplayMismatch {
            detail: format!("the goldens directory does not create ({error})"),
        })?;
        std::fs::write(&golden_path, transcript).map_err(|error| BspError::ReplayMismatch {
            detail: format!("the golden does not write ({error})"),
        })?;
        return Ok(());
    }
    let golden =
        std::fs::read_to_string(&golden_path).map_err(|error| BspError::ReplayMismatch {
            detail: format!("the golden does not read ({error})"),
        })?;
    if golden != transcript {
        let first_difference = golden
            .lines()
            .zip(transcript.lines())
            .enumerate()
            .find(|(_, (expected, actual))| expected != actual)
            .map_or_else(
                || String::from("the line counts differ"),
                |(index, (expected, actual))| {
                    format!("line {}: recorded {expected}, produced {actual}", index + 1)
                },
            );
        return Err(BspError::ReplayMismatch {
            detail: first_difference,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// `normalize_roots` anchors the workspace root (and the SDK root)
    /// everywhere inside a frame, including nested arrays.
    #[test]
    fn normalization_anchors_every_root_occurrence() {
        let message = Message::success(
            crate::rpc::RequestId::Number(1),
            serde_json::json!({
                "compilerArguments": ["/checkout/Sources/App/Hello.swift",
                                      "-sdk", "/sdks/MacOSX.sdk"],
                "workingDirectory": "/checkout"
            }),
        );
        let normalized = normalize_roots(
            &message,
            Path::new("/checkout"),
            Some(Path::new("/sdks/MacOSX.sdk")),
        );
        let value = serde_json::to_value(&normalized).expect("serializes");
        assert_eq!(value["result"]["workingDirectory"], "@repo");
        assert_eq!(
            value["result"]["compilerArguments"][0],
            "@repo/Sources/App/Hello.swift"
        );
        assert_eq!(value["result"]["compilerArguments"][2], "@sdk");
    }

    /// `compare_replay` names the first diverging frame.
    #[test]
    fn comparison_names_the_first_divergence() {
        let recorded = vec![Message::request(1, "m", serde_json::json!({}))];
        let produced = vec![Message::request(2, "m", serde_json::json!({}))];
        let error = compare_replay(&produced, &recorded).expect_err("diverges");
        match error {
            BspError::ReplayMismatch { detail } => {
                assert!(detail.contains("frame 0"), "names the frame: {detail}");
            }
            other => panic!("unexpected error {other:?}"),
        }
    }

    /// An empty root refuses to open (no Package.swift, no .xcodeproj) —
    /// the replay harness never fabricates a session.
    #[test]
    fn empty_root_refuses_to_open() {
        let config = crate::session::BspSessionConfig {
            workspace_root: std::env::temp_dir()
                .join(format!("hm106-replay-{}", std::process::id())),
            configuration: String::from("Debug"),
            sdk_root: None,
            derived_root: None,
            toolchain_fingerprint: String::from("replay-fp"),
            platform: crate::session::SessionPlatform::MacOs,
            socket_dir: None,
            env: BTreeMap::new(),
        };
        let _ = std::fs::create_dir_all(&config.workspace_root);
        assert!(BspSession::open(&config).is_err());
        let recorded = RecordedSession {
            client: Vec::new(),
            server: Vec::new(),
            recorded_by: String::from("unit"),
        };
        let produced = vec![];
        assert!(compare_replay(&produced, &recorded.server).is_ok());
    }
}
