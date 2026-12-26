//! HM-129 pin suite, slice g (worker edge hardening): the sandbox and
//! pool boundaries fail closed against hostile input. An untrusted input
//! tree may not name a file or directory outside the sandbox, a declared
//! output that resolves through a symlink may not leak host bytes into
//! the CAS, and the pool may never read a stale readiness document left
//! behind by an earlier manager (the serial restarts at 1 with every
//! manager). The worker's readiness document is written atomically so
//! the pool can never observe a partial document, and an unwritable
//! readiness path refuses typed.
//!
//! The T2 pins ride the REAL `GrpcCasBackend` over the REAL
//! `MockReapiServer` transport and the REAL `hobereau-worker` binary
//! through the sanctioned `hbr_exec::spawn_streaming` seam (the
//! HM-98/99/129 convention).

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_remote::autoscaler::{QueueDepth, Scale, ScalePolicy};
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::RemoteDigest;
use hbr_remote::error::RemoteError;
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::pool::{PoolManager, PoolSpec};
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::sandbox::WorkerSandbox;
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;
use prost::Message as _;

/// HM-129 A2, quoted verbatim from `milestones/HM-129.md`:
/// "Executions run in an ephemeral sandboxed working directory with a
/// clean environment and are cleaned up afterwards (leak test)."
const PIN_A2: &str = "Executions run in an ephemeral sandboxed working \
directory with a clean environment and are cleaned up afterwards (leak \
test).";

/// HM-129's Scope line, quoted verbatim from `milestones/HM-129.md`:
/// "Reference worker agent and pool management for macOS builds at
/// scale."
const SCOPE_POOL_MANAGEMENT: &str = "Reference worker agent and pool \
management for macOS builds at scale.";

/// The enrolled digests the pool's record carries.
const TOOLCHAIN_DIGEST: &str = "slice-g-toolchain-digest";
const SDK_DIGEST: &str = "slice-g-sdk-digest";

/// A per-test scratch dir.
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("hbr-remote-slice-g-{tag}-"))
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

/// The enrolled agent (the replay path from the nightly probe's posted
/// digests).
fn enrolled_agent() -> WorkerAgent {
    WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: String::from("slice-g-toolchain-digest"),
        sdk: Some(String::from("slice-g-sdk-digest")),
    })
}

/// Uploads one blob through the REAL CAS lane and returns its wire
/// digest.
fn upload(backend: &GrpcCasBackend, bytes: &[u8]) -> reapi::Digest {
    let identity = RemoteDigest::of(backend.digest_function(), bytes);
    backend.put(&identity.hash, bytes).expect("blob uploads");
    reapi::Digest {
        hash: identity.hash,
        size_bytes: i64::try_from(identity.size).expect("size fits"),
    }
}

/// Hand-lowers a REAPI Action + Command around `root_digest` (bypassing
/// `ActionSpec` so the input root can carry a hostile Directory proto)
/// and uploads the vocabulary through the REAL CAS lane.
fn raw_action(
    backend: &GrpcCasBackend,
    root_digest: reapi::Digest,
    argv: &[&str],
    output_paths: &[&str],
) -> RemoteDigest {
    let command = reapi::Command {
        arguments: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        output_paths: output_paths.iter().map(|path| (*path).to_owned()).collect(),
        ..reapi::Command::default()
    };
    let command_digest = upload(backend, &command.encode_to_vec());
    let action = reapi::Action {
        command_digest: Some(command_digest),
        input_root_digest: Some(root_digest),
        ..reapi::Action::default()
    };
    let action_bytes = action.encode_to_vec();
    let action_id = RemoteDigest::of(backend.digest_function(), &action_bytes);
    backend
        .put(&action_id.hash, &action_bytes)
        .expect("action uploads");
    action_id
}

/// The root must be empty after the run (the leak test's assertion
/// helper).
fn root_is_empty(root: &Path) -> usize {
    fs::read_dir(root).expect("sandbox root readable").count()
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The hostile input tree: a Directory proto whose file or child
/// directory names escape the sandbox (`../escape.txt`, an absolute
/// path, `../escape-dir`) is refused typed (`HBR-1918`) BEFORE a single
/// byte is written — nothing lands outside the sandbox and the pool
/// root stays empty.
#[test]
fn a2_a_hostile_input_tree_name_is_refused_before_it_escapes() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("tree-escape");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );

    let payload = upload(&backend, b"hostile tree payload");
    let absolute_escape = scratch.path().join("absolute-escape.txt");
    let cases: Vec<(&str, reapi::Directory, PathBuf)> = vec![
        (
            "a parent-escaping file name",
            reapi::Directory {
                files: vec![reapi::FileNode {
                    name: String::from("../escape.txt"),
                    digest: Some(payload.clone()),
                    is_executable: false,
                    node_properties: None,
                }],
                ..reapi::Directory::default()
            },
            scratch.path().join("escape.txt"),
        ),
        (
            "an absolute file name",
            reapi::Directory {
                files: vec![reapi::FileNode {
                    name: absolute_escape.display().to_string(),
                    digest: Some(payload.clone()),
                    is_executable: false,
                    node_properties: None,
                }],
                ..reapi::Directory::default()
            },
            absolute_escape.clone(),
        ),
        (
            "a parent-escaping directory name",
            reapi::Directory {
                directories: vec![reapi::DirectoryNode {
                    name: String::from("../escape-dir"),
                    digest: Some(upload(
                        &backend,
                        &reapi::Directory::default().encode_to_vec(),
                    )),
                }],
                ..reapi::Directory::default()
            },
            scratch.path().join("escape-dir"),
        ),
    ];
    for (label, directory, escape_path) in cases {
        let _ = fs::remove_file(&escape_path);
        let _ = fs::remove_dir_all(&escape_path);
        let root_digest = upload(&backend, &directory.encode_to_vec());
        let digest = raw_action(&backend, root_digest, &["/bin/sh", "-c", "true"], &[]);
        let error = sandbox
            .run(&digest)
            .expect_err(&format!("the hostile input tree refuses: {label}"));
        assert!(
            matches!(error, RemoteError::WorkerSandboxEscape { .. }),
            "the tree escape is the typed sandbox-escape refusal ({label}): {error}"
        );
        assert_eq!(
            error.diagnostic().code().raw(),
            1918,
            "the tree escape rides HBR-1918 ({label}): {error}"
        );
        assert!(
            !escape_path.exists(),
            "nothing was written outside the sandbox ({label}): {}",
            escape_path.display()
        );
        assert_eq!(
            root_is_empty(&pool_root),
            0,
            "the refusal still cleans up ({label})"
        );
    }
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The output boundary: an action whose declared output is a symlink to
/// a host file never uploads the host bytes into the CAS — the run
/// refuses typed (`HBR-1918`), the host secret is absent from the CAS,
/// and the sandbox is removed.
#[test]
fn a2_a_symlink_output_never_leaks_host_bytes() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("symlink-output");
    let pool_root = scratch.pool_root();
    let host = scratch.path().join("host-secret.txt");
    let secret = b"host-secret-bytes-never-leave-the-host";
    fs::write(&host, secret).expect("host secret written");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );

    let empty_tree = upload(&backend, &reapi::Directory::default().encode_to_vec());
    let script = format!("ln -s {} out.txt", host.display());
    let digest = raw_action(
        &backend,
        empty_tree,
        &["/bin/sh", "-c", script.as_str()],
        &["out.txt"],
    );
    let error = sandbox
        .run(&digest)
        .expect_err("a symlinked output refuses instead of reading the host");
    assert!(
        matches!(error, RemoteError::WorkerSandboxEscape { .. }),
        "the symlink output is the typed sandbox-escape refusal: {error}"
    );
    assert_eq!(
        error.diagnostic().code().raw(),
        1918,
        "the symlink output rides HBR-1918: {error}"
    );
    let secret_digest = RemoteDigest::of(backend.digest_function(), secret);
    assert!(
        !matches!(
            backend.fetch(&secret_digest.hash, secret_digest.size),
            Ok(Some(_))
        ),
        "the host secret never reached the CAS"
    );

    // The same boundary through a symlinked directory: an output path
    // that traverses a symlink to a host directory refuses too.
    let host_dir = scratch.path().join("host-dir");
    fs::create_dir_all(&host_dir).expect("host dir created");
    fs::write(host_dir.join("host-secret.txt"), secret).expect("host secret written");
    let empty_tree = upload(&backend, &reapi::Directory::default().encode_to_vec());
    let script = format!("ln -s {} linked", host_dir.display());
    let digest = raw_action(
        &backend,
        empty_tree,
        &["/bin/sh", "-c", script.as_str()],
        &["linked/host-secret.txt"],
    );
    let error = sandbox
        .run(&digest)
        .expect_err("an output traversing a symlinked directory refuses");
    assert!(
        matches!(error, RemoteError::WorkerSandboxEscape { .. }),
        "the symlinked directory output is the typed sandbox-escape refusal: {error}"
    );
    assert_eq!(
        error.diagnostic().code().raw(),
        1918,
        "the symlinked directory output rides HBR-1918: {error}"
    );
    assert!(
        !matches!(
            backend.fetch(&secret_digest.hash, secret_digest.size),
            Ok(Some(_))
        ),
        "the host secret never reached the CAS through the directory symlink"
    );
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the refusal cleans the sandbox up"
    );
}

/// A queue of `count` actions requiring `fingerprint`.
fn queue_requiring(fingerprint: &str, count: usize) -> QueueDepth {
    let action = vec![(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        String::from(fingerprint),
    )];
    let waiting: Vec<Vec<(String, String)>> = vec![action; count];
    QueueDepth::of_platform_properties(waiting.iter().map(Vec::as_slice))
}

/// HM-129's Scope line, quoted verbatim:
///
/// > "Reference worker agent and pool management for macOS builds at
/// > scale."
///
/// The pool never trusts a stale readiness document: a leftover
/// `worker-1-readiness.json` from an earlier manager (the serial
/// restarts at 1) is removed before the new worker spawns, so the pool
/// observes the worker it actually started (`SDK_DIGEST`), not the
/// stale advertisement. The worker is drained afterwards.
#[test]
fn the_pool_never_trusts_a_stale_readiness_document() {
    println!("scope: {SCOPE_POOL_MANAGEMENT}");
    let scratch = Scratch::new("stale-readiness");
    let pool_root = scratch.pool_root();
    let state_dir = scratch.path().join("state");
    fs::create_dir_all(&state_dir).expect("state dir created");
    let stale = serde_json::json!({
        "schema": "worker-serve-v1",
        "enrollment": "stale-record",
        "properties": [{
            "name": PROPERTY_TOOLCHAIN_FINGERPRINT,
            "value": "stale-toolchain-digest",
        }],
        "cas": "127.0.0.1:1",
        "pool_root": pool_root.display().to_string(),
    });
    fs::write(
        state_dir.join("worker-1-readiness.json"),
        serde_json::to_vec_pretty(&stale).expect("the stale document serializes"),
    )
    .expect("the stale readiness document is written");

    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let mut pool = PoolManager::new(PoolSpec {
        worker_bin: PathBuf::from(worker_bin()),
        cas: format!("{}", server.addr()),
        pool_root,
        state_dir,
        policy: ScalePolicy::new(1, 1, 4).expect("the pin policy is valid"),
        records: BTreeMap::from([(String::from(TOOLCHAIN_DIGEST), record)]),
    })
    .expect("the pool starts");

    let decisions = pool
        .reconcile(&queue_requiring(TOOLCHAIN_DIGEST, 1))
        .expect("the stale readiness document is cleared, so the real worker starts");
    assert_eq!(decisions[0].scale, Scale::Out { count: 1 });
    let workers = pool.workers();
    assert_eq!(workers.len(), 1, "the pool started the real worker");
    let doc: serde_json::Value =
        serde_json::from_slice(&fs::read(&workers[0].readiness).expect("readiness reads"))
            .expect("the readiness document is one JSON object");
    let values: Vec<&str> = doc["properties"]
        .as_array()
        .expect("the advertisement is a list")
        .iter()
        .map(|property| property["value"].as_str().expect("each carries its value"))
        .collect();
    assert_eq!(
        values,
        vec![SDK_DIGEST, TOOLCHAIN_DIGEST],
        "the pool observed the worker it started, not the stale document: {doc}"
    );
    pool.drain().expect("the pool drains");
}

/// HM-129's Scope line, quoted verbatim:
///
/// > "Reference worker agent and pool management for macOS builds at
/// > scale."
///
/// A stale readiness path that cannot be cleared (a directory occupying
/// the path) refuses typed (`HBR-1922`) before any worker is spawned —
/// the pool never proceeds over an untrusted path.
#[test]
fn the_pool_refuses_an_unremovable_stale_readiness_path() {
    println!("scope: {SCOPE_POOL_MANAGEMENT}");
    let scratch = Scratch::new("stale-dir");
    let pool_root = scratch.pool_root();
    let state_dir = scratch.path().join("state");
    fs::create_dir_all(state_dir.join("worker-1-readiness.json")).expect("blocking dir created");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let mut pool = PoolManager::new(PoolSpec {
        worker_bin: PathBuf::from(worker_bin()),
        cas: format!("{}", server.addr()),
        pool_root,
        state_dir,
        policy: ScalePolicy::new(1, 1, 4).expect("the pin policy is valid"),
        records: BTreeMap::from([(String::from(TOOLCHAIN_DIGEST), record)]),
    })
    .expect("the pool starts");

    let error = pool
        .reconcile(&queue_requiring(TOOLCHAIN_DIGEST, 1))
        .expect_err("an unremovable readiness path refuses");
    assert_eq!(
        error.diagnostic().code().raw(),
        1922,
        "the refusal is the typed pool-start diagnostic: {error}"
    );
    assert!(
        pool.workers().is_empty(),
        "no worker is counted after the refusal"
    );
}

/// The worker binary's path (`CARGO_BIN_EXE_hobereau-worker`).
fn worker_bin() -> String {
    std::env::var("CARGO_BIN_EXE_hobereau-worker")
        .expect("the hobereau-worker binary target is built")
}

/// Spawns the REAL binary through the sanctioned `hbr_exec` seam and
/// waits for it to exit.
fn run_worker(args: &[&str], cwd: &Path) -> std::process::Output {
    let driver = hbr_exec::RealDriver::new();
    let request = hbr_exec::ToolRequest {
        argv: std::iter::once(worker_bin())
            .chain(args.iter().map(|arg| (*arg).to_owned()))
            .collect(),
        env: BTreeMap::from([(
            String::from("PATH"),
            std::env::var("PATH").unwrap_or_default(),
        )]),
        cwd: cwd.to_path_buf(),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: String::from("hobereau-worker-slice-g"),
    };
    let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");
    let response = child.wait().expect("the worker is reaped");
    std::process::Output {
        status: std::process::ExitStatus::from_raw(response.exit),
        stdout: response.stdout,
        stderr: response.stderr,
    }
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The unwritable readiness path: a `--readiness` path occupied by a
/// directory refuses typed (`HBR-1919`) with exit 1 on stderr — the
/// worker never parks silently behind a readiness document it could not
/// write.
#[test]
fn a2_worker_bin_refuses_an_unwritable_readiness_path() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("unwritable-readiness");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let readiness = scratch.path().join("readiness-is-a-directory");
    fs::create_dir_all(&readiness).expect("blocking dir created");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let cas = format!("{}", server.addr());
    let output = run_worker(
        &[
            "--enrollment",
            &record.display().to_string(),
            "--cas",
            &cas,
            "--pool-root",
            &pool_root.display().to_string(),
            "--readiness",
            &readiness.display().to_string(),
        ],
        &scratch.path(),
    );
    assert!(
        !output.status.success(),
        "an unwritable readiness path refuses: {output:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        stderr.contains("HBR-1919"),
        "the refusal is the typed HBR-1919 diagnostic: {stderr}"
    );
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the refused worker left no sandbox behind"
    );
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The readiness document lands atomically: once it is observable, the
/// startup directory holds only the readiness file — no temporary
/// document survives the rename, so the pool can never read a partial
/// advertisement.
#[test]
fn a2_worker_bin_readiness_is_written_atomically() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("atomic-readiness");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let state_dir = scratch.path().join("state");
    fs::create_dir_all(&state_dir).expect("state dir created");
    let readiness = state_dir.join("readiness.json");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let cas = format!("{}", server.addr());

    let driver = hbr_exec::RealDriver::new();
    let request = hbr_exec::ToolRequest {
        argv: vec![
            worker_bin(),
            String::from("--enrollment"),
            record.display().to_string(),
            String::from("--cas"),
            cas,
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
        tag: String::from("hobereau-worker-slice-g-atomic"),
    };
    let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");
    let mut ready = false;
    for _ in 0..400 {
        if readiness.exists() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(ready, "the worker writes its readiness document");
    let entries: Vec<String> = fs::read_dir(&state_dir)
        .expect("state dir readable")
        .map(|entry| {
            entry
                .expect("entry readable")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        entries,
        vec![String::from("readiness.json")],
        "no temporary readiness document survives the atomic rename: {entries:?}"
    );
    hbr_exec::kill_process_group(child.pid()).expect("the worker is killed");
    let _ = child.wait().expect("the worker is reaped");
}
