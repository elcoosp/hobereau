//! HM-129 pin suite, slice a (the worker agent): the agent probes its
//! host's toolchain and SDK trees through the REAL `hbr-toolchain`
//! probe + fingerprint seams (real files on disk, real sorted digest
//! walks — the only fake is a driver that must never be called, the
//! `DEVELOPER_DIR` resolution skips tool invocations), advertises the
//! digests as the same platform properties the client side lowers into
//! the action spec (HM-99 A2's wire constants), and refuses any action
//! whose required fingerprint properties disagree with its own. The
//! round-trip test walks the real `RemoteRunner::action_spec` lowering
//! over the mock REAPI transport (the HM-98/99 T2 convention — the
//! transport is the fake, the vocabulary is real).

use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, Mutex};

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_remote::error::RemoteError;
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::runner::RemoteRunner;
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;
use hbr_toolchain::probe;
use tempfile::tempdir;

/// HM-129 A1, quoted verbatim:
/// "The worker agent advertises toolchain and SDK fingerprints as
/// platform properties and rejects actions requiring a different
/// fingerprint."
const PIN_A1: &str = "The worker agent advertises toolchain and SDK \
fingerprints as platform properties and rejects actions requiring a \
different fingerprint.";

/// A driver the probe must never call (the `DEVELOPER_DIR` resolution
/// runs zero tool invocations; any call is a probe-contract breach).
struct NeverCalled;

impl ToolDriver for NeverCalled {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        panic!("the probe invoked a tool despite a set DEVELOPER_DIR");
    }
}

/// Builds a real toolchain layout on disk (the probed host stand-in):
/// the three required tools under the default toolchain's `usr/bin` and
/// one macOS SDK carrying a system version, then probes it through the
/// real seam.
fn probed_layout() -> (tempfile::TempDir, hbr_toolchain::probe::ToolchainLayout) {
    let developer_dir = tempdir().expect("developer dir created");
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
    let mut env = BTreeMap::new();
    env.insert("DEVELOPER_DIR".to_owned(), root.display().to_string());
    let layout = probe::probe(&env, &NeverCalled).expect("the real probe resolves the layout");
    // The guard rides with the layout: the probed tree must stay on
    // disk for every later fingerprint walk (the enrollment and the
    // test body's agent probes).
    (developer_dir, layout)
}

/// A capture sink for the runner's journal (the HM-98 pattern); the
/// round-trip test asserts nothing on it — the runner needs one to
/// exist, and a silent sink keeps the verdicts pure.
#[derive(Default)]
struct CaptureSink {
    events: Mutex<Vec<hbr_events::Event>>,
}

impl hbr_events::EventSink for CaptureSink {
    fn emit(&self, event: hbr_events::Event) {
        self.events.lock().expect("sink mutex").push(event);
    }
}

/// HM-129 A1: the enrolled agent advertises the probed digests as the
/// wire's platform properties and refuses an action whose required
/// fingerprint disagrees — the refusal is the typed `HBR-1916`
/// diagnostic naming both digests.
#[test]
fn the_worker_agent_advertises_and_rejects_fingerprints() {
    println!("pin: {PIN_A1}");
    let (_guard, layout) = probed_layout();
    let agent = WorkerAgent::probe(&layout).expect("the agent enrolls on the real probe");

    // The advertisement: the same two property names the client side
    // lowers (the wire constants), sorted by name, values equal to the
    // probed digests.
    let advertised = agent.advertises();
    assert_eq!(
        advertised,
        vec![
            (
                PROPERTY_SDK_FINGERPRINT.to_owned(),
                agent
                    .fingerprints()
                    .sdk
                    .as_ref()
                    .expect("SDK probed")
                    .clone(),
            ),
            (
                PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
                agent.fingerprints().toolchain.clone(),
            ),
        ],
        "the advertisement is the sorted fingerprint pair"
    );
    assert_ne!(
        agent.fingerprints().toolchain,
        agent
            .fingerprints()
            .sdk
            .as_ref()
            .expect("SDK probed")
            .clone(),
        "toolchain and SDK digests are distinct walks"
    );

    // An action requiring exactly the advertised fingerprints: accepted.
    agent
        .accept(&advertised)
        .expect("the matching action is accepted");

    // An action requiring a DIFFERENT toolchain fingerprint: refused
    // typed, the diagnostic riding HBR-1916 and naming the property.
    let foreign = vec![(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        "deadbeef-different-toolchain".to_owned(),
    )];
    let error = agent
        .accept(&foreign)
        .expect_err("the mismatching action is refused");
    assert!(
        matches!(error, RemoteError::WorkerFingerprint { .. }),
        "the refusal is the fingerprint variant: {error}"
    );
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code().raw(),
        hbr_diag::codes::REMOTE_WORKER_FINGERPRINT_MISMATCH,
        "the refusal rides HBR-1916: {diagnostic:?}"
    );
    assert!(
        diagnostic
            .message()
            .contains(PROPERTY_TOOLCHAIN_FINGERPRINT),
        "the refusal names the offending property: {}",
        diagnostic.message()
    );

    // An SDK requirement on a worker whose probed layout carried no SDK
    // (the replay path with an SDK-less fingerprint set): refused too.
    let sdk_less = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: String::from("toolchain-digest"),
        sdk: None,
    });
    assert!(
        sdk_less.advertises().len() == 1,
        "no SDK probed: the sdk property is absent from the advertisement"
    );
    let error = sdk_less
        .accept(&[(
            PROPERTY_SDK_FINGERPRINT.to_owned(),
            String::from("sdk-digest"),
        )])
        .expect_err("the sdk requirement on an sdk-less worker refuses");
    assert!(
        error.to_string().contains("no SDK probed"),
        "the refusal names the missing advertisement: {error}"
    );

    // A property the agent makes no claim on: passes the fingerprint
    // gate (it is the scheduler's contract, not the agent's).
    agent
        .accept(&[(String::from("OSFamily"), String::from("darwin"))])
        .expect("a non-fingerprint property passes the gate");
}

/// The client↔worker contract over the real lowering: the
/// `RemoteRunner::action_spec` platform properties (HM-99 A2's
/// fingerprint carrier, produced through the mock REAPI transport the
/// HM-99 suites ride) are exactly what the worker agent accepts; a
/// runner armed with different fingerprints produces a spec the agent
/// refuses.
#[test]
fn the_runner_spec_and_the_worker_agent_speak_one_contract() {
    let (_guard, layout) = probed_layout();
    let agent = WorkerAgent::probe(&layout).expect("the agent enrolls");

    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor =
        Arc::new(hbr_remote::exec::RemoteExecutor::connect(server.addr(), "").expect("connects"));
    let sink = Arc::new(CaptureSink::default());

    // The client side: the runner lowers the request with the agent's
    // own fingerprints (the enrolled worker's host).
    let runner = RemoteRunner::new(
        Arc::clone(&executor),
        Arc::clone(&backend),
        Arc::new(hbr_exec::RealDriver::new()),
        Arc::clone(&sink) as Arc<dyn hbr_events::EventSink>,
    )
    .with_fingerprints(agent.fingerprints());
    let request = ToolRequest::new(
        &["swiftc", "-o", "app", "main.swift"],
        std::env::temp_dir(),
        "hm129-roundtrip",
    );
    let spec = runner.action_spec(&request);
    agent
        .accept(&spec.platform)
        .expect("the spec the matching runner lowers is accepted by the agent");

    // A pool where the toolchain moved on: the lowered spec requires a
    // different fingerprint and the agent refuses — the action never
    // executes on this worker.
    let moved = Fingerprints {
        toolchain: String::from("moved-toolchain-digest"),
        sdk: agent.fingerprints().sdk.clone(),
    };
    let stale_runner = RemoteRunner::new(
        Arc::clone(&executor),
        Arc::clone(&backend),
        Arc::new(hbr_exec::RealDriver::new()),
        Arc::clone(&sink) as Arc<dyn hbr_events::EventSink>,
    )
    .with_fingerprints(&moved);
    let stale_spec = stale_runner.action_spec(&request);
    let error = stale_spec.platform.iter().collect::<Vec<_>>();
    let required: Vec<(String, String)> = error
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let refusal = agent
        .accept(&required)
        .expect_err("the moved-toolchain spec is refused");
    assert!(
        refusal.to_string().contains("moved-toolchain-digest"),
        "the refusal names the required digest: {refusal}"
    );
}

/// T1 (pure logic): the advertisement's canonical order — sorted by
/// name — and the replay-path constructor carry exactly the probed
/// digests (no re-walk, no re-derivation).
#[test]
fn the_advertisement_is_sorted_and_the_replay_carries_the_digests() {
    let agent = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: String::from("tc-digest"),
        sdk: Some(String::from("sdk-digest")),
    });
    let advertised = agent.advertises();
    assert_eq!(
        advertised
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["hbr.sdk-fingerprint", "hbr.toolchain-fingerprint"],
        "the advertisement is sorted by property name"
    );
    assert_eq!(
        agent.fingerprints().toolchain,
        "tc-digest",
        "the replay carries the toolchain digest verbatim"
    );
    assert_eq!(
        agent.fingerprints().sdk.as_deref(),
        Some("sdk-digest"),
        "the replay carries the SDK digest verbatim"
    );
}
