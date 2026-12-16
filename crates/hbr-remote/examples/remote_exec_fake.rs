//! The remote-execution demo (HM-99): a `ToolRequest` runs remotely
//! through the REAPI `Execution` lane against the fake executor (the
//! in-process reference server — a real tonic gRPC server on loopback),
//! the worker selection filters on the toolchain/SDK fingerprints, and
//! an executor failure falls back to the local driver with one journaled
//! reason (A3). Fakes on Linux by design: the real macOS workers are the
//! HM-129 row.

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_events::EventSink;
use hbr_exec::{RealDriver, ToolDriver, ToolRequest};
use hbr_remote::exec::RemoteExecutor;
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::runner::RemoteRunner;

/// A sink that prints the journal diagnostics the lane emits (the A3
/// fallback reason is one of them).
#[derive(Default)]
struct PrintSink;

impl EventSink for PrintSink {
    fn emit(&self, event: hbr_events::Event) {
        if let hbr_events::Event::Diagnostic { code, message, .. } = event {
            println!("journal {code}: {message}");
        }
    }
}

/// The demo's input scope (one source file) and its fingerprints — the
/// same scope the remote and the fallback runner lower.
fn inputs() -> BTreeMap<String, Vec<u8>> {
    let mut inputs = BTreeMap::new();
    let _ = inputs.insert("src/main.swift".to_owned(), b"print(1)".to_vec());
    inputs
}

fn fingerprints() -> hbr_toolchain::Fingerprints {
    hbr_toolchain::Fingerprints {
        toolchain: "toolchain-demo".to_owned(),
        sdk: Some("sdk-demo".to_owned()),
    }
}

fn main() {
    // The fake REAPI executor: a real tonic server on loopback with the
    // seeded action plan and one advertised worker.
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("backend connects"));
    let executor = Arc::new(RemoteExecutor::connect(server.addr(), "").expect("executor connects"));
    println!("executor connected at {}", server.addr());

    // The advertised pool: only a worker whose fingerprints match the
    // action's platform properties may take it (A2).
    let mut worker = BTreeMap::new();
    let _ = worker.insert(
        hbr_remote::exec::PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        "toolchain-demo".to_owned(),
    );
    let _ = worker.insert(
        hbr_remote::exec::PROPERTY_SDK_FINGERPRINT.to_owned(),
        "sdk-demo".to_owned(),
    );
    server.add_worker("demo-worker", worker);

    // The runner: the ToolDriver decorator lowering ToolRequests onto
    // the lane; the inputs ride the missing-only upload (A4).
    let runner = RemoteRunner::new(
        Arc::clone(&executor),
        Arc::clone(&backend),
        Arc::new(RealDriver::new()),
        Arc::new(PrintSink),
    )
    .with_inputs(inputs())
    .with_output_paths(vec!["out.o".to_owned()])
    .with_fingerprints(&fingerprints());

    // The remote half: the fake worker "executes" the action (the seeded
    // result), the runner converts the wire result into the seam's
    // response vocabulary (A1's equivalence shape).
    let request = ToolRequest::new(&["swiftc", "-c", "src/main.swift"], ".", "compile");
    let function = runner.digest_function();
    let digest = runner.action_spec(&request).action_digest(function);
    server.seed_execution(
        &digest.hash,
        reapi::ActionResult {
            exit_code: 0,
            stdout_raw: b"remote: compiled src/main.swift".to_vec(),
            execution_metadata: Some(reapi::ExecutedActionMetadata {
                worker: "demo-worker".to_owned(),
                ..reapi::ExecutedActionMetadata::default()
            }),
            ..reapi::ActionResult::default()
        },
        false,
    );
    let response = ToolDriver::run(&runner, &request).expect("the remote run completes");
    println!(
        "remote run: exit={} stdout={:?}",
        response.exit,
        String::from_utf8_lossy(&response.stdout)
    );
    assert_eq!(
        server.executed_by(),
        vec!["demo-worker".to_owned()],
        "the matching worker took the action"
    );
    println!("worker selection: demo-worker took the action (the fingerprints matched, A2)");

    // The fallback (A3): a fresh action FAILS on the executor — the
    // armed runner journals one HBR-1914 reason and the LOCAL driver
    // takes over through the real spawn seam.
    let fallback_runner = RemoteRunner::new(
        executor,
        backend,
        Arc::new(RealDriver::new()),
        Arc::new(PrintSink),
    )
    .with_inputs(inputs())
    .with_output_paths(vec!["out.o".to_owned()])
    .with_fingerprints(&fingerprints())
    .with_fallback(true);
    let fallback_request = ToolRequest::new(
        &["/bin/sh", "-c", "printf 'local: compiled'"],
        ".",
        "compile",
    );
    let fallback_digest = fallback_runner
        .action_spec(&fallback_request)
        .action_digest(function);
    server.fail_execution(
        &fallback_digest.hash,
        13,
        "the demo executor is out of workers",
    );
    let local =
        ToolDriver::run(&fallback_runner, &fallback_request).expect("the fallback runs locally");
    println!(
        "fallback run: exit={} stdout={:?} (the local driver took over)",
        local.exit,
        String::from_utf8_lossy(&local.stdout)
    );

    println!("HM-99 demo complete: the lane, the fingerprints and the fallback ran.");
}
