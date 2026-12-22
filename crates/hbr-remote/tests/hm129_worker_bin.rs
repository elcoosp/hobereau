//! HM-129 pin suite, slice e (the worker program): the `hobereau-worker`
//! binary — the row's Scope names it directly ("hobereau-worker
//! implementing the REAPI worker side"). The slices a-d landed the seams
//! (the enrolled [`hbr_remote::worker::WorkerAgent`], the ephemeral
//! [`hbr_remote::sandbox::WorkerSandbox`], the autoscaler, the image
//! contract); this slice lands the PROGRAM that carries them: it parses
//! argv, enrolls from the nightly probe's `worker-enrollment-record-v1`
//! record (the replay path `WorkerAgent::from_fingerprints` was built
//! for), fronts the REAL CAS lane over the real `GrpcCasBackend`
//! transport, prints the `worker-serve-v1` startup document and parks
//! (idle serve), or executes one action (`--exec`) through the real
//! sandbox edge and reports the `worker-execution-v1` result document.
//!
//! Every pin spawns the REAL binary through the workspace's sanctioned
//! `hbr_exec::spawn_streaming` seam (HM-07 A1: no direct spawns outside
//! `hbr-exec`; the HM-62 `cas serve` pin convention), against the REAL
//! mock REAPI transport (`MockReapiServer`, a real tonic server — the
//! HM-98/99 T2 convention).

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;

use hbr_remote::action::ActionSpec;
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::RemoteDigest;
use hbr_remote::exec::PROPERTY_TOOLCHAIN_FINGERPRINT;
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::merkle::MerkleTree;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;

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

/// The enrolled digests the record carries (the replay path: the nightly
/// probe posts them; the worker restarts from them without re-walking).
const TOOLCHAIN_DIGEST: &str = "worker-bin-toolchain-digest";
const SDK_DIGEST: &str = "worker-bin-sdk-digest";

/// The sandbox root must be empty after the run (the leak test's
/// assertion helper, slice b's convention): every ephemeral directory
/// the worker created is gone.
fn root_is_empty(root: &Path) -> usize {
    fs::read_dir(root).expect("pool root readable").count()
}

/// A per-test scratch dir (the record file and the readiness file ride
/// it; the pool root is a sibling so nothing leaks across tests).
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("hbr-remote-{tag}-"))
            .tempdir()
            .expect("scratch dir created");
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// Writes the `worker-enrollment-record-v1` record the enrollment
    /// edge (`examples/worker_enroll.rs`) prints — the exact vocabulary
    /// the binary's `--enrollment` replay path parses, fail-closed.
    fn enrollment_record(&self, toolchain: &str, sdk: Option<&str>) -> PathBuf {
        let mut properties = vec![serde_json::json!({
            "name": "hbr.toolchain-fingerprint",
            "value": toolchain,
        })];
        if let Some(sdk) = sdk {
            properties.push(serde_json::json!({
                "name": "hbr.sdk-fingerprint",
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

    /// The pool root: an EXISTING, empty directory (the pool operator
    /// provisions it; the worker never creates the root itself).
    fn pool_root(&self) -> PathBuf {
        let root = self.path().join("pool");
        fs::create_dir_all(&root).expect("pool root created");
        root
    }
}

/// Uploads the spec through the REAL missing-only upload path (the same
/// consult slice b's pins ride) and returns the action digest the worker
/// queues on.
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

/// The worker binary's path (`CARGO_BIN_EXE_hobereau-worker`; cargo only
/// defines it once the binary target exists — this is what fails RED
/// before slice e lands the program).
fn worker_bin() -> String {
    std::env::var("CARGO_BIN_EXE_hobereau-worker")
        .expect("the hobereau-worker binary target is built")
}

/// Spawns the REAL binary through the sanctioned `hbr_exec` seam and
/// waits for it to exit (the `--exec` one-shot mode).
fn run_worker(args: &[&str], cwd: &Path) -> Output {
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
        tag: String::from("hobereau-worker-pin"),
    };
    let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");
    let response = child.wait().expect("the worker is reaped");
    Output {
        status: exit_status(response.exit),
        stdout: response.stdout,
        stderr: response.stderr,
    }
}

/// Maps the driver's exit code onto a `std::process::ExitStatus`-shaped
/// check (`code()` returns `Some` for normal exits only).
fn exit_status(code: i32) -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt as _;
    std::process::ExitStatus::from_raw(code)
}

/// HM-129 A1, quoted verbatim:
///
/// > "The worker agent advertises toolchain and SDK fingerprints as
/// > platform properties and rejects actions requiring a different
/// > fingerprint."
///
/// The PROGRAM half of the rejection clause: the spawned
/// `hobereau-worker --exec` refuses a fingerprint-mismatching action
/// with the typed `HBR-1916` diagnostic on stderr, exits nonzero, and
/// the pool root holds NOTHING — the gate runs before any sandbox
/// exists (slice b's contract, now carried by the real program over the
/// real CAS transport).
#[test]
fn a1_worker_bin_rejects_a_fingerprint_mismatch_before_any_sandbox() {
    println!("pin: {PIN_A1}");
    let scratch = Scratch::new("mismatch");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    // The moved toolchain: the action requires a fingerprint the enrolled
    // record does not advertise.
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("echo never"),
        ],
        platform: vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from("moved-toolchain-digest"),
        )],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &BTreeMap::new(), &spec);

    let cas = format!("{}", server.addr());
    let exec = format!("{}:{}", digest.hash, digest.size);
    let output = run_worker(
        &[
            "--enrollment",
            record.display().to_string().as_str(),
            "--cas",
            cas.as_str(),
            "--pool-root",
            pool_root.display().to_string().as_str(),
            "--exec",
            exec.as_str(),
        ],
        scratch.path().as_path(),
    );
    assert!(
        !output.status.success(),
        "the mismatching action is refused, not executed: {output:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        stderr.contains("HBR-1916"),
        "the refusal is the typed HBR-1916 diagnostic: {stderr}"
    );
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the gate refuses before any sandbox is created"
    );
}

/// HM-129 A1, quoted verbatim:
///
/// > "The worker agent advertises toolchain and SDK fingerprints as
/// > platform properties and rejects actions requiring a different
/// > fingerprint."
///
/// The PROGRAM half of the advertisement clause: the spawned
/// `hobereau-worker` serve mode enrolls from the record's replay path,
/// prints the `worker-serve-v1` startup document (one JSON line on
/// stdout, flushed before the park) and mirrors it into the
/// `--readiness` file — the properties are exactly the agent's sorted
/// advertisement (the same wire constants the client lowers). The park
/// is killed through the process group (the HM-56 discipline).
#[test]
fn a1_worker_bin_serve_advertises_the_enrolled_fingerprints() {
    println!("pin: {PIN_A1}");
    let scratch = Scratch::new("serve");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let readiness = scratch.path().join("readiness.json");

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let cas = format!("{}", server.addr());

    let driver = hbr_exec::RealDriver::new();
    let request = hbr_exec::ToolRequest {
        argv: vec![
            worker_bin(),
            String::from("--enrollment"),
            record.display().to_string(),
            String::from("--cas"),
            cas.clone(),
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
        tag: String::from("hobereau-worker-serve-pin"),
    };
    let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");

    // The readiness file appears (bounded poll — a retry bound, never a
    // wall-clock measurement, C.3) with the startup document.
    let mut ready = false;
    for _ in 0..400 {
        if readiness.exists() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(ready, "the worker writes its readiness document");

    let doc: serde_json::Value =
        serde_json::from_slice(&fs::read(&readiness).expect("the readiness file reads"))
            .expect("the readiness document is one JSON object");
    assert_eq!(
        doc["schema"], "worker-serve-v1",
        "the startup schema: {doc}"
    );
    assert_eq!(
        doc["cas"], cas,
        "the document names the CAS lane it fronts: {doc}"
    );
    assert_eq!(
        doc["pool_root"],
        pool_root.display().to_string(),
        "the document names its pool root: {doc}"
    );
    let properties = doc["properties"]
        .as_array()
        .expect("the advertisement is a list");
    let names: Vec<&str> = properties
        .iter()
        .map(|property| property["name"].as_str().expect("each names itself"))
        .collect();
    assert_eq!(
        names,
        vec!["hbr.sdk-fingerprint", "hbr.toolchain-fingerprint"],
        "the advertisement is the sorted wire vocabulary: {properties:?}"
    );
    let values: Vec<&str> = properties
        .iter()
        .map(|property| property["value"].as_str().expect("each carries its value"))
        .collect();
    assert_eq!(
        values,
        vec![SDK_DIGEST, TOOLCHAIN_DIGEST],
        "the advertisement carries the enrolled digests: {properties:?}"
    );

    // The park dies with the test (the whole group, HM-56's discipline);
    // the captured stdout carries the same startup document (the
    // one-final-JSON contract).
    hbr_exec::kill_process_group(child.pid()).expect("the worker is killed");
    let response = child.wait().expect("the worker is reaped");
    let stdout = String::from_utf8_lossy(&response.stdout).to_string();
    let doc_line = stdout
        .lines()
        .find(|line| line.contains("worker-serve-v1"))
        .expect("the startup document rides stdout");
    let value: serde_json::Value =
        serde_json::from_str(doc_line).expect("the startup document is one JSON line");
    assert_eq!(value["schema"], "worker-serve-v1");
    assert_eq!(
        value["properties"], doc["properties"],
        "stdout and the readiness file carry the same advertisement"
    );
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The PROGRAM half: the spawned `hobereau-worker --exec` executes the
/// action end to end — it fetches the vocabulary from the REAL CAS lane
/// it fronts, runs the command through the REAL spawn seam inside a
/// fresh sandbox, uploads the declared outputs, and reports the
/// `worker-execution-v1` result document — and the pool root is EMPTY
/// afterwards: the ephemeral sandbox did not survive the program.
#[test]
fn a2_worker_bin_executes_the_action_and_cleans_the_sandbox() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("exec");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let mut inputs = BTreeMap::new();
    let _ = inputs.insert(String::from("src/in.txt"), b"worker bin input\n".to_vec());
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("cat src/in.txt; mkdir -p out; echo produced > out/report.txt"),
        ],
        output_paths: vec![String::from("out/report.txt")],
        platform: vec![
            (
                hbr_remote::exec::PROPERTY_SDK_FINGERPRINT.to_owned(),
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

    let cas = format!("{}", server.addr());
    let exec = format!("{}:{}", digest.hash, digest.size);
    let output = run_worker(
        &[
            "--enrollment",
            record.display().to_string().as_str(),
            "--cas",
            cas.as_str(),
            "--pool-root",
            pool_root.display().to_string().as_str(),
            "--exec",
            exec.as_str(),
        ],
        scratch.path().as_path(),
    );
    assert!(
        output.status.success(),
        "the action executes and the result is reported: {:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let doc_line = stdout
        .lines()
        .find(|line| line.contains("worker-execution-v1"))
        .expect("the execution document rides stdout");
    let value: serde_json::Value =
        serde_json::from_str(doc_line).expect("the execution document is one JSON line");
    assert_eq!(value["schema"], "worker-execution-v1", "{value}");
    assert_eq!(
        value["exit_code"], 0,
        "the action's exit code rides the result: {value}"
    );
    let output_files = value["output_files"]
        .as_array()
        .expect("the declared outputs ride the result");
    assert_eq!(
        output_files.len(),
        1,
        "the report is the one output: {value}"
    );
    assert_eq!(output_files[0]["path"], "out/report.txt", "{value}");
    // The output's digest fetches the exact bytes the action wrote — the
    // binary uploaded them through the same real lane.
    let hash = output_files[0]["hash"].as_str().expect("the output digest");
    let size = output_files[0]["size"].as_u64().expect("the output size");
    let bytes = backend
        .fetch(hash, size)
        .expect("the output fetches")
        .expect("the worker uploaded the output");
    assert_eq!(bytes, b"produced\n", "the report carries its bytes");

    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the ephemeral sandbox did not survive the program"
    );
}
