//! HM-129 pin suite, slice i (the worker serves REAPI Execution): the
//! row's Scope names the program ("hobereau-worker implementing the
//! REAPI worker side with ephemeral sandboxed working directories and a
//! clean env; advertises toolchain and SDK fingerprints"). Slices a-h
//! landed the seams, the binary and the pool; the serve mode advertised
//! readiness and parked. This slice lands the SERVED half: the worker
//! binds a real gRPC endpoint and speaks the REAPI `Capabilities`,
//! `Execution/Execute` and `Execution/WaitExecution` verbs, so the REAL
//! HM-99 client ([`hbr_remote::exec::RemoteExecutor`]) executes actions
//! against a REAL `hobereau-worker` over the real wire.
//!
//! Every pin spawns the REAL binary through the workspace's sanctioned
//! `hbr_exec::spawn_streaming` seam and fronts the REAL CAS lane
//! ([`hbr_remote::mock_reapi::MockReapiServer`], a real tonic server —
//! the HM-98/99/129 T2 convention).

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use hbr_remote::action::ActionSpec;
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::{DigestFunction, RemoteDigest};
use hbr_remote::error::RemoteError;
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT, RemoteExecutor};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::merkle::MerkleTree;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;

/// The HM-129 Scope line, quoted verbatim from `milestones/HM-129.md`:
/// "hobereau-worker implementing the REAPI worker side with ephemeral
/// sandboxed working directories and a clean env; advertises toolchain
/// and SDK fingerprints."
const SCOPE_LINE: &str = "hobereau-worker implementing the REAPI worker \
side with ephemeral sandboxed working directories and a clean env; \
advertises toolchain and SDK fingerprints.";

/// HM-129 A1, quoted verbatim from `milestones/HM-129.md`:
/// "The worker agent advertises toolchain and SDK fingerprints as
/// platform properties and rejects actions requiring a different
/// fingerprint."
const PIN_A1: &str = "The worker agent advertises toolchain and SDK \
fingerprints as platform properties and rejects actions requiring a \
different fingerprint.";

/// HM-129 A2, quoted verbatim from `milestones/HM-129.md`:
/// "Executions run in an ephemeral sandboxed working directory with a
/// clean environment and are cleaned up afterwards (leak test)."
const PIN_A2: &str = "Executions run in an ephemeral sandboxed working \
directory with a clean environment and are cleaned up afterwards (leak \
test).";

/// The enrolled digests the record carries (the replay path).
const TOOLCHAIN_DIGEST: &str = "slice-i-toolchain-digest";
const SDK_DIGEST: &str = "slice-i-sdk-digest";

/// A per-test scratch dir (the record, the readiness file and the pool
/// root ride it).
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("hbr-remote-slice-i-{tag}-"))
            .tempdir()
            .expect("scratch dir created");
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    fn pool_root(&self) -> PathBuf {
        let root = self.path().join("pool");
        fs::create_dir_all(&root).expect("pool root created");
        root
    }

    fn enrollment_record(&self, toolchain: &str, sdk: Option<&str>) -> PathBuf {
        let mut properties = vec![serde_json::json!({
            "name": PROPERTY_TOOLCHAIN_FINGERPRINT,
            "value": toolchain,
        })];
        if let Some(sdk) = sdk {
            properties.push(serde_json::json!({
                "name": PROPERTY_SDK_FINGERPRINT,
                "value": sdk,
            }));
        }
        let record = serde_json::json!({
            "schema": "worker-enrollment-record-v1",
            "properties": properties,
        });
        let path = self.path().join("enrollment.json");
        fs::write(
            &path,
            serde_json::to_vec_pretty(&record).expect("the record serializes"),
        )
        .expect("the record is written");
        path
    }
}

/// The worker binary's path (`CARGO_BIN_EXE_hobereau-worker`).
fn worker_bin() -> String {
    std::env::var("CARGO_BIN_EXE_hobereau-worker")
        .expect("the hobereau-worker binary target is built")
}

/// Uploads the action vocabulary through the REAL CAS lane and returns
/// the action digest the client executes.
fn uploaded_action(
    backend: &GrpcCasBackend,
    inputs: &BTreeMap<String, Vec<u8>>,
    spec: &ActionSpec,
) -> RemoteDigest {
    let function = backend.digest_function();
    let tree = MerkleTree::build(inputs, function);
    let full = ActionSpec {
        input_tree_hex: tree.root_digest.hash.clone(),
        input_tree_size: tree.root_digest.size_bytes,
        ..spec.clone()
    };
    let command_bytes = full.command_bytes();
    let command_id = RemoteDigest::of(function, &command_bytes);
    let action_bytes = full.action_bytes();
    let action_id = RemoteDigest::of(function, &action_bytes);
    let mut blobs = tree.blobs.clone();
    blobs.push((
        reapi::Digest {
            hash: command_id.hash.clone(),
            size_bytes: i64::try_from(command_id.size).expect("size fits"),
        },
        command_bytes,
    ));
    blobs.push((
        reapi::Digest {
            hash: action_id.hash.clone(),
            size_bytes: i64::try_from(action_id.size).expect("size fits"),
        },
        action_bytes,
    ));
    backend
        .upload_missing(&blobs)
        .expect("the action vocabulary uploads through the real lane");
    action_id
}

/// A spawned serve-mode worker: the live child (killed by its process
/// group on drop-free explicit teardown), the readiness path and the
/// bound gRPC address the startup document reported.
struct ServingWorker {
    child: hbr_exec::StreamingChild,
    readiness: PathBuf,
    listen: SocketAddr,
}

impl ServingWorker {
    /// Spawns the REAL `hobereau-worker` in serve mode and waits
    /// (bounded poll — a retry bound, never a wall-clock measurement)
    /// for its readiness document to carry the bound `listen` address.
    fn start(scratch: &Scratch, cas: SocketAddr, record: &Path, pool_root: &Path) -> Self {
        let readiness = scratch.path().join("readiness.json");
        let driver = hbr_exec::RealDriver::new();
        let request = hbr_exec::ToolRequest {
            argv: vec![
                worker_bin(),
                String::from("--enrollment"),
                record.display().to_string(),
                String::from("--cas"),
                cas.to_string(),
                String::from("--pool-root"),
                pool_root.display().to_string(),
                String::from("--readiness"),
                readiness.display().to_string(),
            ],
            env: BTreeMap::from([(
                String::from("PATH"),
                std::env::var("PATH").unwrap_or_default(),
            )]),
            cwd: scratch.path(),
            stdin: None,
            timeout: None,
            limits: hbr_exec::Limits::default(),
            tag: String::from("hobereau-worker-slice-i"),
        };
        let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");
        // The readiness document appears with the startup document (the
        // worker writes it after binding its listener).
        let mut listener = None;
        for _ in 0..400 {
            if readiness.exists()
                && let Ok(bytes) = fs::read(&readiness)
                && let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes)
                && let Some(raw) = doc.get("listen").and_then(serde_json::Value::as_str)
                && let Ok(addr) = raw.parse::<SocketAddr>()
            {
                listener = Some(addr);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let Some(listen) = listener else {
            let _ = hbr_exec::kill_process_group(child.pid());
            let response = child.wait().ok();
            let stderr = response
                .map(|response| String::from_utf8_lossy(&response.stderr).to_string())
                .unwrap_or_default();
            panic!("the worker did not report a listen address: {stderr}");
        };
        Self {
            child,
            readiness,
            listen,
        }
    }

    /// Kills the serve process group and reaps it (the HM-56
    /// discipline), then checks the readiness document was the worker's.
    fn stop(self) {
        assert!(
            self.readiness.exists(),
            "the readiness document was written before the stop"
        );
        hbr_exec::kill_process_group(self.child.pid()).expect("the worker is killed");
        let _ = self.child.wait();
    }
}

/// How many sandbox entries the pool root still holds (the leak test's
/// assertion helper).
fn root_is_empty(root: &Path) -> usize {
    fs::read_dir(root).expect("pool root readable").count()
}

/// HM-129 Scope line, quoted verbatim:
///
/// > "hobereau-worker implementing the REAPI worker side with ephemeral
/// > sandboxed working directories and a clean env; advertises
/// > toolchain and SDK fingerprints."
///
/// The SERVED worker end to end: the REAL `hobereau-worker` serve
/// process binds a gRPC endpoint (reported in its `worker-serve-v1`
/// readiness document), negotiates its digest function through the real
/// `Capabilities` verb, and executes an accepted action through the
/// REAL HM-99 client (`RemoteExecutor::execute`): the `ActionResult`
/// carries exit 0 and the action's stdout, the declared output fetches
/// back from the CAS by its digest, `WaitExecution` re-attaches to the
/// completed operation, and the pool root is EMPTY afterwards (A2's
/// leak contract — the served execution still runs in an ephemeral
/// sandbox).
#[test]
fn scope_worker_serves_reapi_execution_end_to_end() {
    println!("pin: {SCOPE_LINE}");
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("serve-exec");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let mut inputs = BTreeMap::new();
    let _ = inputs.insert(String::from("input.txt"), b"hello served farm\n".to_vec());
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("cat input.txt; printf 'result-bytes' > out.txt"),
        ],
        output_paths: vec![String::from("out.txt")],
        platform: vec![
            (
                PROPERTY_SDK_FINGERPRINT.to_owned(),
                String::from(SDK_DIGEST),
            ),
            (
                PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
                String::from(TOOLCHAIN_DIGEST),
            ),
        ],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &inputs, &spec);

    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");
    assert_eq!(
        executor.digest_function(),
        backend.digest_function(),
        "the served worker advertises the CAS lane's digest function"
    );

    let outcome = executor
        .execute(&digest)
        .expect("the served worker executes the action");
    assert_eq!(outcome.result.exit_code, 0, "the command succeeded");
    assert!(
        String::from_utf8_lossy(&outcome.result.stdout_raw).contains("hello served farm"),
        "the action's stdout rides the result: {:?}",
        String::from_utf8_lossy(&outcome.result.stdout_raw)
    );
    assert!(
        outcome.updates >= 1,
        "the queued update streamed before the completion: {}",
        outcome.updates
    );
    assert!(!outcome.cached, "the worker executed, it did not cache-hit");
    let output = outcome
        .result
        .output_files
        .first()
        .expect("the declared output rides the result");
    assert_eq!(output.path, "out.txt");
    let output_digest = output.digest.as_ref().expect("the output carries a digest");
    let bytes = backend
        .fetch(
            &output_digest.hash,
            u64::try_from(output_digest.size_bytes).expect("size fits"),
        )
        .expect("the output fetches")
        .expect("the worker uploaded the output");
    assert_eq!(bytes, b"result-bytes", "the output carries its bytes");

    // WaitExecution re-attaches to the completed operation by name.
    let reattached = executor
        .wait_execution(&format!("operations/{}", digest.hash))
        .expect("the completed operation is re-attachable");
    assert_eq!(
        reattached.result.exit_code, 0,
        "WaitExecution answers the completed operation"
    );

    worker.stop();
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the served execution cleaned its ephemeral sandbox (the leak test)"
    );
}

/// HM-129 A1, quoted verbatim:
///
/// > "The worker agent advertises toolchain and SDK fingerprints as
/// > platform properties and rejects actions requiring a different
/// > fingerprint."
///
/// The SERVED half of the rejection clause: an action whose required
/// toolchain fingerprint disagrees with the enrolled worker completes
/// with the REAPI `FAILED_PRECONDITION` status — the HM-99 client types
/// it as `WorkerUnavailable` (`HBR-1915`), the worker-side `HBR-1916`
/// refusal — and nothing executed (the output the command would have
/// written is absent from the CAS); the pool root stays empty.
#[test]
fn a1_worker_server_refuses_a_fingerprint_mismatch_over_the_wire() {
    println!("pin: {PIN_A1}");
    let scratch = Scratch::new("serve-mismatch");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("printf 'never-writes' > out.txt"),
        ],
        output_paths: vec![String::from("out.txt")],
        platform: vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from("moved-toolchain-digest"),
        )],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &BTreeMap::new(), &spec);

    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");
    let error = executor
        .execute(&digest)
        .expect_err("the mismatching action is refused");
    assert!(
        matches!(error, RemoteError::WorkerUnavailable { .. }),
        "the refusal is the typed worker-unavailable verdict: {error:?}"
    );
    assert_eq!(
        error.diagnostic().code().raw(),
        1915,
        "the client-side refusal carries HBR-1915: {error}"
    );
    let marker = RemoteDigest::of(backend.digest_function(), b"never-writes");
    assert!(
        !backend
            .contains(&marker.hash, marker.size)
            .expect("the CAS answers the lookup"),
        "nothing executed after the fingerprint refusal"
    );

    worker.stop();
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the refusal left no sandbox behind"
    );
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The served edge fails CLOSED: an action whose vocabulary is absent
/// from the CAS completes with an error status (the client types it
/// `ExecFailed`, never a phantom success), an unknown operation name
/// refuses on `WaitExecution`, and the pool root holds nothing — the
/// served execution never half-runs and never leaks a sandbox.
#[test]
fn the_served_worker_fails_closed_on_an_unknown_action_and_operation() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("serve-fail-closed");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");

    let missing = RemoteDigest {
        hash: String::from("64-hex-absent-action-digest"),
        size: 1,
    };
    let error = executor
        .execute(&missing)
        .expect_err("an absent action never executes");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "the absent vocabulary completes with an error status: {error:?}"
    );
    assert_eq!(
        error.diagnostic().code().raw(),
        1913,
        "the client-side failure carries HBR-1913: {error}"
    );

    let error = executor
        .wait_execution("operations/unknown-operation")
        .expect_err("an unknown operation refuses");
    assert!(
        matches!(
            error,
            RemoteError::ResponseInvalid { .. } | RemoteError::BackendUnreachable { .. }
        ),
        "the unknown operation is a typed refusal: {error:?}"
    );

    worker.stop();
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "no sandbox survives a failed action"
    );
}

/// The served worker's digest-function advertisement is the CAS lane's
/// own: the `Capabilities` response advertises exactly the negotiated
/// function (BLAKE3 when the lane negotiates it) for both the cache and
/// the execution capability shapes — one vocabulary by construction.
#[test]
fn the_served_worker_advertises_the_lane_digest_function() {
    println!("pin: {SCOPE_LINE}");
    let scratch = Scratch::new("capabilities");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, None);
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");
    assert_eq!(
        executor.digest_function(),
        backend.digest_function(),
        "the served capability matches the lane the worker fronts"
    );
    assert!(
        matches!(
            backend.digest_function(),
            DigestFunction::Blake3 | DigestFunction::Sha256
        ),
        "the negotiated function is in hobereau's closed set"
    );
    worker.stop();
    assert_eq!(root_is_empty(&pool_root), 0, "no sandbox survives");
}
