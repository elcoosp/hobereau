//! HM-129 pin suite, slice j (the worker serves the REAPI `ActionCache` and
//! its Execute honors the cache): the row's Scope names the program
//! ("hobereau-worker implementing the REAPI worker side with ephemeral
//! sandboxed working directories and a clean env; advertises toolchain
//! and SDK fingerprints"). Slice i landed the served Execution verbs;
//! the endpoint's `Capabilities` advertises cache capabilities, yet no
//! `ActionCache` service answered and `Execute` ignored the cache. This
//! slice closes the REAPI server half: the worker serves
//! `ActionCache/GetActionResult` and `ActionCache/UpdateActionResult`
//! over its real CAS lane, and `Execution/Execute` consults the cache
//! first (an honest cache hit returns `cached_result: true` without
//! creating a sandbox) and writes the successful result back.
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
use std::sync::Arc;

use hbr_remote::action::ActionSpec;
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::{DigestFunction, RemoteDigest};
use hbr_remote::error::{RemoteError, RemoteResult};
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT, RemoteExecutor};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::merkle::MerkleTree;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::sandbox::WorkerSandbox;
use hbr_remote::worker::WorkerAgent;
use hbr_remote::worker_server::WorkerServer;

/// The HM-129 Scope line, quoted verbatim from `milestones/HM-129.md`:
/// "hobereau-worker implementing the REAPI worker side with ephemeral
/// sandboxed working directories and a clean env; advertises toolchain
/// and SDK fingerprints."
const SCOPE_LINE: &str = "hobereau-worker implementing the REAPI worker \
side with ephemeral sandboxed working directories and a clean env; \
advertises toolchain and SDK fingerprints.";

/// HM-129 A2, quoted verbatim from `milestones/HM-129.md`:
/// "Executions run in an ephemeral sandboxed working directory with a
/// clean environment and are cleaned up afterwards (leak test)."
const PIN_A2: &str = "Executions run in an ephemeral sandboxed working \
directory with a clean environment and are cleaned up afterwards (leak \
test).";

/// The enrolled digests the record carries (the replay path).
const TOOLCHAIN_DIGEST: &str = "slice-j-toolchain-digest";
const SDK_DIGEST: &str = "slice-j-sdk-digest";

/// A per-test scratch dir (the record, the readiness file and the pool
/// root ride it).
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("hbr-remote-slice-j-{tag}-"))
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

/// A spawned serve-mode worker: the live child, the readiness path and
/// the bound gRPC address the startup document reported.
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
            tag: String::from("hobereau-worker-slice-j"),
        };
        let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");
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

/// The action spec whose command appends one `x` to the witness file
/// OUTSIDE the sandbox and writes the declared output: the witness is
/// the proof that a cache hit never re-executed the command.
fn witness_spec(platform: Vec<(String, String)>, witness: &Path) -> ActionSpec {
    ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            format!(
                "printf x >> '{}'; printf 'result-bytes' > out.txt",
                witness.display()
            ),
        ],
        output_paths: vec![String::from("out.txt")],
        platform,
        ..ActionSpec::default()
    }
}

/// The enrolled platform property list every accepted action carries.
fn enrolled_platform() -> Vec<(String, String)> {
    vec![
        (
            PROPERTY_SDK_FINGERPRINT.to_owned(),
            String::from(SDK_DIGEST),
        ),
        (
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from(TOOLCHAIN_DIGEST),
        ),
    ]
}

/// HM-129 Scope line, quoted verbatim:
///
/// > "hobereau-worker implementing the REAPI worker side with ephemeral
/// > sandboxed working directories and a clean env; advertises
/// > toolchain and SDK fingerprints."
///
/// The worker serves the REAPI `ActionCache` over its real CAS lane and
/// `Execution/Execute` honors it: the first execution runs the command
/// (`cached_result: false`, the witness appended), writes the result
/// back to the lane's `ActionCache`, and the second execution returns
/// the stored result (`cached_result: true`) WITHOUT re-running the
/// command — the witness holds one byte, the declared output still
/// fetches from the CAS, and the served `ActionCache/GetActionResult`
/// verb reports the stored result. The sandbox root stays empty
/// afterwards (A2's leak contract: a cache hit creates no sandbox).
#[test]
fn scope_worker_serves_action_cache_and_execute_hits_it() {
    println!("pin: {SCOPE_LINE}");
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("cache-hit");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let witness = scratch.path().join("witness.txt");

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let digest = uploaded_action(
        &backend,
        &BTreeMap::new(),
        &witness_spec(enrolled_platform(), &witness),
    );

    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");

    let first = executor
        .execute(&digest)
        .expect("the served worker executes the action");
    assert_eq!(first.result.exit_code, 0, "the command succeeded");
    assert!(!first.cached, "the first execution is a real run");
    assert_eq!(
        fs::read(&witness).expect("the witness is written"),
        b"x",
        "the command ran exactly once"
    );

    let second = executor
        .execute(&digest)
        .expect("the served worker answers from the action cache");
    assert_eq!(
        second.result.exit_code, 0,
        "the cached result carries the exit"
    );
    assert!(
        second.cached,
        "the second execution is an honest cache hit (cached_result: true)"
    );
    assert_eq!(
        fs::read(&witness).expect("the witness is readable"),
        b"x",
        "the cache hit did NOT re-run the command"
    );
    let output = second
        .result
        .output_files
        .first()
        .expect("the cached result carries the declared output");
    assert_eq!(output.path, "out.txt");
    let output_digest = output.digest.as_ref().expect("the output carries a digest");
    let bytes = backend
        .fetch(
            &output_digest.hash,
            u64::try_from(output_digest.size_bytes).expect("size fits"),
        )
        .expect("the output fetches")
        .expect("the worker uploaded the output");
    assert_eq!(bytes, b"result-bytes", "the cached output bytes are intact");

    // The served ActionCache verb answers the same stored result over
    // the worker's own endpoint.
    let served_cache =
        GrpcCasBackend::connect(worker.listen, "").expect("the worker negotiates the cache lane");
    let stored = served_cache
        .get_action_result(&digest)
        .expect("the served GetActionResult answers")
        .expect("the worker stored the executed result in the lane's ActionCache");
    assert_eq!(
        stored.exit_code, 0,
        "the stored result carries the exit code"
    );

    worker.stop();
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the served executions (and the cache hit) leaked no sandbox"
    );
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The served `ActionCache` verbs round-trip through the worker's own
/// endpoint: `UpdateActionResult` stores a result in the lane's
/// `ActionCache` and `GetActionResult` returns it; a digest the cache
/// does not hold is the REAPI miss (`NOT_FOUND`, the client's honest
/// `None`), never a guessed result. The sandbox root stays empty — the
/// cache verbs create no sandbox.
#[test]
fn the_served_action_cache_verbs_round_trip_and_fail_closed() {
    println!("pin: {SCOPE_LINE}");
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("cache-verbs");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let cache =
        GrpcCasBackend::connect(worker.listen, "").expect("the worker negotiates the cache lane");

    let key = RemoteDigest {
        hash: String::from("slice-j-action-key"),
        size: 3,
    };
    assert!(
        cache
            .get_action_result(&key)
            .expect("a miss is not an error")
            .is_none(),
        "an unknown action digest is the honest REAPI miss"
    );

    let result = reapi::ActionResult {
        exit_code: 7,
        stdout_raw: b"cached-bytes".to_vec(),
        ..reapi::ActionResult::default()
    };
    cache
        .update_action_result(&key, &result)
        .expect("the served UpdateActionResult stores the result");
    let stored = cache
        .get_action_result(&key)
        .expect("the served GetActionResult answers")
        .expect("the stored result is returned");
    assert_eq!(stored.exit_code, 7, "the stored exit code round-trips");
    assert_eq!(
        stored.stdout_raw, b"cached-bytes",
        "the stored stdout round-trips"
    );

    worker.stop();
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the served cache verbs leaked no sandbox"
    );
}

/// HM-129 Scope line, quoted verbatim:
///
/// > "hobereau-worker implementing the REAPI worker side with ephemeral
/// > sandboxed working directories and a clean env; advertises
/// > toolchain and SDK fingerprints."
///
/// The wire `skip_cache_lookup` field is honored: a client that asks to
/// skip the lookup re-executes the action even when the worker's
/// `ActionCache` holds a result (`cached_result: false`, the witness
/// grows), and the fresh result is written back.
#[test]
fn the_served_execute_honors_skip_cache_lookup() {
    println!("pin: {SCOPE_LINE}");
    let scratch = Scratch::new("skip-cache");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let witness = scratch.path().join("witness.txt");

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let digest = uploaded_action(
        &backend,
        &BTreeMap::new(),
        &witness_spec(enrolled_platform(), &witness),
    );

    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");
    let first = executor.execute(&digest).expect("the first run executes");
    assert!(!first.cached);
    assert_eq!(fs::read(&witness).expect("witness written"), b"x");

    let skipped = executor
        .execute_skipping_cache(&digest)
        .expect("the skip-cache execution runs");
    assert_eq!(skipped.result.exit_code, 0);
    assert!(
        !skipped.cached,
        "skip_cache_lookup forces a fresh execution"
    );
    assert_eq!(
        fs::read(&witness).expect("witness readable"),
        b"xx",
        "the command re-ran despite the stored result"
    );

    worker.stop();
    assert_eq!(root_is_empty(&pool_root), 0, "no sandbox survives");
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// A failed execution is never cached: an action whose declared output
/// is missing refuses typed (`HBR-1913`) both times, nothing is written
/// to the `ActionCache`, and the sandbox root stays empty — a refusal
/// is not a result.
#[test]
fn a_failed_execution_is_never_cached() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("refusal-not-cached");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("printf 'declared output never created' > /dev/null"),
        ],
        output_paths: vec![String::from("missing.txt")],
        platform: enrolled_platform(),
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &BTreeMap::new(), &spec);

    let worker = ServingWorker::start(&scratch, server.addr(), &record, &pool_root);
    let executor = RemoteExecutor::connect(worker.listen, "").expect("the worker negotiates");
    for attempt in 1..=2 {
        let error = executor
            .execute(&digest)
            .expect_err("the missing output refuses every time");
        assert!(
            matches!(error, RemoteError::ExecFailed { .. }),
            "attempt {attempt}: the refusal is the typed execution failure: {error:?}"
        );
        assert_eq!(
            error.diagnostic().code().raw(),
            1913,
            "attempt {attempt}: the client-side failure carries HBR-1913: {error}"
        );
    }
    assert!(
        backend
            .get_action_result(&digest)
            .expect("the lane answers the lookup")
            .is_none(),
        "a refusal is never stored in the ActionCache"
    );

    worker.stop();
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "no sandbox survives a refusal"
    );
}

/// A CAS lane that cannot answer the action-cache lookup: the worker
/// fails CLOSED — the execution completes with an error status (`HBR-1913`
/// on the client), no sandbox is created and nothing executes. A broken
/// cache contract is never silently treated as a miss that runs the
/// action anyway.
#[test]
fn a_cache_lane_failure_fails_closed() {
    let scratch = Scratch::new("cache-lane-down");
    let pool_root = scratch.pool_root();
    let agent = WorkerAgent::from_fingerprints(hbr_toolchain::Fingerprints {
        toolchain: TOOLCHAIN_DIGEST.to_owned(),
        sdk: Some(SDK_DIGEST.to_owned()),
    });
    let sandbox = Arc::new(WorkerSandbox::new(
        agent,
        Arc::new(UnreachableCacheBackend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    ));
    let server = WorkerServer::spawn("127.0.0.1:0".parse().expect("loopback address"), sandbox)
        .expect("the worker server binds");
    let executor = RemoteExecutor::connect(server.addr(), "").expect("the client negotiates");
    let digest = RemoteDigest {
        hash: String::from("64-hex-unreachable-cache"),
        size: 1,
    };
    let error = executor
        .execute(&digest)
        .expect_err("the unreachable cache fails closed");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "the cache-lane failure completes as the typed execution failure: {error:?}"
    );
    assert_eq!(
        error.diagnostic().code().raw(),
        1913,
        "the client-side failure carries HBR-1913: {error}"
    );
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the fail-closed lookup never created a sandbox"
    );
}

/// The CAS lane whose action-cache lookup fails (`BackendUnreachable`):
/// the pin proves the worker propagates the failure instead of treating
/// it as a miss.
struct UnreachableCacheBackend;

impl BlobBackend for UnreachableCacheBackend {
    fn digest_function(&self) -> DigestFunction {
        DigestFunction::Blake3
    }

    fn fetch(&self, _hash_hex: &str, _size: u64) -> RemoteResult<Option<Vec<u8>>> {
        Err(RemoteError::BackendUnreachable {
            detail: String::from("the CAS lane is unreachable"),
        })
    }

    fn contains(&self, _hash_hex: &str, _size: u64) -> RemoteResult<bool> {
        Err(RemoteError::BackendUnreachable {
            detail: String::from("the CAS lane is unreachable"),
        })
    }

    fn put(&self, _hash_hex: &str, _bytes: &[u8]) -> RemoteResult<()> {
        Err(RemoteError::BackendUnreachable {
            detail: String::from("the CAS lane is unreachable"),
        })
    }

    fn get_action_result(
        &self,
        _action_digest: &RemoteDigest,
    ) -> RemoteResult<Option<reapi::ActionResult>> {
        Err(RemoteError::BackendUnreachable {
            detail: String::from("the action-cache lane is unreachable"),
        })
    }
}
