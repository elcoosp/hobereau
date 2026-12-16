//! HM-99 pin suite, slice c (the fallback and the goldens): the A3
//! local
//! fallback — the executor failure and the executor timeout fall back to
//! the local driver with ONE journaled `HBR-1914` reason when the
//! fallback is armed, else the typed refusal surfaces — and the
//! recorded wire fixtures (fixtures/remote/exec/, hand-encoded from the
//! vendored proto's field numbers, the HM-97 A5 witness pattern).

use std::sync::{Arc, Mutex};

use hbr_diag::Code;
use hbr_diag::codes::{REMOTE_REMOTE_EXEC_FAILED, REMOTE_REMOTE_FALLBACK_LOCAL};
use hbr_events::{Event, EventSink};
use hbr_exec::{RealDriver, ToolDriver, ToolRequest};
use hbr_remote::exec::RemoteExecutor;
use hbr_remote::grpc::{GrpcCasBackend, RetryPolicy};
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::runner::RemoteRunner;
use prost::Message as _;
use std::time::Duration;

/// A capture sink for journal-shape assertions (the HM-98 pattern): the
/// runner journals the A3 fallback reason through it.
#[derive(Default)]
struct CaptureSink {
    events: Mutex<Vec<Event>>,
}

impl EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.events.lock().expect("sink mutex").push(event);
    }
}

impl CaptureSink {
    fn diagnostics(&self) -> Vec<(String, String)> {
        self.events
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                Event::Diagnostic { code, message, .. } => Some((code.clone(), message.clone())),
                _ => None,
            })
            .collect()
    }
}

fn request() -> ToolRequest {
    ToolRequest::new(&["/bin/sh", "-c", "printf 'local-stdout'"], ".", "compile")
}

// HM-99 A3: "On executor failure or timeout the action falls back to
// local execution with a journaled reason when fallback is enabled,
// else fails with a typed diagnostic."
//
// The armed fallback: the seeded executor failure (a completed-with-
// status execution) triggers the local takeover — the returned
// `ToolResponse` is the REAL local run's, and the journal carries one
// `HBR-1914` reason naming the failure.
#[test]
fn the_executor_failure_falls_back_with_a_journaled_reason() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor = Arc::new(RemoteExecutor::connect(server.addr(), "").expect("executor connects"));
    let sink = Arc::new(CaptureSink::default());
    let runner = RemoteRunner::new(
        Arc::clone(&executor),
        Arc::clone(&backend),
        Arc::new(RealDriver::new()),
        Arc::clone(&sink) as Arc<dyn EventSink>,
    )
    .with_fallback(true);
    let function = backend.digest_function();

    let spec = runner.action_spec(&request());
    let digest = spec.action_digest(function);
    server.fail_execution(&digest.hash, 13, "the fake worker exploded");

    let response = ToolDriver::run(&runner, &request()).expect("the fallback runs locally");
    assert_eq!(response.exit, 0, "the local run takes over");
    assert_eq!(
        response.stdout, b"local-stdout",
        "the LOCAL result is returned"
    );

    let diagnostics = sink.diagnostics();
    assert_eq!(
        diagnostics.len(),
        1,
        "one journaled reason: {diagnostics:?}"
    );
    let (code, message) = &diagnostics[0];
    assert_eq!(
        Code::new(REMOTE_REMOTE_FALLBACK_LOCAL).raw(),
        REMOTE_REMOTE_FALLBACK_LOCAL,
        "the code constant rides the registry"
    );
    assert_eq!(code, "HBR-1914", "the fallback reason is HBR-1914");
    assert!(
        message.contains("the action fell back to local execution"),
        "the reason names the fallback: {message}"
    );
    assert!(
        message.contains("the remote execution failed"),
        "the reason carries the trigger: {message}"
    );
}

// HM-99 A3 (the timeout half): the executor stall exceeding the client
// deadline is the outage class — the armed fallback takes over with the
// journaled reason, the unarmed one surfaces the typed outage.
#[test]
fn the_executor_timeout_falls_back_with_a_journaled_reason() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor = Arc::new(
        RemoteExecutor::connect(server.addr(), "")
            .expect("executor connects")
            .with_policy(RetryPolicy {
                max_attempts: 1,
                initial_backoff: Duration::from_millis(5),
                max_backoff: Duration::from_millis(10),
                timeout: Duration::from_millis(200),
            }),
    );
    let sink = Arc::new(CaptureSink::default());
    let runner = RemoteRunner::new(
        Arc::clone(&executor),
        Arc::clone(&backend),
        Arc::new(RealDriver::new()),
        Arc::clone(&sink) as Arc<dyn EventSink>,
    )
    .with_fallback(true);
    let function = backend.digest_function();

    let spec = runner.action_spec(&request());
    let digest = spec.action_digest(function);
    server.seed_execution(&digest.hash, reapi::ActionResult::default(), false);
    // The gate fires per request in arrival order: the upload's two
    // CAS calls (the consult and the batch put) eat the first two
    // stalls, the third delays the executor's `Execute` past the
    // client's 200 ms deadline.
    server.stall_next(3, Duration::from_millis(1_500));

    let response = ToolDriver::run(&runner, &request()).expect("the fallback runs locally");
    assert_eq!(response.exit, 0, "the local run takes over");
    let diagnostics = sink.diagnostics();
    assert_eq!(diagnostics.len(), 1, "one journaled reason");
    assert_eq!(diagnostics[0].0, "HBR-1914");
    assert!(
        diagnostics[0].1.contains("deadline"),
        "the reason names the expired deadline: {diagnostics:?}"
    );
}

// HM-99 A3 (the else branch): with the fallback unarmed the executor
// failure fails with the typed `HBR-1913` diagnostic — the caller sees
// the refusal, never a silent local takeover.
#[test]
fn the_unarmed_fallback_fails_typed() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor = Arc::new(RemoteExecutor::connect(server.addr(), "").expect("executor connects"));
    let sink = Arc::new(CaptureSink::default());
    let runner = RemoteRunner::new(
        Arc::clone(&executor),
        Arc::clone(&backend),
        Arc::new(RealDriver::new()),
        Arc::clone(&sink) as Arc<dyn EventSink>,
    );
    let function = backend.digest_function();

    let spec = runner.action_spec(&request());
    let digest = spec.action_digest(function);
    server.fail_execution(&digest.hash, 13, "the fake worker exploded");

    let diagnostic = ToolDriver::run(&runner, &request()).expect_err("the failure is typed");
    assert_eq!(
        diagnostic.code().raw(),
        REMOTE_REMOTE_EXEC_FAILED,
        "the typed diagnostic rides HBR-1913: {diagnostic:?}"
    );
    assert!(
        sink.diagnostics().is_empty(),
        "the unarmed fallback journals nothing"
    );
}

// HM-99 A5 half (the scope's T2 goldens): the recorded wire fixtures
// (fixtures/remote/exec/) decode into the generated vocabulary, assert
// the field semantics, and the lowering's own encoding is byte-equal —
// the independent witness, not this codebase's serialization.
#[test]
fn the_wire_fixtures_decode_and_round_trip() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/remote/exec");

    // The lowered Command: sorted env, the declared outputs, the
    // fingerprint platform properties sorted by name.
    let raw = std::fs::read_to_string(dir.join("command-request.json"))
        .expect("the recorded command fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded: Vec<u8> = doc["recorded_bytes"]
        .as_array()
        .expect("the byte array")
        .iter()
        .map(|byte| {
            u8::try_from(byte.as_u64().expect("a byte")).expect("the fixture bytes are u8 values")
        })
        .collect();
    let command = reapi::Command::decode(recorded.as_slice())
        .expect("the canonical bytes decode into the generated vocabulary");
    assert_eq!(
        command.arguments,
        vec!["swiftc", "-c", "main.swift"],
        "the argv rides field 1"
    );
    let properties: Vec<(String, String)> = command
        .platform
        .expect("the platform carries the fingerprints")
        .properties
        .into_iter()
        .map(|property| (property.name, property.value))
        .collect();
    assert_eq!(
        properties,
        vec![
            ("hbr.sdk-fingerprint".to_owned(), "sdk-fp-1".to_owned()),
            (
                "hbr.toolchain-fingerprint".to_owned(),
                "toolchain-fp-1".to_owned()
            ),
        ],
        "the fingerprints ride Command.platform sorted by name"
    );

    let spec = hbr_remote::action::ActionSpec {
        argv: vec![
            "swiftc".to_owned(),
            "-c".to_owned(),
            "main.swift".to_owned(),
        ],
        env: vec![("HBR_TEST".to_owned(), "1".to_owned())],
        working_directory: "src".to_owned(),
        output_paths: vec!["out.o".to_owned()],
        platform: vec![
            ("hbr.sdk-fingerprint".to_owned(), "sdk-fp-1".to_owned()),
            (
                "hbr.toolchain-fingerprint".to_owned(),
                "toolchain-fp-1".to_owned(),
            ),
        ],
        ..hbr_remote::action::ActionSpec::default()
    };
    assert_eq!(
        spec.command_bytes(),
        recorded,
        "the lowering's own encoding is byte-equal with the witness"
    );

    // The completion: a done Operation whose response Any carries the
    // ExecuteResponse (the cached result with the inline stdout).
    let raw = std::fs::read_to_string(dir.join("execute-operation.json"))
        .expect("the recorded operation fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded: Vec<u8> = doc["recorded_bytes"]
        .as_array()
        .expect("the byte array")
        .iter()
        .map(|byte| {
            u8::try_from(byte.as_u64().expect("a byte")).expect("the fixture bytes are u8 values")
        })
        .collect();
    let operation = hbr_remote::reapi::google::longrunning::Operation::decode(recorded.as_slice())
        .expect("the canonical bytes decode into the generated vocabulary");
    assert!(operation.done, "the completion is done");
    let hbr_remote::reapi::google::longrunning::operation::Result::Response(any) =
        operation.result.expect("the completion carries a result")
    else {
        panic!("the completion carries a response Any");
    };
    assert!(
        any.type_url
            .ends_with("build.bazel.remote.execution.v2.ExecuteResponse"),
        "the Any names the ExecuteResponse"
    );
    let response =
        reapi::ExecuteResponse::decode(any.value.as_slice()).expect("the ExecuteResponse decodes");
    assert!(
        response.cached_result,
        "the result came from the action cache"
    );
    let result = response.result.expect("the cached result is present");
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout_raw, b"remote-stdout");

    let rebuilt = hbr_remote::reapi::google::longrunning::Operation {
        name: "operations/test-action".to_owned(),
        done: true,
        metadata: None,
        result: Some(
            hbr_remote::reapi::google::longrunning::operation::Result::Response(prost_types::Any {
                type_url: "type.googleapis.com/build.bazel.remote.execution.v2.ExecuteResponse"
                    .to_owned(),
                value: reapi::ExecuteResponse {
                    result: Some(reapi::ActionResult {
                        stdout_raw: b"remote-stdout".to_vec(),
                        ..reapi::ActionResult::default()
                    }),
                    cached_result: true,
                    ..reapi::ExecuteResponse::default()
                }
                .encode_to_vec(),
            }),
        ),
    };
    assert_eq!(
        rebuilt.encode_to_vec(),
        recorded,
        "the vocabulary's own encoding is byte-equal with the witness"
    );
}
