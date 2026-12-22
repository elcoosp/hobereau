//! The HM-129 build-farm demo (slices a+b+c+d+e, runnable on Linux): a real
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
//! the exact document the `hobereau-worker` binary parks behind.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p hbr-remote --example build_farm
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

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

    // Slice b: one accepted action executes end-to-end — the vocabulary
    // uploads through the REAL missing-only lane over the reference
    // transport, the worker fetches it, materializes the input tree into
    // an ephemeral sandbox and spawns a REAL child process there (the
    // environment is exactly the declared variables; the parent's never
    // reaches the child), and the sandbox is removed afterwards.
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
    );
    println!(
        "worker program startup document: {}",
        serde_json::to_string(&startup).expect("the document serializes")
    );
}
