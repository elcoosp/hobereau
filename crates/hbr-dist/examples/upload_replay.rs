//! The HM-87 runnable demo: the full App Store Connect upload flow
//! against the recorded-fixture mock server — the dry-run refusal and
//! preview, the reservation and file-record creation, the chunked
//! upload with the injected chunk failure and the resume that re-sends
//! only the missing part, the commit with the whole-file checksum, the
//! processing poll whose errors map to diagnostics with the ASC codes
//! preserved, and the idempotent `TestFlight` group assignment. Uses
//! fakes on Linux (the recorded fixtures); the real HTTPS edges (the
//! ASC JWT calls and the presigned chunk PUTs) ride the T3 lane with
//! credentials, the transporter delegation the macOS lane.
//!
//! Run: `cargo run -p hbr-dist --example upload_replay`.

use std::path::PathBuf;

use hbr_dist::{
    AscTransport, AscUploadBackend, AscUploadReplayServer, DistError, TestFlightClient,
    TransporterBackend, UploadBackend, UploadSpec, WriteMode, parse_upload_files,
    processing_diagnostics,
};
use hbr_model::Secret;

/// The fixed demo clock (the pin suites' fixed "now").
const DEMO_NOW_UNIX: u64 = 1_767_225_600;

/// The recorded fixtures (documentation-derived, see
/// `fixtures/asc/provenance.md`).
const BUILD_UPLOAD_CREATE: &str =
    include_str!("../../../fixtures/asc/build-upload-create-response.json");
const FILE_CREATE: &str =
    include_str!("../../../fixtures/asc/build-upload-file-create-response.json");
const COMMIT_RESPONSE: &str =
    include_str!("../../../fixtures/asc/build-upload-file-commit-response.json");
const PROCESSING_ERRORS: &str =
    include_str!("../../../fixtures/asc/build-upload-processing-error-response.json");
const BETA_GROUPS_LINKAGES: &str =
    include_str!("../../../fixtures/asc/beta-groups-linkages-response.json");

/// The demo key: 32 bytes of 0x42 (a valid P-256 scalar; the same ASC
/// key the other surfaces sign).
fn demo_auth() -> hbr_dist::AscAuth {
    let demo_key = Secret::new(vec![0x42; 32]);
    hbr_dist::AscAuth::from_raw_scalar(
        "HBRDEMOKEY",
        "00000000-0000-0000-0000-000000000000",
        &demo_key,
    )
    .expect("the fixed scalar builds the auth")
}

/// The upload spec the demo drives: 104 bytes matching the fixture's
/// two chunk operations (64 at offset 0, 40 at offset 64).
fn demo_spec() -> UploadSpec {
    UploadSpec {
        file_name: "App.ipa".to_owned(),
        platform: "IOS".to_owned(),
        bytes: vec![0xAB; 104],
        asset_path: PathBuf::from("/tmp/hbr-demo/App.ipa"),
    }
}

/// The scripted JWT-transport responses: the reservation, the file
/// record, the commit echo.
fn upload_script() -> Vec<(u16, String)> {
    vec![
        (201, BUILD_UPLOAD_CREATE.to_owned()),
        (201, FILE_CREATE.to_owned()),
        (200, COMMIT_RESPONSE.to_owned()),
    ]
}

/// Stage 0 — the backend trait's two variants (the scope names both): the
/// `AscApi` backend is ADR-0027's go; the transporter delegation is the
/// fallback and refuses typed on a host without the tool.
fn transporter_demo() {
    let transporter = TransporterBackend::new(hbr_exec::RealDriver::new());
    println!("backend variants: asc-api / transporter");
    match transporter.start(DEMO_NOW_UNIX, &demo_spec()) {
        Err(error @ DistError::TransporterUnavailable { .. }) => {
            let diagnostic = error.diagnostic();
            println!(
                "transporter: {} ({})",
                diagnostic.message(),
                diagnostic.code()
            );
        }
        _ => println!("transporter: the tool ran (unexpected on this host)"),
    }
}

/// Stage 1 — the dry-run posture (A1): the default backend refuses the upload
/// start with `HBR-1503` and the preview names the exact writes.
fn dry_run_demo(server: &AscUploadReplayServer) {
    let dry = AscUploadBackend::new(demo_auth(), server, server);
    match dry.start(DEMO_NOW_UNIX, &demo_spec()) {
        Err(error @ DistError::WritesBlocked { .. }) => {
            let diagnostic = error.diagnostic();
            println!("dry-run: {} ({})", diagnostic.message(), diagnostic.code());
        }
        _ => unreachable!("the demo spec is valid, the posture is dry-run"),
    }
    let plan = dry
        .plan_start(DEMO_NOW_UNIX, &demo_spec())
        .expect("the preview builds");
    for summary in plan.summaries() {
        println!("preview: {summary}");
    }
}

/// Stage 2 — the allowed run: reservation, file record, chunked upload with
/// the injected failure, resume, commit, and the processing poll
/// (A2/A3).
fn upload_demo(server: &AscUploadReplayServer) {
    let allowed =
        AscUploadBackend::with_write_mode(demo_auth(), server, server, WriteMode::AllowWrites);
    let mut session = allowed
        .start(DEMO_NOW_UNIX, &demo_spec())
        .expect("the allowed run emits");
    println!(
        "session: upload {} with {} chunk operations",
        session.upload_id,
        session.file.chunks.len()
    );

    // The injected failure: the first PUT of chunk 1 fails; the resume
    // retries exactly that chunk (A2 — no completed chunk re-sent).
    server.fail_chunk_once(1);
    let bytes = demo_spec().bytes;
    match allowed.resume(&mut session, &bytes) {
        Err(error @ DistError::ChunkUploadFailed { .. }) => {
            let diagnostic = error.diagnostic();
            println!(
                "chunk failure: {} ({})",
                diagnostic.message(),
                diagnostic.code()
            );
        }
        other => unreachable!("the injected failure refuses, got {other:?}"),
    }
    let report = allowed
        .resume(&mut session, &bytes)
        .expect("the resume retries the missing chunk");
    println!(
        "resume: sent chunk(s) {:?}, skipped {} completed",
        report.sent, report.skipped
    );

    // The commit: the documented PATCH with the whole-file checksum.
    let committed = allowed
        .commit(DEMO_NOW_UNIX, &session, &bytes)
        .expect("the commit emits");
    println!(
        "commit: file {} reached {:?}",
        committed.id, committed.state
    );

    // The processing poll: a FAILED record's errors become diagnostics
    // with the ASC codes preserved (A3).
    let failing = parse_upload_files(PROCESSING_ERRORS).expect("the FAILED record parses");
    for error in processing_diagnostics(&failing) {
        let diagnostic = error.diagnostic();
        println!(
            "processing: {} ({})",
            diagnostic.message(),
            diagnostic.code()
        );
    }
}

/// Stage 3 — the `TestFlight` half: the idempotent group assignment (A4) — the
/// first run writes the one missing group's linkage, the second run
/// makes no write calls at all — plus the what-to-test and
/// export-compliance write plans.
fn testflight_demo() {
    let flight_server = AscUploadReplayServer::new(vec![(204, String::new())]);
    let flight = TestFlightClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);
    let build_id = "b0a1d2c3-4e5f-4a6b-8c9d-0e1f2a3b4c5d";
    let current: Vec<String> = {
        let envelope: serde_json::Value =
            serde_json::from_str(BETA_GROUPS_LINKAGES).expect("the fixture parses");
        envelope["data"]
            .as_array()
            .expect("the data array")
            .iter()
            .map(|entry| entry["id"].as_str().expect("the id").to_owned())
            .collect()
    };
    let target = vec![
        "9a8b7c6d-1e2f-4a3b-9c8d-7e6f5a4b3c2d".to_owned(),
        "2f3e4d5c-6b7a-4c8d-9e0f-1a2b3c4d5e6f".to_owned(),
    ];
    let first = flight
        .assign_groups(DEMO_NOW_UNIX, build_id, &current, &target)
        .expect("the first assignment plans");
    for request in &first {
        let response = flight_server.send(request).expect("the write rides");
        println!("assign: {} -> {}", request.summary(), response.status);
    }
    let second = flight
        .assign_groups(DEMO_NOW_UNIX, build_id, &target, &target)
        .expect("the second run plans");
    println!("second run: {} write calls (idempotent)", second.len());
    let whats_new = flight
        .plan_whats_new(
            DEMO_NOW_UNIX,
            build_id,
            "en-US",
            "Fixes the crash on launch and adds the deterministic build manifest.",
        )
        .expect("the what-to-test write plans");
    println!("whats-new: {}", whats_new.summary());
    let compliance = flight
        .plan_export_compliance(DEMO_NOW_UNIX, build_id, false)
        .expect("the export-compliance write plans");
    println!("compliance: {}", compliance.summary());
}

fn main() {
    transporter_demo();
    let server = AscUploadReplayServer::new(upload_script());
    dry_run_demo(&server);
    upload_demo(&server);
    testflight_demo();
}
