//! The worker program's enrollment and document seams (HM-129 slice e):
//! the `hobereau-worker` binary parses argv, enrolls, fronts the CAS
//! lane, and reports schema-versioned documents. The logic lives here
//! (the bin stays thin), so the documents and the fail-closed enrollment
//! parse are unit-testable and the pins drive them through the REAL
//! spawned binary.
//!
//! Enrollment has two edges, one vocabulary: the live probe (the real
//! `hbr-toolchain` walk, macOS hosts) and the replay path — the
//! `worker-enrollment-record-v1` record the enrollment edge
//! (`examples/worker_enroll.rs`) prints and the T4 lane posts. The
//! record parse is fail-closed exactly like the declared-fingerprint
//! manifest (`crate::image::DeclaredFingerprint::parse`): the exact
//! advertisement wire constants are the only property names, the
//! toolchain fingerprint is required, and a record the agent cannot
//! trust refuses typed (`HBR-1917`) — a worker never enrolls with a
//! guessed fingerprint.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{RemoteError, RemoteResult};
use crate::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use crate::worker::WorkerAgent;

/// The schema stamp of the enrollment record the binary's replay path
/// parses (the exact document `examples/worker_enroll.rs` prints).
pub const ENROLLMENT_RECORD_SCHEMA: &str = "worker-enrollment-record-v1";

/// The schema stamp of the startup document the serve mode prints and
/// mirrors into the `--readiness` file.
pub const STARTUP_SCHEMA: &str = "worker-serve-v1";

/// The schema stamp of the one-shot execution result document.
pub const EXECUTION_SCHEMA: &str = "worker-execution-v1";

/// Enrolls one worker from the replay path: reads the
/// `worker-enrollment-record-v1` record the nightly probe posts and
/// restarts the agent from it without re-walking the trees
/// ([`WorkerAgent::from_fingerprints`]).
///
/// The parse is fail-closed: the schema stamp must match, the property
/// names must be exactly the two advertisement wire constants, the
/// toolchain fingerprint is required (one occurrence, non-empty), the
/// SDK fingerprint is optional (one occurrence).
///
/// # Errors
///
/// [`RemoteError::WorkerProbe`] (`HBR-1917`) when the record cannot be
/// read or does not decode into the trusted vocabulary — an agent with
/// no trustworthy fingerprints never enrolls.
pub fn enroll_from_record(path: &Path) -> RemoteResult<WorkerAgent> {
    let bytes = std::fs::read(path).map_err(|error| RemoteError::WorkerProbe {
        detail: format!("the enrollment record cannot be read: {error}"),
    })?;
    let record: Value =
        serde_json::from_slice(&bytes).map_err(|error| RemoteError::WorkerProbe {
            detail: format!("the enrollment record does not decode: {error}"),
        })?;
    if record.get("schema").and_then(Value::as_str) != Some(ENROLLMENT_RECORD_SCHEMA) {
        return Err(RemoteError::WorkerProbe {
            detail: format!("the enrollment record's schema is not {ENROLLMENT_RECORD_SCHEMA}"),
        });
    }
    let properties = record
        .get("properties")
        .and_then(Value::as_array)
        .ok_or_else(|| RemoteError::WorkerProbe {
            detail: "the enrollment record carries no properties list".to_owned(),
        })?;
    let mut toolchain: Option<String> = None;
    let mut sdk: Option<String> = None;
    for property in properties {
        let name = property.get("name").and_then(Value::as_str);
        let value = property.get("value").and_then(Value::as_str);
        let (Some(name), Some(value)) = (name, value) else {
            return Err(RemoteError::WorkerProbe {
                detail: "an enrollment property is missing its name or value".to_owned(),
            });
        };
        match name {
            PROPERTY_TOOLCHAIN_FINGERPRINT => {
                if toolchain.replace(value.to_owned()).is_some() {
                    return Err(RemoteError::WorkerProbe {
                        detail: format!("the enrollment record names {name} twice"),
                    });
                }
            }
            PROPERTY_SDK_FINGERPRINT => {
                if sdk.replace(value.to_owned()).is_some() {
                    return Err(RemoteError::WorkerProbe {
                        detail: format!("the enrollment record names {name} twice"),
                    });
                }
            }
            other => {
                return Err(RemoteError::WorkerProbe {
                    detail: format!(
                        "the enrollment record names {other:?}, which is not an \
                         advertised fingerprint property"
                    ),
                });
            }
        }
    }
    let toolchain = toolchain.ok_or_else(|| RemoteError::WorkerProbe {
        detail: "the enrollment record carries no toolchain fingerprint".to_owned(),
    })?;
    if toolchain.is_empty() {
        return Err(RemoteError::WorkerProbe {
            detail: "the enrollment record's toolchain fingerprint is empty".to_owned(),
        });
    }
    Ok(WorkerAgent::from_fingerprints(
        hbr_toolchain::Fingerprints {
            toolchain,
            sdk: sdk.filter(|value| !value.is_empty()),
        },
    ))
}

/// The serve mode's startup document: the schema stamp, the enrollment
/// source (the record path the agent restarted from), the sorted
/// advertisement (the agent's own [`WorkerAgent::advertises`]), the CAS
/// lane address the worker fronts, the pool root its sandboxes ride and
/// — when the serve mode bound its REAPI endpoint (HM-129 slice i) —
/// the `listen` address the `Execution` service answers on.
#[must_use]
pub fn startup_document(
    agent: &WorkerAgent,
    enrollment: &Path,
    cas: &std::net::SocketAddr,
    pool_root: &Path,
    listen: Option<std::net::SocketAddr>,
) -> Value {
    let mut document = serde_json::json!({
        "schema": STARTUP_SCHEMA,
        "enrollment": enrollment.display().to_string(),
        "properties": agent
            .advertises()
            .into_iter()
            .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
            .collect::<Vec<_>>(),
        "cas": cas.to_string(),
        "pool_root": pool_root.display().to_string(),
    });
    if let Some(listen) = listen
        && let Some(object) = document.as_object_mut()
    {
        let _ = object.insert(String::from("listen"), Value::String(listen.to_string()));
    }
    document
}

/// Writes the startup document to `path` atomically: the sibling
/// temporary document lands first and the rename makes it visible
/// whole, so the pool never reads a half-written advertisement. The
/// temporary file is removed on every failure; an unwritable path is
/// the typed `HBR-1919` refusal.
///
/// # Errors
///
/// [`RemoteError::WorkerSandbox`] (`HBR-1919`) when the temporary
/// document cannot be written or the rename cannot install it.
pub fn write_readiness(path: &Path, document: &Value) -> RemoteResult<()> {
    let bytes =
        serde_json::to_vec_pretty(document).map_err(|error| RemoteError::WorkerSandbox {
            detail: format!("the readiness document does not serialize: {error}"),
        })?;
    let temporary = readiness_temp_path(path);
    std::fs::write(&temporary, &bytes).map_err(|error| RemoteError::WorkerSandbox {
        detail: format!(
            "the readiness file {} cannot be written: {error}",
            path.display()
        ),
    })?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        RemoteError::WorkerSandbox {
            detail: format!(
                "the readiness file {} cannot be installed: {error}",
                path.display()
            ),
        }
    })
}

/// The sibling temporary path the atomic readiness write lands before
/// the rename (pure, so the shape is T1-tested).
fn readiness_temp_path(path: &Path) -> PathBuf {
    path.with_extension("tmp")
}

/// The one-shot execution's result document: the schema stamp, the
/// action digest the worker queued on, the action's exit code (the REAPI
/// contract: a nonzero command exit is a result, not a refusal), the
/// declared output files and the declared output directories with their
/// CAS digests.
#[must_use]
pub fn execution_document(
    digest: &crate::digest::RemoteDigest,
    result: &crate::reapi::build::bazel::remote::execution::v2::ActionResult,
) -> Value {
    serde_json::json!({
        "schema": EXECUTION_SCHEMA,
        "action": { "hash": digest.hash, "size": digest.size },
        "exit_code": result.exit_code,
        "output_files": result
            .output_files
            .iter()
            .map(|file| {
                serde_json::json!({
                    "path": file.path,
                    "hash": file.digest.as_ref().map(|d| d.hash.clone()),
                    "size": file.digest.as_ref().map(|d| d.size_bytes),
                })
            })
            .collect::<Vec<_>>(),
        "output_directories": result
            .output_directories
            .iter()
            .map(|directory| {
                serde_json::json!({
                    "path": directory.path,
                    "hash": directory.tree_digest.as_ref().map(|d| d.hash.clone()),
                    "size": directory.tree_digest.as_ref().map(|d| d.size_bytes),
                })
            })
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T1: the readiness write is atomic — the document appears whole,
    /// an overwrite replaces it, no temporary sibling survives, and an
    /// unwritable path (a directory, a missing parent) refuses typed.
    #[test]
    fn the_readiness_write_is_atomic_and_fails_closed() {
        let dir = tempfile::tempdir().expect("tempdir created");
        let readiness = dir.path().join("worker-1-readiness.json");
        let first = serde_json::json!({ "schema": STARTUP_SCHEMA, "round": 1 });
        write_readiness(&readiness, &first).expect("the readiness document writes");
        let parsed: Value =
            serde_json::from_slice(&std::fs::read(&readiness).expect("readiness reads"))
                .expect("the document is one JSON object");
        assert_eq!(parsed, first);
        let temporary = readiness_temp_path(&readiness);
        assert!(
            !temporary.exists(),
            "no temporary document survives the atomic rename"
        );
        assert_eq!(
            std::fs::read_dir(dir.path())
                .expect("tempdir readable")
                .count(),
            1,
            "the directory holds exactly the readiness document"
        );

        let second = serde_json::json!({ "schema": STARTUP_SCHEMA, "round": 2 });
        write_readiness(&readiness, &second).expect("the readiness document is replaced");
        let parsed: Value =
            serde_json::from_slice(&std::fs::read(&readiness).expect("readiness reads"))
                .expect("the document is one JSON object");
        assert_eq!(parsed, second);

        let blocking = dir.path().join("occupied");
        std::fs::create_dir(&blocking).expect("blocking dir created");
        let error = write_readiness(&blocking, &first).expect_err("a directory refuses");
        assert_eq!(
            error.diagnostic().code().raw(),
            1919,
            "the refusal is the typed sandbox diagnostic: {error}"
        );
        assert!(
            !readiness_temp_path(&blocking).exists(),
            "the failed install removes its temporary document"
        );

        let missing_parent = dir.path().join("absent").join("readiness.json");
        let error = write_readiness(&missing_parent, &first).expect_err("a missing parent refuses");
        assert_eq!(
            error.diagnostic().code().raw(),
            1919,
            "the refusal is the typed sandbox diagnostic: {error}"
        );
    }
}
