//! The HM-129 build-farm demo (slices a+b+c+d+e+f, runnable on Linux): a real
//! toolchain layout is built on disk (tools and an SDK tree under a temp
//! developer dir — the host stand-in), enrolled through the REAL
//! `hbr-toolchain` probe + fingerprint seams, and the agent's
//! advertisement is matched against action requirements: the matching
//! action is accepted, the one whose toolchain moved is refused typed
//! (`HBR-1916` — the worker-side mirror of the pool selector's
//! `HBR-1915`). Slice b executes an accepted action end-to-end: the
//! vocabulary uploads through the REAL missing-only lane, the worker
//! materializes it into an ephemeral sandbox and spawns a real child
//! process (clean environment, fresh working directory, removed
//! afterwards). Slice c prints the autoscaler's decisions over the
//! enrolled pool and a simulated queue. Slice d parses the REAL
//! checked-in image manifest and prints the honest declared-fingerprint
//! verdicts (the shipped manifest is unrecorded until the T4 lane
//! records the digests; the recorded mismatch refuses typed). Slice e
//! prints the worker program's `worker-serve-v1` startup document —
//! the exact document the `hobereau-worker` binary parks behind. Slice
//! f runs the POOL: the manager reconciles the autoscaler's decisions
//! against the workers it started — the REAL `hobereau-worker` serve
//! process starts from the record this demo prints (the replay path),
//! its advertisement is observed, and the idle worker is retired and
//! reaped (the leak contract at the pool level). Slice g shows the
//! worker edge's fail-closed boundaries: a hostile input-tree node name
//! and a symlinked declared output both refuse typed (`HBR-1918`) —
//! nothing escapes the sandbox and nothing reaches the CAS. Slice h
//! prints the input-tree symlink fidelity (a safe relative target
//! resolves, a hostile target refuses) and a declared directory output
//! collected as a REAPI `Tree`. Slice i serves the worker's REAPI
//! endpoint over the real wire; slice j shows its `ActionCache`: the
//! second execution is a cache hit (`cached_result: true`) that creates
//! no sandbox.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p hbr-remote --example build_farm
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

use prost::Message as _;

use hbr_remote::action::ActionSpec;
use hbr_remote::autoscaler::{PoolState, QueueDepth, ScalePolicy, decide};
use hbr_remote::backend::BlobBackend;
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::merkle::MerkleTree;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::sandbox::WorkerSandbox;
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;
use hbr_toolchain::probe;

/// The driver the probe must never call: the `DEVELOPER_DIR`
/// resolution runs zero tool invocations; any call is a contract breach.
struct NoTools;

impl hbr_exec::ToolDriver for NoTools {
    fn run(
        &self,
        _req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        panic!("the probe must not invoke tools when DEVELOPER_DIR is set");
    }
}

/// Slice b: one accepted action executes end-to-end — the vocabulary
/// uploads through the REAL missing-only lane over the reference
/// transport, the worker fetches it, materializes the input tree into
/// an ephemeral sandbox and spawns a REAL child process there (the
/// environment is exactly the declared variables; the parent's never
/// reaches the child), and the sandbox is removed afterwards.
fn run_sandbox_demo(agent: &WorkerAgent) {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let mut inputs = BTreeMap::new();
    let _ = inputs.insert(
        String::from("src/main.swift"),
        b"print(\"hello build farm\")\n".to_vec(),
    );
    let tree = MerkleTree::build(&inputs, backend.digest_function());
    let spec = ActionSpec {
        argv: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("cat src/main.swift; pwd; env > env.txt"),
        ],
        env: vec![(String::from("HBR_DECLARED"), String::from("declared-only"))],
        working_directory: String::new(),
        output_paths: vec![String::from("env.txt")],
        platform: agent.advertises(),
        input_tree_hex: tree.root_digest.hash.clone(),
        input_tree_size: tree.root_digest.size_bytes,
        ..ActionSpec::default()
    };
    let command_bytes = spec.command_bytes();
    let action_bytes = spec.action_bytes();
    let mut blobs = tree.blobs.clone();
    for bytes in [&command_bytes, &action_bytes] {
        let identity = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), bytes);
        blobs.push((
            hbr_remote::reapi::build::bazel::remote::execution::v2::Digest {
                hash: identity.hash,
                size_bytes: i64::try_from(identity.size).expect("size fits"),
            },
            bytes.clone(),
        ));
    }
    let report = backend
        .upload_missing(&blobs)
        .expect("the action vocabulary uploads");
    println!(
        "action vocabulary uploaded ({} blobs sent, {} of {} requested were missing)",
        report.uploaded, report.missing, report.requested
    );
    let sandbox_root = tempfile::tempdir().expect("pool sandbox root created");
    let sandbox = WorkerSandbox::new(
        agent.clone(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        sandbox_root.path().to_path_buf(),
    );
    match sandbox.run(&spec.action_digest(backend.digest_function())) {
        Ok(result) => {
            let stdout = String::from_utf8_lossy(&result.stdout_raw);
            let pwd = stdout
                .lines()
                .find(|line| line.contains("/hbr-sandbox-"))
                .unwrap_or("(no pwd)");
            println!("action executed: exit {}, sandbox {pwd}", result.exit_code);
            let echoed = stdout.contains("hello build farm");
            println!("  input echoed: {}", if echoed { "yes" } else { "NO" });
            let empty = fs::read_dir(sandbox_root.path()).map_or(1, std::iter::Iterator::count);
            println!(
                "  sandbox cleaned up: {}",
                if empty == 0 {
                    "yes (no leak)"
                } else {
                    "LEAKED"
                }
            );
        }
        Err(error) => println!("action refused: {error}"),
    }
}

fn main() {
    // The probed host stand-in: a real tree on disk (the fingerprint
    // walk hashes these files; nothing about the enrollment is faked
    // beyond which files a beta host would carry).
    let developer_dir = tempfile::tempdir().expect("developer dir created");
    let root = developer_dir.path().to_path_buf();
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    fs::create_dir_all(&bin).expect("bin dir created");
    for tool in ["swiftc", "clang", "ld"] {
        fs::write(bin.join(tool), format!("#!/bin/sh\necho {tool}\n")).expect("tool written");
    }
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX26.2.sdk");
    fs::create_dir_all(sdk.join("System/Library/CoreServices")).expect("sdk tree created");
    fs::write(
        sdk.join("System/Library/CoreServices/SystemVersion.plist"),
        b"<plist><string>macOS 26.2</string></plist>",
    )
    .expect("sdk version written");

    // The enrollment: one real probe + one real sorted-digest walk.
    let mut env = BTreeMap::new();
    env.insert("DEVELOPER_DIR".to_owned(), root.display().to_string());
    let layout = probe::probe(&env, &NoTools).expect("the host probes");
    let agent = WorkerAgent::probe(&layout).expect("the worker enrolls");
    println!("worker enrolled; advertised platform properties:");
    for (name, value) in agent.advertises() {
        println!("  {name} = {}...", &value[..12.min(value.len())]);
    }

    // The matching action: the pool dispatches it and the agent accepts.
    let matching = agent.advertises();
    agent
        .accept(&matching)
        .expect("the matching action executes on this worker");
    println!("action requiring the enrolled fingerprints: accepted");

    // The moved toolchain: the farm's images rebuilt, this worker not
    // re-enrolled yet — the action is refused typed (HBR-1916).
    let moved = vec![(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        String::from("0000moved-toolchain"),
    )];
    let moved_sdk = vec![(
        PROPERTY_SDK_FINGERPRINT.to_owned(),
        String::from("0000moved-sdk"),
    )];
    for (label, required) in [("moved toolchain", moved), ("moved SDK", moved_sdk)] {
        match agent.accept(&required) {
            Ok(()) => println!("action requiring the {label} digest: accepted"),
            Err(error) => println!(
                "action requiring the {label} digest: refused — {error} \
                 (the pool re-dispatches to a matching worker)"
            ),
        }
    }

    // The replay path: the nightly probe posts the digests, the agent
    // restarts from them without re-walking the trees.
    let replay = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: agent.fingerprints().toolchain.clone(),
        sdk: agent.fingerprints().sdk.clone(),
    });
    assert_eq!(replay.advertises(), agent.advertises());
    println!("replay enrollment carries the same advertisement");

    run_sandbox_demo(&agent);

    // Slice c: the autoscaler's decisions over the enrolled pool and a
    // simulated queue — three workers of this fingerprint enrolled, two
    // actions waiting on it: the need (2) is under the enrolled count,
    // the warm floor holds, the verdict is Hold. A second fingerprint
    // with demand but no worker scales out from zero.
    let pool = PoolState::of_advertisements([&agent, &replay, &replay]);
    let waiting: Vec<Vec<(String, String)>> = vec![
        vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            agent.fingerprints().toolchain.clone(),
        )],
        vec![(
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            String::from("next-release-toolchain"),
        )],
    ];
    let queue = QueueDepth::of_platform_properties(waiting.iter().map(Vec::as_slice));
    let policy = ScalePolicy::new(1, 1, 8).expect("the demo policy is valid");
    for decision in decide(&queue, &pool, &policy) {
        let verdict = match decision.scale {
            hbr_remote::autoscaler::Scale::Out { count } => {
                format!("scale OUT by {count}")
            }
            hbr_remote::autoscaler::Scale::In { count } => {
                format!("scale IN by {count}")
            }
            hbr_remote::autoscaler::Scale::Hold => "hold".to_owned(),
        };
        println!(
            "autoscaler: fingerprint {}... waiting {} workers {} -> {verdict}",
            &decision.fingerprint[..12.min(decision.fingerprint.len())],
            decision.waiting,
            decision.workers
        );
    }

    // Slice d: the reference image recipe's declared-fingerprint
    // contract — the REAL checked-in manifest parses fail-closed and
    // the honest verdict prints. The manifest ships UNRECORDED (the T4
    // lane records the digests), so the shipped verdict is
    // Unrecorded — never a vacuous "equal"; a replay agent whose
    // fingerprints disagree with a recorded declaration shows the
    // typed mismatch the pool would refuse (HBR-1921).
    let manifest_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/worker-image/declared-fingerprint.json");
    let manifest = fs::read_to_string(&manifest_path).expect("the declared manifest ships");
    let declared = hbr_remote::image::DeclaredFingerprint::parse(&manifest)
        .expect("the checked-in manifest parses");
    println!(
        "worker image: {} (base {}) toolchain {}",
        declared.image(),
        declared.base_image(),
        declared.toolchain_stamp()
    );
    let shipped_verdict = hbr_remote::image::recipe_verdict(&replay, &declared);
    println!("declared verdict (shipped manifest): {shipped_verdict:?}");

    // The recorded-declaration refusals, over scratch manifests: the
    // equality engine's two refusal shapes (mismatch, and the extra
    // advertisement the manifest never declared).
    let recorded = format!(
        r#"{{"schema":"worker-image-declared-v1","image":"hobereau-worker-macos","base_image":"ghcr.io/cirruslabs/macos-sonoma-xcode:latest","toolchain":"the Xcode toolchain of the pinned base image","properties":[{{"name":"{PROPERTY_TOOLCHAIN_FINGERPRINT}","value":"{}"}}]}}"#,
        agent.fingerprints().toolchain
    );
    let declared = hbr_remote::image::DeclaredFingerprint::parse(&recorded).expect("parses");
    let stranger = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: String::from("another-tools-fingerprint-64-hex-not-the-declared-one"),
        sdk: None,
    });
    match hbr_remote::image::recipe_verdict(&stranger, &declared) {
        hbr_remote::image::ImageVerdict::Mismatch { detail } => {
            println!("mismatch refused: {detail}");
        }
        other => panic!("a recorded disagreement never passes: {other:?}"),
    }

    // Slice e: the worker program's startup document — the
    // `hobereau-worker` binary prints exactly this (`worker-serve-v1`,
    // mirrored into the readiness file) before it parks: the enrolled
    // advertisement, the CAS lane it fronts and the pool root its
    // sandboxes ride.
    let cas: std::net::SocketAddr = "127.0.0.1:50051".parse().expect("parsed");
    let startup = hbr_remote::worker_serve::startup_document(
        &agent,
        std::path::Path::new("enrollment.json"),
        &cas,
        std::path::Path::new("/srv/hobereau/pool"),
        None,
    );
    println!(
        "worker program startup document: {}",
        serde_json::to_string(&startup).expect("the document serializes")
    );

    run_pool_demo(&agent, developer_dir.path());
    run_hardening_demo(&agent);
    run_tree_fidelity_demo(&agent);
    run_served_worker_demo(&agent);
}

/// Slice i + j: the worker's served REAPI endpoint. The `WorkerServer`
/// binds a real gRPC listener over the worker's sandbox edge, the HM-99
/// `RemoteExecutor` negotiates the digest function through the real
/// `Capabilities` verb and executes one action over the real wire; the
/// second execution answers from the worker's `ActionCache` (the wire
/// `cached_result` flag, no sandbox created) and the sandbox root stays
/// empty.
fn run_served_worker_demo(agent: &WorkerAgent) {
    use hbr_remote::exec::RemoteExecutor;
    use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
    use hbr_remote::worker_server::WorkerServer;
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let upload = |bytes: &[u8]| {
        let identity = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), bytes);
        backend.put(&identity.hash, bytes).expect("blob uploads");
        reapi::Digest {
            hash: identity.hash,
            size_bytes: i64::try_from(identity.size).expect("size fits"),
        }
    };
    let empty_tree = upload(&reapi::Directory::default().encode_to_vec());
    let command = reapi::Command {
        arguments: vec![
            String::from("/bin/sh"),
            String::from("-c"),
            String::from("printf 'served-bytes' > out.txt"),
        ],
        output_paths: vec![String::from("out.txt")],
        platform: Some(reapi::Platform {
            properties: agent
                .advertises()
                .into_iter()
                .map(|(name, value)| reapi::platform::Property { name, value })
                .collect(),
        }),
        ..reapi::Command::default()
    };
    let command_digest = upload(&command.encode_to_vec());
    let action = reapi::Action {
        command_digest: Some(command_digest),
        input_root_digest: Some(empty_tree),
        ..reapi::Action::default()
    };
    let action_bytes = action.encode_to_vec();
    let digest = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), &action_bytes);
    backend
        .put(&digest.hash, &action_bytes)
        .expect("action uploads");

    let root = tempfile::tempdir().expect("served pool root created");
    let sandbox = Arc::new(WorkerSandbox::new(
        agent.clone(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        root.path().to_path_buf(),
    ));
    let listener = WorkerServer::spawn("127.0.0.1:0".parse().expect("loopback address"), sandbox)
        .expect("the worker server binds");
    let executor = RemoteExecutor::connect(listener.addr(), "").expect("the client negotiates");
    println!(
        "worker serving REAPI Execution on {} (digest function {})",
        listener.addr(),
        executor.digest_function()
    );
    match executor.execute(&digest) {
        Ok(outcome) => {
            let output = outcome
                .result
                .output_files
                .first()
                .and_then(|file| file.digest.as_ref())
                .map_or_else(|| "(none)".to_owned(), |digest| digest.hash.clone());
            println!(
                "served action: exit {}, cached {}, output out.txt digest {}...",
                outcome.result.exit_code,
                outcome.cached,
                &output[..12.min(output.len())]
            );
            assert!(!outcome.cached, "the first execution is a real run");
        }
        Err(error) => panic!("the served worker executes the action: {error}"),
    }
    match executor.execute(&digest) {
        Ok(outcome) => {
            println!(
                "second served action: exit {}, cached {} (the ActionCache answered)",
                outcome.result.exit_code, outcome.cached
            );
            assert!(outcome.cached, "the second execution hits the ActionCache");
        }
        Err(error) => panic!("the served worker answers from its action cache: {error}"),
    }
    let leaked = fs::read_dir(root.path()).map_or(usize::MAX, std::iter::Iterator::count);
    println!("sandbox root holds {leaked} entries after the served action (0 = no leak)");
    assert_eq!(leaked, 0, "the served action cleaned its sandbox");
}

/// Slice h: the input tree is materialized WITH its symlinks — a safe
/// relative target resolves to the real input bytes, a hostile target
/// refuses typed (`HBR-1918`) — and a declared directory output
/// collects into the CAS as a REAPI `Tree`.
fn run_tree_fidelity_demo(agent: &WorkerAgent) {
    use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let root = tempfile::tempdir().expect("tree demo pool root created");
    let sandbox = WorkerSandbox::new(
        agent.clone(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        root.path().to_path_buf(),
    );
    let upload = |bytes: &[u8]| {
        let identity = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), bytes);
        backend.put(&identity.hash, bytes).expect("blob uploads");
        reapi::Digest {
            hash: identity.hash,
            size_bytes: i64::try_from(identity.size).expect("size fits"),
        }
    };
    let raw_action = |root_digest: reapi::Digest, script: &str, output_paths: &[&str]| {
        let command = reapi::Command {
            arguments: vec![
                String::from("/bin/sh"),
                String::from("-c"),
                script.to_owned(),
            ],
            output_paths: output_paths.iter().map(|path| (*path).to_owned()).collect(),
            ..reapi::Command::default()
        };
        let command_digest = upload(&command.encode_to_vec());
        let action = reapi::Action {
            command_digest: Some(command_digest),
            input_root_digest: Some(root_digest),
            ..reapi::Action::default()
        };
        let bytes = action.encode_to_vec();
        let identity = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), &bytes);
        backend.put(&identity.hash, &bytes).expect("action uploads");
        identity
    };

    let payload = upload(b"real input bytes");
    let tree = reapi::Directory {
        files: vec![reapi::FileNode {
            name: String::from("real.txt"),
            digest: Some(payload),
            is_executable: false,
            node_properties: None,
        }],
        symlinks: vec![reapi::SymlinkNode {
            name: String::from("link.txt"),
            target: String::from("real.txt"),
            node_properties: None,
        }],
        ..reapi::Directory::default()
    };
    let root_digest = upload(&tree.encode_to_vec());
    let result = sandbox
        .run(&raw_action(
            root_digest,
            "cat link.txt; echo; mkdir -p out/app; printf 'pkg\\n' > out/app/a.txt",
            &["out/app"],
        ))
        .expect("the safe tree executes");
    println!(
        "input symlink resolved: {} (exit {})",
        String::from_utf8_lossy(&result.stdout_raw).trim(),
        result.exit_code
    );
    let directory = result
        .output_directories
        .first()
        .expect("the directory output collected");
    let tree_bytes = backend
        .fetch(
            directory
                .tree_digest
                .as_ref()
                .expect("tree digest")
                .hash
                .as_str(),
            directory
                .tree_digest
                .as_ref()
                .and_then(|digest| u64::try_from(digest.size_bytes).ok())
                .expect("tree size"),
        )
        .expect("the tree fetches")
        .expect("the CAS holds the tree");
    let tree = reapi::Tree::decode(tree_bytes.as_slice()).expect("the tree decodes");
    println!(
        "directory output {} collected as a Tree with {} root file(s)",
        directory.path,
        tree.root.as_ref().map_or(0, |root| root.files.len())
    );

    let hostile = reapi::Directory {
        symlinks: vec![reapi::SymlinkNode {
            name: String::from("escape"),
            target: String::from("../outside"),
            node_properties: None,
        }],
        ..reapi::Directory::default()
    };
    let hostile_root = upload(&hostile.encode_to_vec());
    match sandbox.run(&raw_action(hostile_root, "true", &[])) {
        Err(error) => println!("hostile symlink target refused: {error}"),
        Ok(_) => panic!("a hostile symlink target never materializes"),
    }
    let leaked = fs::read_dir(root.path()).map_or(usize::MAX, std::iter::Iterator::count);
    println!("sandbox root holds {leaked} entries after the slice-h demo (0 = no leak)");
}

/// Slice g: the fail-closed boundaries. A hostile input tree node (a
/// Directory proto whose file name escapes the sandbox) and a declared
/// output that is a symlink to a host file both refuse typed
/// (`HBR-1918`) — nothing is written outside the sandbox and the host
/// bytes never reach the CAS.
fn run_hardening_demo(agent: &WorkerAgent) {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let root = tempfile::tempdir().expect("hardening pool root created");
    let sandbox = WorkerSandbox::new(
        agent.clone(),
        Arc::clone(&backend) as Arc<dyn BlobBackend>,
        root.path().to_path_buf(),
    );
    let upload = |bytes: &[u8]| {
        let identity = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), bytes);
        backend.put(&identity.hash, bytes).expect("blob uploads");
        hbr_remote::reapi::build::bazel::remote::execution::v2::Digest {
            hash: identity.hash,
            size_bytes: i64::try_from(identity.size).expect("size fits"),
        }
    };
    let raw_action =
        |root_digest: hbr_remote::reapi::build::bazel::remote::execution::v2::Digest,
         script: &str,
         output_paths: &[&str]| {
            let command = hbr_remote::reapi::build::bazel::remote::execution::v2::Command {
                arguments: vec![
                    String::from("/bin/sh"),
                    String::from("-c"),
                    script.to_owned(),
                ],
                output_paths: output_paths.iter().map(|path| (*path).to_owned()).collect(),
                ..hbr_remote::reapi::build::bazel::remote::execution::v2::Command::default()
            };
            let command_digest = upload(&command.encode_to_vec());
            let action = hbr_remote::reapi::build::bazel::remote::execution::v2::Action {
                command_digest: Some(command_digest),
                input_root_digest: Some(root_digest),
                ..hbr_remote::reapi::build::bazel::remote::execution::v2::Action::default()
            };
            let bytes = action.encode_to_vec();
            let identity = hbr_remote::digest::RemoteDigest::of(backend.digest_function(), &bytes);
            backend.put(&identity.hash, &bytes).expect("action uploads");
            identity
        };

    let payload = upload(b"hostile payload");
    let hostile_tree = hbr_remote::reapi::build::bazel::remote::execution::v2::Directory {
        files: vec![
            hbr_remote::reapi::build::bazel::remote::execution::v2::FileNode {
                name: String::from("../escape.txt"),
                digest: Some(payload),
                is_executable: false,
                node_properties: None,
            },
        ],
        ..hbr_remote::reapi::build::bazel::remote::execution::v2::Directory::default()
    };
    let root_digest = upload(&hostile_tree.encode_to_vec());
    match sandbox.run(&raw_action(root_digest, "true", &[])) {
        Err(error) => println!("hostile input tree refused: {error}"),
        Ok(_) => panic!("a hostile input tree node never materializes"),
    }

    let host = tempfile::NamedTempFile::new().expect("host secret created");
    fs::write(host.path(), b"host secret").expect("host secret written");
    let empty = upload(
        &hbr_remote::reapi::build::bazel::remote::execution::v2::Directory::default()
            .encode_to_vec(),
    );
    let script = format!("ln -s {} out.txt", host.path().display());
    match sandbox.run(&raw_action(empty, script.as_str(), &["out.txt"])) {
        Err(error) => println!("symlink output refused: {error}"),
        Ok(_) => panic!("a symlinked output never reaches the CAS"),
    }
    let leaked = fs::read_dir(root.path()).map_or(usize::MAX, std::iter::Iterator::count);
    println!("sandbox root holds {leaked} entries after the refusals (0 = no leak)");
}

/// Slice f: the pool — the actuator that makes the autoscaler's
/// decisions real. The demo prints the enrollment record the REAL
/// `hobereau-worker` replays (the nightly probe posts the records),
/// the pool starts one serving worker for the enrolled fingerprint
/// (a queue of one waiting action, policy floor zero so the idle
/// shrink shows), observes the advertisement the worker REPORTS
/// (never what the spec promised), and retires it on the way out —
/// the leak contract: nothing of the pool's survives.
fn run_pool_demo(agent: &WorkerAgent, developer_dir: &std::path::Path) {
    let record_path = developer_dir.join("enrollment-record.json");
    let record = serde_json::json!({
        "schema": "worker-enrollment-record-v1",
        "properties": agent
            .advertises()
            .into_iter()
            .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
            .collect::<Vec<_>>(),
    });
    fs::write(
        &record_path,
        serde_json::to_vec_pretty(&record).expect("the record serializes"),
    )
    .expect("the record is written");
    let worker_bin = std::env::var("CARGO_BIN_EXE_hobereau-worker")
        .ok()
        .map_or_else(
            || {
                std::env::current_exe()
                    .expect("the example resolves its own path")
                    .parent()
                    .and_then(std::path::Path::parent)
                    .map(|dir| dir.join("hobereau-worker"))
                    .expect("the example binary sits in the target tree")
            },
            std::path::PathBuf::from,
        );
    let pool_root = tempfile::tempdir().expect("pool root created");
    let pool_state = tempfile::tempdir().expect("pool state dir created");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let spec = hbr_remote::pool::PoolSpec {
        worker_bin,
        cas: server.addr().to_string(),
        pool_root: pool_root.path().to_path_buf(),
        state_dir: pool_state.path().to_path_buf(),
        policy: ScalePolicy::new(1, 0, 4).expect("the demo policy is valid"),
        records: BTreeMap::from([(agent.fingerprints().toolchain.clone(), record_path)]),
    };
    let mut pool = hbr_remote::pool::PoolManager::new(spec).expect("the pool starts");

    let waiting = [agent.advertises()];
    let queue = QueueDepth::of_platform_properties(waiting.iter().map(Vec::as_slice));
    let decisions = pool.reconcile(&queue).expect("the pool reconciles");
    for decision in &decisions {
        println!(
            "pool reconcile (busy): fingerprint {}... waiting {} workers {} -> {:?}",
            &decision.fingerprint[..12.min(decision.fingerprint.len())],
            decision.waiting,
            decision.workers,
            decision.scale
        );
    }
    let serving = pool.workers();
    println!(
        "pool workers serving: {} (pid {}, readiness {})",
        serving.len(),
        serving[0].pid,
        serving[0].readiness.display()
    );
    let readiness = fs::read_to_string(&serving[0].readiness).expect("the readiness reads");
    println!("worker readiness document: {}", readiness.trim());
    assert_eq!(
        pool.pool_state()
            .workers
            .get(agent.fingerprints().toolchain.as_str())
            .copied(),
        Some(1),
        "the observed pool counts the worker it started"
    );

    let decisions = pool
        .reconcile(&QueueDepth::default())
        .expect("the pool reconciles");
    println!(
        "pool reconcile (idle): -> {:?} (the newest worker retires)",
        decisions.first().map(|decision| decision.scale)
    );
    assert!(
        pool.workers().is_empty(),
        "the retired worker is reaped, not orphaned"
    );
    pool.drain().expect("the pool drains");
    let leaked = fs::read_dir(pool_root.path()).map_or(usize::MAX, std::iter::Iterator::count);
    println!("pool root holds {leaked} entries after the drain (0 = no leak)");
    assert_eq!(leaked, 0, "the pool's leak contract holds");
}
