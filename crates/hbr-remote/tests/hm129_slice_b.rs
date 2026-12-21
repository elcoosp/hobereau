//! HM-129 pin suite, slice b (the ephemeral sandbox): an accepted action
//! is fetched from the REAL CAS lane (the real `GrpcCasBackend` over the
//! mock REAPI transport — the HM-98/99 T2 convention), materialized into
//! a fresh sandbox directory, and executed through the REAL
//! `hbr-exec::RealDriver` spawn seam (a real child process, the only
//! sanctioned spawn site). The child's working directory is the ephemeral
//! sandbox, its environment is exactly the action's declared variables
//! (the driver clears the parent environment first), and the sandbox is
//! removed on every exit path — the leak test asserts the sandbox root is
//! empty afterwards.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use hbr_remote::action::ActionSpec;
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::RemoteDigest;
use hbr_remote::error::RemoteError;
use hbr_remote::exec::PROPERTY_TOOLCHAIN_FINGERPRINT;
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::merkle::MerkleTree;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::sandbox::WorkerSandbox;
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;

/// HM-129 A2, quoted verbatim:
/// "Executions run in an ephemeral sandboxed working directory with a
/// clean environment and are cleaned up afterwards (leak test)."
const PIN_A2: &str = "Executions run in an ephemeral sandboxed working \
directory with a clean environment and are cleaned up afterwards (leak \
test).";

/// The enrolled agent (the replay path from the nightly probe's posted
/// digests — slice a's suite covers the real-probe enrollment).
fn enrolled_agent() -> WorkerAgent {
    WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: String::from("slice-b-toolchain-digest"),
        sdk: Some(String::from("slice-b-sdk-digest")),
    })
}

/// Uploads the spec through the REAL missing-only upload path (the same
/// `upload_missing` consult the client runner rides) and returns the
/// action digest the worker queues on.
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

/// The sandbox root must be empty after the run (the leak test's
/// assertion helper): every ephemeral directory the worker created is
/// gone.
fn root_is_empty(root: &Path) -> usize {
    fs::read_dir(root).expect("sandbox root readable").count()
}

/// HM-129 A2: the action runs in a fresh sandbox directory under the
/// pool's root (its `pwd` names it), the inputs are materialized there,
/// the environment is exactly the declared variables (no parent leak),
/// the declared outputs ride the result, and the sandbox is removed
/// afterwards — twice in a row, each run in a distinct ephemeral
/// directory, the root empty at the end.
#[test]
fn an_action_runs_in_an_ephemeral_sandbox_with_a_clean_environment() {
    println!("pin: {PIN_A2}");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let agent = enrolled_agent();
    let root = tempfile::tempdir().expect("sandbox root created");

    let mut inputs = BTreeMap::new();
    let _ = inputs.insert(
        String::from("src/main.swift"),
        b"print(\"hello sandbox\")\n".to_vec(),
    );
    // The action proves all three halves itself: `cat` reads a
    // materialized input, `pwd` names the ephemeral directory, `env`
    // lists exactly the declared environment into a declared output.
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from(
                "cat src/main.swift; pwd; env | sort > env.txt; \
                 mkdir -p out; echo report > out/report.txt",
            ),
        ],
        env: vec![(String::from("HBR_DECLARED"), String::from("declared-only"))],
        working_directory: String::new(),
        output_paths: vec![String::from("out/report.txt"), String::from("env.txt")],
        platform: agent.advertises(),
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &inputs, &spec);

    let sandbox = WorkerSandbox::new(
        agent,
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        root.path().to_path_buf(),
    );
    let first = sandbox.run(&digest).expect("the action executes");
    assert_eq!(first.exit_code, 0, "the action succeeds");
    let stdout = String::from_utf8(first.stdout_raw.clone()).expect("stdout is text");
    assert!(
        stdout.contains("hello sandbox"),
        "the input tree is materialized into the sandbox: {stdout}"
    );
    assert!(
        stdout.contains("/hbr-sandbox-"),
        "the child runs inside the worker's ephemeral directory: {stdout}"
    );
    let first_pwd = stdout
        .lines()
        .find(|line| line.contains("/hbr-sandbox-"))
        .expect("the pwd names the sandbox")
        .to_owned();

    // The declared outputs ride the result: their digests fetch back the
    // exact bytes the action wrote.
    let expected: &[(&str, Option<&str>)] =
        &[("out/report.txt", Some("report\n")), ("env.txt", None)];
    for (path, wanted) in expected {
        let output = first
            .output_files
            .iter()
            .find(|file| file.path == *path)
            .unwrap_or_else(|| panic!("the result carries {path}"));
        let file_digest = output.digest.as_ref().expect("the output names its digest");
        let bytes = backend
            .fetch(&file_digest.hash, file_digest.size_bytes.cast_unsigned())
            .expect("the output fetches")
            .expect("the worker uploaded the output");
        if let Some(wanted) = wanted {
            assert_eq!(bytes, wanted.as_bytes(), "{path} carries its bytes");
        } else {
            let text = String::from_utf8(bytes).expect("env.txt is text");
            assert!(
                text.contains("HBR_DECLARED=declared-only"),
                "the declared variable is set: {text}"
            );
            assert!(
                !text.contains("HOME=") && !text.contains("PATH="),
                "the environment is clean — no parent variable leaks: {text}"
            );
        }
    }

    // A second execution lands in a DISTINCT ephemeral directory and the
    // first is already gone: the sandbox is per-run, not reused.
    let second = sandbox.run(&digest).expect("the second run executes");
    let second_stdout = String::from_utf8(second.stdout_raw.clone()).expect("stdout is text");
    let second_pwd = second_stdout
        .lines()
        .find(|line| line.contains("/hbr-sandbox-"))
        .expect("the second pwd names its sandbox")
        .to_owned();
    assert_ne!(
        first_pwd, second_pwd,
        "each execution runs in its own fresh sandbox directory"
    );

    // The leak test: after every run (success or failure), the root is
    // empty — no ephemeral directory survived.
    assert_eq!(
        root_is_empty(root.path()),
        0,
        "the sandboxes are cleaned up afterwards"
    );
}

/// The failure paths keep the contract: a nonzero exit is a RESULT (the
/// REAPI exit code rides, the sandbox still cleans up), a missing
/// declared output and a spawn failure are typed refusals — and every
/// one of them leaves the root empty.
#[test]
fn failures_still_clean_the_sandbox_and_carry_the_result() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let agent = enrolled_agent();
    let root = tempfile::tempdir().expect("sandbox root created");
    let sandbox = WorkerSandbox::new(
        agent,
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        root.path().to_path_buf(),
    );

    // (a) The failing command: exit 3 AFTER writing its declared output —
    // a result, not a refusal, and the output still rides.
    let mut inputs = BTreeMap::new();
    let _ = inputs.insert(String::from("keep"), b"keep".to_vec());
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("mkdir -p out; echo x > out/x.txt; exit 3"),
        ],
        output_paths: vec![String::from("out/x.txt")],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &inputs, &spec);
    let result = sandbox.run(&digest).expect("a nonzero exit is a result");
    assert_eq!(result.exit_code, 3, "the exit code rides the result");
    assert_eq!(
        root_is_empty(root.path()),
        0,
        "the failing run's sandbox is cleaned up too"
    );

    // (b) A declared output the action never produced: the typed refusal
    // names the path (the REAPI contract: a worker must fail the action).
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("true"),
        ],
        output_paths: vec![String::from("missing.o")],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &inputs, &spec);
    let error = sandbox
        .run(&digest)
        .expect_err("the missing output refuses");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "the missing declared output is the execution failure: {error}"
    );
    assert!(
        error.to_string().contains("missing.o"),
        "the refusal names the path: {error}"
    );
    assert_eq!(root_is_empty(root.path()), 0, "the refusal still cleans up");

    // (c) A command that cannot spawn at all: the typed refusal, the
    // sandbox still removed.
    let spec = ActionSpec {
        argv: vec![String::from("/no/such/tool")],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &inputs, &spec);
    let error = sandbox.run(&digest).expect_err("the bad argv refuses");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "a spawn failure surfaces as the execution failure: {error}"
    );
    assert_eq!(
        root_is_empty(root.path()),
        0,
        "the spawn-failure path still cleans up"
    );
}

/// The refusals that must never reach execution run BEFORE any sandbox
/// exists: a fingerprint mismatch is the slice-a gate (`HBR-1916`), a
/// working directory or output path escaping the sandbox is the typed
/// `HBR-1918` — and in every case the pool's root holds nothing.
#[test]
fn the_refusals_run_before_any_sandbox_exists() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let agent = enrolled_agent();
    let root = tempfile::tempdir().expect("sandbox root created");
    let sandbox = WorkerSandbox::new(
        agent,
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        root.path().to_path_buf(),
    );
    let inputs = BTreeMap::new();

    // The moved toolchain: the fingerprint gate refuses, nothing executes.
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
    let digest = uploaded_action(&backend, &inputs, &spec);
    let error = sandbox.run(&digest).expect_err("the moved spec refuses");
    assert!(
        matches!(error, RemoteError::WorkerFingerprint { .. }),
        "the gate refusal is the slice-a variant: {error}"
    );
    assert_eq!(
        error.diagnostic().code().raw(),
        hbr_diag::codes::REMOTE_WORKER_FINGERPRINT_MISMATCH,
        "the gate refusal rides HBR-1916"
    );
    assert_eq!(root_is_empty(root.path()), 0, "no sandbox was ever created");

    // A working directory escaping the sandbox: refused typed.
    for escape in ["../outside", "/tmp/absolute"] {
        let spec = ActionSpec {
            argv: vec![
                String::from("/bin/sh"),
                String::from("-c"),
                String::from("echo never"),
            ],
            working_directory: String::from(escape),
            ..ActionSpec::default()
        };
        let digest = uploaded_action(&backend, &inputs, &spec);
        let error = sandbox
            .run(&digest)
            .expect_err("the escaping workdir refuses");
        assert!(
            matches!(error, RemoteError::WorkerSandboxEscape { .. }),
            "the escape refusal is typed: {error}"
        );
        assert_eq!(
            error.diagnostic().code().raw(),
            hbr_diag::codes::REMOTE_WORKER_SANDBOX_ESCAPE,
            "the escape refusal rides HBR-1918"
        );
        assert!(
            error.to_string().contains(escape),
            "the refusal names the offending path: {error}"
        );
    }
    assert_eq!(root_is_empty(root.path()), 0, "still nothing was created");

    // An output path escaping the sandbox: refused the same way, before
    // anything runs.
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("echo never"),
        ],
        output_paths: vec![String::from("../outside.o")],
        ..ActionSpec::default()
    };
    let digest = uploaded_action(&backend, &inputs, &spec);
    let error = sandbox
        .run(&digest)
        .expect_err("the escaping output refuses");
    assert!(
        matches!(error, RemoteError::WorkerSandboxEscape { .. }),
        "the output escape is the same refusal: {error}"
    );
    assert_eq!(
        root_is_empty(root.path()),
        0,
        "and still nothing was created"
    );
}
