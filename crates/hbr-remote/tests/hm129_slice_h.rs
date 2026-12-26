//! HM-129 pin suite, slice h (sandbox tree fidelity): the worker
//! materializes the WHOLE REAPI input tree — safe relative symlink nodes
//! included, never silently dropped — and refuses a symlink target that
//! escapes the sandbox before it is created; a node-name collision
//! refuses typed rather than letting one node shadow another; a working
//! directory that resolves through an input symlink must still resolve
//! inside the sandbox; and a declared output that is a directory is
//! collected into the CAS as a REAPI `Tree` (both the modern
//! `output_paths` and the deprecated `output_directories` vocabulary),
//! never silently ignored.
//!
//! The T2 pins ride the REAL `GrpcCasBackend` over the REAL
//! `MockReapiServer` transport and the REAL `hobereau-worker` binary
//! through the sanctioned `hbr_exec::spawn_streaming` seam (the
//! HM-98/99/129 convention). The T3 body (`worker-macos-t3` feature,
//! `#[ignore]`) probes the REAL macOS host toolchain through the real
//! `hbr-toolchain` walk and drives the REAL worker binary with the
//! resulting advertisement.

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::RemoteDigest;
use hbr_remote::error::RemoteError;
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;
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

/// HM-129 A1, quoted verbatim from `milestones/HM-129.md`:
/// "The worker agent advertises toolchain and SDK fingerprints as
/// platform properties and rejects actions requiring a different
/// fingerprint."
const PIN_A1: &str = "The worker agent advertises toolchain and SDK \
fingerprints as platform properties and rejects actions requiring a \
different fingerprint.";

/// The enrolled digests the replay-path agent carries.
const TOOLCHAIN_DIGEST: &str = "slice-h-toolchain-digest";
const SDK_DIGEST: &str = "slice-h-sdk-digest";

/// A per-test scratch dir.
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("hbr-remote-slice-h-{tag}-"))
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
        toolchain: String::from(TOOLCHAIN_DIGEST),
        sdk: Some(String::from(SDK_DIGEST)),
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

/// Uploads one Directory proto and returns its wire digest.
fn upload_directory(backend: &GrpcCasBackend, directory: &reapi::Directory) -> reapi::Digest {
    upload(backend, &directory.encode_to_vec())
}

/// A Command carrying the deprecated `output_directories` field (REAPI
/// v2 tag 4) — the generated proto marks the field deprecated, so the
/// pin builds the wire shape through this local mirror instead.
#[derive(Clone, PartialEq, prost::Message)]
struct LegacyCommand {
    #[prost(string, repeated, tag = "1")]
    arguments: Vec<String>,
    #[prost(string, repeated, tag = "4")]
    output_directories: Vec<String>,
    #[prost(string, repeated, tag = "7")]
    output_paths: Vec<String>,
}

/// Uploads raw command bytes + Action around `root_digest` and returns
/// the action digest the worker queues on.
fn raw_action_command_bytes(
    backend: &GrpcCasBackend,
    root_digest: reapi::Digest,
    command_bytes: &[u8],
) -> RemoteDigest {
    let command_digest = upload(backend, command_bytes);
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

/// Uploads one Command + Action around `root_digest` and returns the
/// action digest the worker queues on.
fn raw_action_command(
    backend: &GrpcCasBackend,
    root_digest: reapi::Digest,
    command: &reapi::Command,
) -> RemoteDigest {
    raw_action_command_bytes(backend, root_digest, &command.encode_to_vec())
}

/// Hand-lowers one REAPI Command around `root_digest`.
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
    raw_action_command(backend, root_digest, &command)
}

/// The root must be empty after the run (the leak test's assertion
/// helper).
fn root_is_empty(root: &Path) -> usize {
    fs::read_dir(root).expect("sandbox root readable").count()
}

/// A file node for a Directory proto.
fn file_node(name: &str, digest: &reapi::Digest) -> reapi::FileNode {
    reapi::FileNode {
        name: name.to_owned(),
        digest: Some(digest.clone()),
        is_executable: false,
        node_properties: None,
    }
}

/// A symlink node for a Directory proto.
fn symlink_node(name: &str, target: &str) -> reapi::SymlinkNode {
    reapi::SymlinkNode {
        name: name.to_owned(),
        target: target.to_owned(),
        node_properties: None,
    }
}

/// Fetches a blob from the REAL CAS lane.
fn fetch(backend: &GrpcCasBackend, digest: &reapi::Digest) -> Vec<u8> {
    backend
        .fetch(
            &digest.hash,
            u64::try_from(digest.size_bytes).expect("size fits"),
        )
        .expect("the fetch succeeds")
        .expect("the CAS holds the blob")
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// The input tree's symlink nodes are materialized with fidelity: a
/// relative target inside the tree resolves to the real input bytes, at
/// the root (`link.txt -> real.txt`) and nested (`sub/sibling ->
/// ../real.txt`). The sandbox is cleaned up afterwards.
#[test]
fn a2_input_tree_symlinks_are_materialized_with_fidelity() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("tree-symlinks");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );

    let payload = upload(&backend, b"target-bytes");
    let nested_dir = reapi::Directory {
        files: Vec::new(),
        directories: Vec::new(),
        symlinks: vec![symlink_node("sibling", "../real.txt")],
        node_properties: None,
    };
    let nested_digest = upload_directory(&backend, &nested_dir);
    let root = reapi::Directory {
        files: vec![file_node("real.txt", &payload)],
        directories: vec![reapi::DirectoryNode {
            name: String::from("sub"),
            digest: Some(nested_digest),
        }],
        symlinks: vec![symlink_node("link.txt", "real.txt")],
        node_properties: None,
    };
    let root_digest = upload_directory(&backend, &root);
    let digest = raw_action(
        &backend,
        root_digest,
        &["/bin/sh", "-c", "cat link.txt; echo; cat sub/sibling"],
        &[],
    );
    let result = sandbox.run(&digest).expect("the safe tree executes");
    assert_eq!(result.exit_code, 0, "the action succeeds");
    let stdout = String::from_utf8(result.stdout_raw).expect("stdout is text");
    assert_eq!(
        stdout, "target-bytes\ntarget-bytes",
        "both the root and the nested symlink resolve to the materialized input: {stdout}"
    );
    assert_eq!(
        root_is_empty(&pool_root),
        0,
        "the sandbox is cleaned up afterwards"
    );
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// Hostile symlink targets refuse typed (`HBR-1918`) before the link is
/// created: a parent-escaping target at the root, an absolute host
/// target, and a nested target climbing above the sandbox root. Nothing
/// lands outside the sandbox and the root stays empty.
#[test]
fn a2_hostile_input_symlink_targets_refuse_before_creation() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("hostile-symlinks");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );

    let hostile_escape = scratch.path().join("escaped-link");
    let cases: Vec<(&str, reapi::Directory)> = vec![
        (
            "a root link climbing out",
            reapi::Directory {
                symlinks: vec![symlink_node("escape", "../escaped-link")],
                ..reapi::Directory::default()
            },
        ),
        (
            "an absolute host target",
            reapi::Directory {
                symlinks: vec![symlink_node("passwd", "/etc/passwd")],
                ..reapi::Directory::default()
            },
        ),
    ];
    for (label, directory) in cases {
        let root_digest = upload_directory(&backend, &directory);
        let digest = raw_action(&backend, root_digest, &["/bin/sh", "-c", "true"], &[]);
        let error = sandbox
            .run(&digest)
            .expect_err(&format!("the hostile tree refuses: {label}"));
        assert!(
            matches!(error, RemoteError::WorkerSandboxEscape { .. }),
            "the symlink target refusal is the typed sandbox escape ({label}): {error}"
        );
        assert_eq!(
            error.diagnostic().code().raw(),
            1918,
            "the symlink target refusal rides HBR-1918 ({label}): {error}"
        );
        assert!(
            !hostile_escape.exists(),
            "nothing was written outside the sandbox ({label})"
        );
        assert_eq!(
            root_is_empty(&pool_root),
            0,
            "the refusal cleans up ({label})"
        );
    }

    // The nested shape: at depth 1, `../../escaped-link` climbs above
    // the sandbox root and refuses; `../real.txt` (tested above) stays.
    let payload = upload(&backend, b"real");
    let nested = reapi::Directory {
        symlinks: vec![symlink_node("climb", "../../escaped-link")],
        ..reapi::Directory::default()
    };
    let nested_digest = upload_directory(&backend, &nested);
    let root = reapi::Directory {
        files: vec![file_node("real.txt", &payload)],
        directories: vec![reapi::DirectoryNode {
            name: String::from("deep"),
            digest: Some(nested_digest),
        }],
        ..reapi::Directory::default()
    };
    let root_digest = upload_directory(&backend, &root);
    let digest = raw_action(&backend, root_digest, &["/bin/sh", "-c", "true"], &[]);
    let error = sandbox
        .run(&digest)
        .expect_err("the nested climbing target refuses");
    assert!(matches!(error, RemoteError::WorkerSandboxEscape { .. }));
    assert_eq!(error.diagnostic().code().raw(), 1918);
    assert!(!hostile_escape.exists(), "nothing escaped");
    assert_eq!(root_is_empty(&pool_root), 0, "the refusal cleans up");
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// Two nodes claiming the same name in one Directory refuse typed
/// (`ResponseInvalid`) — the tree is invalid, never silently resolved by
/// whichever node landed last.
#[test]
fn a2_input_tree_node_name_collisions_refuse() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("tree-collision");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );
    let payload = upload(&backend, b"collision");
    let tree = reapi::Directory {
        files: vec![file_node("same", &payload)],
        symlinks: vec![symlink_node("same", "other")],
        ..reapi::Directory::default()
    };
    let root_digest = upload_directory(&backend, &tree);
    let digest = raw_action(&backend, root_digest, &["/bin/sh", "-c", "true"], &[]);
    let error = sandbox
        .run(&digest)
        .expect_err("a duplicated node name refuses");
    assert!(
        matches!(error, RemoteError::ResponseInvalid { .. }),
        "the collision is the invalid-action refusal: {error}"
    );
    assert!(
        error.to_string().contains("same"),
        "the refusal names the colliding node: {error}"
    );
    assert_eq!(root_is_empty(&pool_root), 0, "the refusal cleans up");
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// A working directory that names an input symlink is resolved and
/// verified INSIDE the sandbox before the child starts: the child lands
/// in the symlink's real directory, and the sandbox is cleaned up
/// afterwards.
#[test]
fn a2_a_symlinked_working_directory_stays_inside_the_sandbox() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("symlinked-workdir");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );
    let payload = upload(&backend, b"marker-bytes");
    let real_dir = reapi::Directory {
        files: vec![file_node("marker.txt", &payload)],
        ..reapi::Directory::default()
    };
    let real_digest = upload_directory(&backend, &real_dir);
    let root = reapi::Directory {
        directories: vec![reapi::DirectoryNode {
            name: String::from("real"),
            digest: Some(real_digest),
        }],
        symlinks: vec![symlink_node("alias", "real")],
        ..reapi::Directory::default()
    };
    let root_digest = upload_directory(&backend, &root);
    let command = reapi::Command {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("pwd; cat marker.txt"),
        ],
        working_directory: String::from("alias"),
        ..reapi::Command::default()
    };
    let digest = raw_action_command(&backend, root_digest, &command);
    let result = sandbox
        .run(&digest)
        .expect("the symlinked workdir executes");
    assert_eq!(result.exit_code, 0);
    let stdout = String::from_utf8(result.stdout_raw).expect("stdout is text");
    let mut lines = stdout.lines();
    let pwd = lines.next().expect("pwd printed");
    assert!(
        pwd.contains("/hbr-sandbox-") && pwd.ends_with("/real"),
        "the child runs through the in-sandbox symlink into its real target: {pwd}"
    );
    assert_eq!(
        lines.next().expect("the marker cat printed"),
        "marker-bytes"
    );
    assert_eq!(root_is_empty(&pool_root), 0, "the sandbox is cleaned up");
}

/// Fetches the Directory child of a Tree by name (the REAPI Tree embeds
/// every non-root directory in `children`).
fn tree_child<'a>(tree: &'a reapi::Tree, name: &str) -> &'a reapi::Directory {
    let root = tree.root.as_ref().expect("the tree carries its root");
    let digest = root
        .directories
        .iter()
        .find(|node| node.name == name)
        .unwrap_or_else(|| panic!("the tree root names {name}"))
        .digest
        .as_ref()
        .expect("the directory node names its digest");
    tree.children
        .iter()
        .find(|child| blake3_of(&child.encode_to_vec()) == digest.hash)
        .unwrap_or_else(|| panic!("the tree embeds the {name} directory"))
}

/// The blake3 digest helper matching the CAS lane's wire identity.
fn blake3_of(bytes: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(bytes);
    hasher.finalize().to_hex().to_string()
}

/// HM-129 A2, quoted verbatim:
///
/// > "Executions run in an ephemeral sandboxed working directory with a
/// > clean environment and are cleaned up afterwards (leak test)."
///
/// A declared output that is a DIRECTORY is collected into the CAS as a
/// REAPI `Tree`: the root lists the files, directories and symlinks,
/// every file node's digest fetches the exact bytes, the executable bit
/// survives, a nested symlink is recorded (never followed), and the
/// deprecated `output_directories` vocabulary works the same way. A
/// missing directory output refuses typed (`HBR-1913`). The sandbox is
/// cleaned up every time.
#[test]
fn a2_declared_directory_outputs_are_collected_as_reapi_trees() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("directory-outputs");
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let sandbox = WorkerSandbox::new(
        enrolled_agent(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        pool_root.clone(),
    );
    let empty_root = upload_directory(&backend, &reapi::Directory::default());

    let script = "mkdir -p out/app/bin out/app/sub; \
                  printf 'main\\n' > out/app/main.txt; \
                  printf '#!/bin/sh\\necho run\\n' > out/app/bin/run.sh; \
                  chmod +x out/app/bin/run.sh; \
                  printf 'data\\n' > out/app/sub/data.bin; \
                  ln -s main.txt out/app/link";
    let digest = raw_action(
        &backend,
        empty_root.clone(),
        &["/bin/sh", "-c", script],
        &["out/app"],
    );
    let result = sandbox.run(&digest).expect("the directory output collects");
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.output_directories.len(), 1, "one directory output");
    assert_eq!(result.output_files.len(), 0, "no file output was declared");
    let output = &result.output_directories[0];
    assert_eq!(output.path, "out/app");
    let tree_digest = output.tree_digest.as_ref().expect("the tree digest rides");
    let tree = reapi::Tree::decode(fetch(&backend, tree_digest).as_slice())
        .expect("the Tree blob decodes");
    let root = tree.root.as_ref().expect("the tree carries its root");
    let file_names: Vec<&str> = root.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(file_names, vec!["main.txt"], "the root file");
    let dir_names: Vec<&str> = root.directories.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        dir_names,
        vec!["bin", "sub"],
        "the root directories, sorted"
    );
    assert_eq!(root.symlinks.len(), 1, "the nested symlink is recorded");
    assert_eq!(root.symlinks[0].name, "link");
    assert_eq!(root.symlinks[0].target, "main.txt");
    let main = root.files[0]
        .digest
        .as_ref()
        .expect("the file node names its digest");
    assert_eq!(fetch(&backend, main), b"main\n");
    let bin = tree_child(&tree, "bin");
    assert_eq!(bin.files.len(), 1);
    assert_eq!(bin.files[0].name, "run.sh");
    assert!(bin.files[0].is_executable, "the executable bit survives");
    assert_eq!(
        fetch(&backend, bin.files[0].digest.as_ref().expect("digest")),
        b"#!/bin/sh\necho run\n"
    );
    let sub = tree_child(&tree, "sub");
    assert_eq!(sub.files.len(), 1);
    assert_eq!(
        fetch(&backend, sub.files[0].digest.as_ref().expect("digest")),
        b"data\n"
    );
    assert_eq!(root_is_empty(&pool_root), 0, "the sandbox is cleaned up");

    // The deprecated `output_directories` vocabulary collects the same
    // way (and is not silently ignored).
    let command = LegacyCommand {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("mkdir -p out/legacy; printf 'legacy\\n' > out/legacy/a.txt"),
        ],
        output_directories: vec![String::from("out/legacy")],
        output_paths: Vec::new(),
    };
    let digest = raw_action_command_bytes(&backend, empty_root.clone(), &command.encode_to_vec());
    let result = sandbox
        .run(&digest)
        .expect("the deprecated directory output collects");
    assert_eq!(result.output_directories.len(), 1);
    let legacy = &result.output_directories[0];
    assert_eq!(legacy.path, "out/legacy");
    let tree = reapi::Tree::decode(
        fetch(&backend, legacy.tree_digest.as_ref().expect("tree digest")).as_slice(),
    )
    .expect("the Tree blob decodes");
    let root = tree.root.as_ref().expect("the tree carries its root");
    assert_eq!(root.files[0].name, "a.txt");
    assert_eq!(
        fetch(&backend, root.files[0].digest.as_ref().expect("digest")),
        b"legacy\n"
    );
    assert_eq!(root_is_empty(&pool_root), 0, "the sandbox is cleaned up");

    // A declared directory output never produced: the typed execution
    // failure naming the path (never silently omitted in the result).
    let command = LegacyCommand {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("true"),
        ],
        output_directories: vec![String::from("out/missing")],
        output_paths: Vec::new(),
    };
    let digest = raw_action_command_bytes(&backend, empty_root.clone(), &command.encode_to_vec());
    let error = sandbox
        .run(&digest)
        .expect_err("a missing directory output refuses");
    assert!(
        matches!(error, RemoteError::ExecFailed { .. }),
        "the missing directory output is the execution failure: {error}"
    );
    assert!(
        error.to_string().contains("out/missing"),
        "the refusal names the path: {error}"
    );
    assert_eq!(root_is_empty(&pool_root), 0, "the refusal cleans up");

    // A deprecated-vocabulary directory output that escapes the sandbox
    // refuses BEFORE any sandbox exists (the same HBR-1918 gate).
    let command = LegacyCommand {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("true"),
        ],
        output_directories: vec![String::from("../escape-out")],
        output_paths: Vec::new(),
    };
    let digest = raw_action_command_bytes(&backend, empty_root, &command.encode_to_vec());
    let error = sandbox
        .run(&digest)
        .expect_err("an escaping directory output refuses");
    assert!(
        matches!(error, RemoteError::WorkerSandboxEscape { .. }),
        "the escaping directory output is the typed escape: {error}"
    );
    assert_eq!(error.diagnostic().code().raw(), 1918);
    assert_eq!(root_is_empty(&pool_root), 0, "no sandbox was ever created");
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
        tag: String::from("hobereau-worker-slice-h"),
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
/// The program-level half: `hobereau-worker --exec` reports a directory
/// output in its `worker-execution-v1` document (the tree digest is
/// observable and fetches the exact bytes through the same CAS lane) and
/// the pool root is empty afterwards.
#[test]
fn a2_worker_bin_reports_a_directory_output_and_leaves_no_sandbox() {
    println!("pin: {PIN_A2}");
    let scratch = Scratch::new("bin-directory-output");
    let record = scratch.enrollment_record(TOOLCHAIN_DIGEST, Some(SDK_DIGEST));
    let pool_root = scratch.pool_root();
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("backend connects");
    let empty_root = upload_directory(&backend, &reapi::Directory::default());
    let command = reapi::Command {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("mkdir -p out/pkg; printf 'ok\\n' > out/pkg/a.txt"),
        ],
        output_paths: vec![String::from("out/pkg")],
        platform: Some(reapi::Platform {
            properties: vec![
                reapi::platform::Property {
                    name: String::from(PROPERTY_TOOLCHAIN_FINGERPRINT),
                    value: String::from(TOOLCHAIN_DIGEST),
                },
                reapi::platform::Property {
                    name: String::from(PROPERTY_SDK_FINGERPRINT),
                    value: String::from(SDK_DIGEST),
                },
            ],
        }),
        ..reapi::Command::default()
    };
    let digest = raw_action_command(&backend, empty_root, &command);
    let cas = format!("{}", server.addr());
    let exec = format!("{}:{}", digest.hash, digest.size);
    let output = run_worker(
        &[
            "--enrollment",
            &record.display().to_string(),
            "--cas",
            &cas,
            "--pool-root",
            &pool_root.display().to_string(),
            "--exec",
            &exec,
        ],
        &scratch.path(),
    );
    assert!(
        output.status.success(),
        "the worker executes the action: {output:?}"
    );
    let document: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("the execution document is JSON");
    assert_eq!(document["schema"], "worker-execution-v1");
    assert_eq!(document["exit_code"], 0);
    let directories = document["output_directories"]
        .as_array()
        .expect("the document carries output directories");
    assert_eq!(directories.len(), 1);
    assert_eq!(directories[0]["path"], "out/pkg");
    let tree_hash = directories[0]["hash"].as_str().expect("the tree hash");
    let tree_size = directories[0]["size"].as_u64().expect("the tree size");
    let tree_bytes = backend
        .fetch(tree_hash, tree_size)
        .expect("the tree fetches")
        .expect("the CAS holds the tree");
    let tree = reapi::Tree::decode(tree_bytes.as_slice()).expect("the tree decodes");
    let root = tree.root.as_ref().expect("the tree root");
    assert_eq!(root.files.len(), 1);
    assert_eq!(root.files[0].name, "a.txt");
    assert_eq!(
        fetch(&backend, root.files[0].digest.as_ref().expect("digest")),
        b"ok\n"
    );
    assert_eq!(root_is_empty(&pool_root), 0, "the pool root stays empty");
}

/// The T3 lane wiring: the nightly macOS T3 tier must enable the
/// `hbr-remote/worker-macos-t3` feature, or the ignored body compiles
/// out and the real macOS probe proof never runs.
#[test]
fn the_macos_t3_tier_enables_the_worker_macos_t3_feature() {
    println!("pin: {PIN_A1}");
    let workflow = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/macos.yml"),
    )
    .expect("the macOS workflow exists");
    let tier = workflow
        .split("T3 tier")
        .nth(1)
        .expect("the macOS workflow carries the T3 tier step");
    assert!(
        tier.contains("hbr-remote/worker-macos-t3"),
        "the T3 tier enables hbr-remote/worker-macos-t3: {tier}"
    );
    assert!(
        tier.contains("-- --ignored"),
        "the T3 tier runs the ignored bodies: {tier}"
    );
}

/// HM-129 A1/A2 on a REAL macOS host: the live `hbr-toolchain` probe
/// enrolls the worker, its advertisement equals the probed fingerprints,
/// and the REAL `hobereau-worker` binary executes an action whose
/// platform properties carry that advertisement — outputs land in the
/// CAS and the pool root is empty afterwards.
#[cfg(all(feature = "worker-macos-t3", target_os = "macos"))]
#[test]
#[ignore = "T3: requires a real macOS host with Xcode (feature worker-macos-t3)"]
fn t3_real_macos_probe_enrolls_the_worker_and_executes_an_action() {
    println!("pin: {PIN_A1} {PIN_A2}");
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let layout = hbr_toolchain::probe(&env, &hbr_exec::RealDriver::new())
        .expect("the real macOS toolchain probes");
    let agent = WorkerAgent::probe(&layout).expect("the worker enrolls from the real probe");
    let advertised = agent.advertises();
    let toolchain = agent.fingerprints().toolchain.clone();
    assert_eq!(
        toolchain.len(),
        64,
        "the real toolchain fingerprint is a 64-hex digest: {toolchain}"
    );
    assert!(
        toolchain.chars().all(|c| c.is_ascii_hexdigit()),
        "the real toolchain fingerprint is hex: {toolchain}"
    );
    println!("toolchain fingerprint: {toolchain}");
    if let Some(sdk) = agent.fingerprints().sdk.as_ref() {
        assert_eq!(
            sdk.len(),
            64,
            "the real SDK fingerprint is a 64-hex digest: {sdk}"
        );
        println!("sdk fingerprint: {sdk}");
    }

    let scratch = Scratch::new("macos-t3");
    let pool_root = scratch.pool_root();
    let state_dir = scratch.path().join("state");
    fs::create_dir_all(&state_dir).expect("state dir created");
    let readiness = state_dir.join("readiness.json");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let cas = format!("{}", server.addr());

    // The REAL binary enrolls through the LIVE probe (no --enrollment)
    // and parks behind its readiness document.
    let driver = hbr_exec::RealDriver::new();
    let request = hbr_exec::ToolRequest {
        argv: vec![
            worker_bin(),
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
        tag: String::from("hobereau-worker-slice-h-t3"),
    };
    let child = hbr_exec::spawn_streaming(&driver, &request).expect("the worker spawns");
    let mut ready = false;
    for _ in 0..8000 {
        if readiness.exists() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    if !ready {
        let _ = hbr_exec::kill_process_group(child.pid());
        let response = child.wait().ok();
        let stderr = response
            .map(|response| String::from_utf8_lossy(&response.stderr).into_owned())
            .unwrap_or_default();
        panic!(
            "the live-probing worker wrote no readiness document within the bound; stderr: {stderr}"
        );
    }
    let document: serde_json::Value =
        serde_json::from_slice(&fs::read(&readiness).expect("readiness reads"))
            .expect("the readiness document is JSON");
    let properties: Vec<(String, String)> = document["properties"]
        .as_array()
        .expect("the advertisement is a list")
        .iter()
        .map(|property| {
            (
                property["name"].as_str().expect("name").to_owned(),
                property["value"].as_str().expect("value").to_owned(),
            )
        })
        .collect();
    assert_eq!(
        properties, advertised,
        "the live enrollment advertises exactly the probed fingerprints"
    );
    hbr_exec::kill_process_group(child.pid()).expect("the worker is killed");
    let _ = child.wait().expect("the worker is reaped");

    // The REAL binary executes an action requiring the live advertisement.
    let empty_root = upload_directory(&backend, &reapi::Directory::default());
    let command = reapi::Command {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("printf 'macos-t3\\n' > out.txt"),
        ],
        output_paths: vec![String::from("out.txt")],
        platform: Some(reapi::Platform {
            properties: advertised
                .iter()
                .map(|(name, value)| reapi::platform::Property {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
        }),
        ..reapi::Command::default()
    };
    let digest = raw_action_command(&backend, empty_root, &command);
    let exec = format!("{}:{}", digest.hash, digest.size);
    let output = run_worker(
        &[
            "--cas",
            &cas,
            "--pool-root",
            &pool_root.display().to_string(),
            "--exec",
            &exec,
        ],
        &scratch.path(),
    );
    assert!(
        output.status.success(),
        "the live-probing worker executes the matching action: {output:?}"
    );
    let result: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("the execution document is JSON");
    assert_eq!(result["exit_code"], 0);
    let file = &result["output_files"][0];
    assert_eq!(file["path"], "out.txt");
    let hash = file["hash"].as_str().expect("the output hash");
    let size = file["size"].as_u64().expect("the output size");
    let bytes = backend
        .fetch(hash, size)
        .expect("the output fetches")
        .expect("the CAS holds the output");
    assert_eq!(bytes, b"macos-t3\n");
    assert_eq!(root_is_empty(&pool_root), 0, "the pool root stays empty");
}
