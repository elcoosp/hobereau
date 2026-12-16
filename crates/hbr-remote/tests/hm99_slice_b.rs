//! HM-99 pin suite, slice b (the runner): the [`RemoteRunner`] — the
//! `ToolDriver` decorator the scope names ("so every crate benefits") —
//! over the fake `REAPI` executor.
//! A1 exercises the equivalence: the same `ToolRequest` executed remotely
//! and locally returns the same `ToolResponse`. A2 exercises the worker
//! selection: the platform properties carry the toolchain and SDK
//! fingerprints and a mismatching worker never executes the action.

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_cas::Digest;
use hbr_diag::codes::REMOTE_REMOTE_WORKER_UNAVAILABLE;
use hbr_events::EventSink;
use hbr_exec::{RealDriver, ToolDriver, ToolRequest};
use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT, RemoteExecutor};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::runner::RemoteRunner;
use prost::Message as _;

/// A no-op sink (the runner journals the fallback in slice c; the
/// equivalence and selection pins ride the server's recording).
#[derive(Default)]
struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: hbr_events::Event) {}
}

fn inputs() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let _ = files.insert("src/main.swift".to_owned(), b"print(1)".to_vec());
    files
}

/// The request the pins run: a real binary (the equivalence's local half
/// is a REAL execution through the sanctioned spawn seam), a relative
/// working directory inside the input root, no stdin.
fn request() -> ToolRequest {
    let mut req = ToolRequest::new(&["/bin/sh", "-c", "printf 'remote-stdout'"], ".", "compile");
    let mut env = BTreeMap::new();
    let _ = env.insert("HBR_TEST".to_owned(), "1".to_owned());
    req.env = env;
    req
}

fn runner_for(
    _server: &MockReapiServer,
    backend: &Arc<GrpcCasBackend>,
    executor: &Arc<RemoteExecutor>,
) -> RemoteRunner {
    RemoteRunner::new(
        Arc::clone(executor),
        Arc::clone(backend),
        Arc::new(RealDriver::new()),
        Arc::new(NullSink),
    )
    .with_inputs(inputs())
    .with_output_paths(vec!["out.o".to_owned()])
}

// HM-99 A1: "A ToolRequest executed remotely returns the same
// ToolResponse as local execution under the fake REAPI executor
// (equivalence test)."
//
// The local half is a real execution through the hbr-exec seam; the
// fake executor is seeded with exactly that observed result for the
// action digest the runner lowers the request into — so the remote
// path exercises the REAL lowering, the REAL wire and the REAL
// conversion, and the equivalence asserts the `ToolResponse` the
// decorator returns matches the local run (durations are wall-clock
// reporting, never identity — C.3).
#[test]
fn the_remote_run_returns_the_local_response() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor = Arc::new(RemoteExecutor::connect(server.addr(), "").expect("executor connects"));

    // The local half: the real run the fake executor's result mirrors.
    let local = RealDriver::new();
    let req = request();
    let expected = ToolDriver::run(&local, &req).expect("the local run spawns");
    assert_eq!(expected.exit, 0, "the local run succeeds: {expected:?}");
    assert_eq!(expected.stdout, b"remote-stdout");

    // Seed the fake executor with the locally observed result under the
    // action digest the runner lowers this request into.
    let runner = runner_for(&server, &backend, &executor);
    let function = backend.digest_function();
    let spec = runner.action_spec(&req);
    let digest = spec.action_digest(function);
    server.seed_execution(
        &digest.hash,
        reapi::ActionResult {
            exit_code: expected.exit,
            stdout_raw: expected.stdout.clone(),
            stderr_raw: expected.stderr.clone(),
            ..reapi::ActionResult::default()
        },
        false,
    );

    let remote = ToolDriver::run(&runner, &req).expect("the remote run completes");
    // The equivalence (durations are reporting-only and excluded).
    assert_eq!(remote.exit, expected.exit);
    assert_eq!(remote.signal, expected.signal);
    assert_eq!(remote.stdout, expected.stdout);
    assert_eq!(remote.stderr, expected.stderr);
    assert_eq!(remote.stdout_spill, expected.stdout_spill);
    assert_eq!(remote.stderr_spill, expected.stderr_spill);
    // The input upload rode the missing-only path once: the tree's two
    // blobs plus the command and the action (A4's discipline on the
    // runner path).
    let updates: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|line| line.starts_with("ContentAddressableStorage/BatchUpdateBlobs"))
        .collect();
    assert_eq!(
        updates,
        ["ContentAddressableStorage/BatchUpdateBlobs 5".to_owned()],
        "one batch put carries the tree's three blobs plus the command and the action"
    );

    // The same request run again through the runner re-uploads NOTHING
    // (every blob the action names is already on the executor) and hits
    // the executor's action cache (the seeded plan answers with
    // cached_result = true).
    server.seed_execution(&digest.hash, reapi::ActionResult::default(), true);
    let _ = ToolDriver::run(&runner, &req).expect("the cached run completes");
    let updates: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|line| line.starts_with("ContentAddressableStorage/BatchUpdateBlobs"))
        .collect();
    assert_eq!(
        updates.len(),
        1,
        "the repeat run uploads nothing: {updates:?}"
    );
}

// HM-99 A2: "Platform properties include toolchain and SDK fingerprints
// and a worker advertising a different fingerprint is never selected."
//
// The lowered `Command.platform` carries the fingerprint properties
// (asserted against the stored command blob), the matching worker
// executes, and the mismatching worker (and the unmatched fingerprint)
// never do — the executor completes with the typed precondition
// refusal (`HBR-1915`).
#[test]
fn the_worker_advertising_a_different_fingerprint_is_never_selected() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor = Arc::new(RemoteExecutor::connect(server.addr(), "").expect("executor connects"));
    let function = backend.digest_function();

    // The advertised pool: one worker with the matching fingerprints,
    // one with different ones.
    let mut matching = BTreeMap::new();
    let _ = matching.insert(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        "toolchain-a".to_owned(),
    );
    let _ = matching.insert(PROPERTY_SDK_FINGERPRINT.to_owned(), "sdk-a".to_owned());
    let mut foreign = BTreeMap::new();
    let _ = foreign.insert(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        "toolchain-z".to_owned(),
    );
    let _ = foreign.insert(PROPERTY_SDK_FINGERPRINT.to_owned(), "sdk-z".to_owned());
    server.add_worker("worker-matching", matching);
    server.add_worker("worker-foreign", foreign);

    let runner =
        runner_for(&server, &backend, &executor).with_fingerprints(&hbr_toolchain::Fingerprints {
            toolchain: "toolchain-a".to_owned(),
            sdk: Some("sdk-a".to_owned()),
        });
    let req = request();

    // The executor needs a plan for the digest (the selection refuses
    // before any completion).
    let spec = runner.action_spec(&req);
    let digest = spec.action_digest(function);
    server.seed_execution(&digest.hash, reapi::ActionResult::default(), false);
    let response = ToolDriver::run(&runner, &req).expect("the matching worker executes");
    assert_eq!(response.exit, 0);
    assert_eq!(
        server.executed_by(),
        vec!["worker-matching".to_owned()],
        "only the matching worker took the action"
    );

    // The platform properties rode the lowered Command the runner
    // uploaded (A2's first half).
    let command_digest = Digest::of_bytes(&spec.command_bytes());
    let command_bytes = server
        .stored_blob(&command_digest.to_hex())
        .expect("the runner uploaded the command blob");
    let command = reapi::Command::decode(command_bytes.as_slice()).expect("the command decodes");
    let properties: Vec<(String, String)> = command
        .platform
        .expect("the command carries the platform")
        .properties
        .into_iter()
        .map(|property| (property.name, property.value))
        .collect();
    assert_eq!(
        properties,
        vec![
            (PROPERTY_SDK_FINGERPRINT.to_owned(), "sdk-a".to_owned()),
            (
                PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
                "toolchain-a".to_owned()
            ),
        ],
        "the fingerprints ride the Command.platform, sorted by name"
    );

    // The unmatched fingerprints: no worker advertises them, the action
    // is never selected, the typed refusal surfaces.
    let unmatched =
        runner_for(&server, &backend, &executor).with_fingerprints(&hbr_toolchain::Fingerprints {
            toolchain: "toolchain-none".to_owned(),
            sdk: Some("sdk-none".to_owned()),
        });
    let spec_unmatched = unmatched.action_spec(&req);
    let digest_unmatched = spec_unmatched.action_digest(function);
    server.seed_execution(
        &digest_unmatched.hash,
        reapi::ActionResult::default(),
        false,
    );
    let diagnostic = ToolDriver::run(&unmatched, &req).expect_err("the mismatch is typed");
    assert_eq!(
        diagnostic.code().raw(),
        REMOTE_REMOTE_WORKER_UNAVAILABLE,
        "the diagnostic rides HBR-1915: {diagnostic:?}"
    );
    assert_eq!(
        server.executed_by(),
        vec!["worker-matching".to_owned()],
        "the foreign and the unmatched workers never executed anything"
    );
}
