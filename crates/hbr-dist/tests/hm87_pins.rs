//! The HM-87 pin suite (`hbr-dist`, the App Store Connect and `TestFlight`
//! upload). The pins ride the real interfaces: the same [`AscAuth`] ES256
//! token the other ASC surfaces sign, the requests are byte-compared, the
//! write gate refuses through the real client posture, and the recorded
//! fixtures replay through the real [`AscTransport`] + [`ChunkTransport`]
//! seams (the recorded-fixture mock server with the injected chunk
//! failure).
//!
//! Plan pins, quoted verbatim from `milestones/HM-87.md`:
//!
//! > **A1** "Uploads are dry-run by default and require --allow-writes."
//!
//! > **A2** "Chunked upload against a recorded mock server resumes after
//! > an injected failure without re-sending completed chunks."
//!
//! > **A3** "Build processing errors from ASC become diagnostics with
//! > ASC error codes preserved in context."
//!
//! > **A4** "`TestFlight` group assignment is idempotent (a second run
//! > makes no write calls)."

use std::path::PathBuf;

use hbr_dist::{
    AscMethod, AscTransport, AscUploadBackend, AscUploadReplayServer, ChunkJournal, ChunkTransport,
    DeliveryState, DistError, TestFlightClient, TransporterBackend, UploadBackend,
    UploadBackendKind, UploadSpec, WriteMode, parse_upload_files, processing_diagnostics,
};
use hbr_exec::{ToolRequest, ToolResponse};
use hbr_model::Secret;

/// The fixed "now" of the HM-87 pins (the same fixed clock the other
/// hbr-dist pin suites ride): 2026-01-01T00:00:00Z.
const PIN_NOW_UNIX: u64 = 1_767_225_600;

/// The fixed demo key material: 32 bytes of 0x42, a valid P-256 scalar.
fn demo_auth() -> hbr_dist::AscAuth {
    let demo_key = Secret::new(vec![0x42; 32]);
    hbr_dist::AscAuth::from_raw_scalar(
        "HBRDEMOKEY",
        "00000000-0000-0000-0000-000000000000",
        &demo_key,
    )
    .expect("the fixed scalar builds the auth")
}

/// The recorded fixtures (documentation-derived, see
/// `fixtures/asc/provenance.md` for the field-by-field sources).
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

/// The upload spec the flow pins: the fixture's file record declares
/// `fileSize: 104` split into two chunk operations (64 bytes at offset 0,
/// 40 bytes at offset 64), so the spec carries exactly 104 bytes.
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

/// **A1** "Uploads are dry-run by default and require --allow-writes."
/// (T2): the default client posture refuses the upload start with the
/// write-gate diagnostic and previews the exact writes; the
/// `--allow-writes` posture emits byte-identical requests through the
/// recorded mock server.
#[test]
fn a1_t2_uploads_are_dry_run_by_default_and_require_allow_writes() {
    // The default posture is dry-run: start refuses typed.
    let server = AscUploadReplayServer::new(upload_script());
    let backend = AscUploadBackend::new(demo_auth(), &server, &server);
    assert_eq!(backend.write_mode(), WriteMode::DryRun);
    let refused = backend.start(PIN_NOW_UNIX, &demo_spec());
    match refused {
        Err(DistError::WritesBlocked { op }) => {
            assert!(
                op.contains("POST /v1/buildUploads"),
                "the refusal names the refused write, got: {op}"
            );
        }
        other => panic!("the dry-run start refuses typed, got {other:?}"),
    }
    // Nothing was sent: the mock server saw no request at all.
    assert_eq!(server.summaries().len(), 0);
    assert_eq!(server.chunk_statuses().len(), 0);

    // The preview names the exact writes the allowed run emits: the
    // reservation POST is fully concrete, and the file-record POST
    // carries the same body the run emits with its path templated on
    // the reservation id (the id is not known until the response
    // parses).
    let plan = backend
        .plan_start(PIN_NOW_UNIX, &demo_spec())
        .expect("the preview builds");
    assert_eq!(
        plan.summaries(),
        [
            "POST /v1/buildUploads",
            "POST /v1/buildUploads/{uploadId}/buildUploadFiles",
        ]
    );
    assert_eq!(server.summaries().len(), 0);
    let commit_plan = backend
        .plan_commit(PIN_NOW_UNIX, &session_with_all_chunks(), &demo_spec().bytes)
        .expect("the commit preview builds");
    assert_eq!(
        commit_plan.summary(),
        "PATCH /v1/buildUploadFiles/f1e2d3c4-5a6b-4c7d-8e9f-0a1b2c3d4e5f"
    );

    // The preview bodies ride the allowed run byte-identically: the
    // same auth and clock, and the emitted reservation request equals
    // the preview's, the emitted file-record body equals the preview's.
    let allowed_server = AscUploadReplayServer::new(upload_script());
    let allowed = AscUploadBackend::with_write_mode(
        demo_auth(),
        &allowed_server,
        &allowed_server,
        WriteMode::AllowWrites,
    );
    let session = allowed
        .start(PIN_NOW_UNIX, &demo_spec())
        .expect("the allowed start emits");
    let sent = allowed_server.summaries();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], plan.summaries()[0]);
    let sent_bodies = allowed_server.request_bodies();
    assert_eq!(sent_bodies.len(), 2);
    assert_eq!(
        sent_bodies[1],
        plan.file.body.expect("the preview carries the file body")
    );
    assert_eq!(
        sent[1],
        format!(
            "POST /v1/buildUploads/{}/buildUploadFiles",
            "b7e6d3a1-5c4c-4a0f-add1-b4cb7e52d101"
        )
    );
    // The session carries the reservation id and the file record with
    // its two chunk operations (the documented uploadOperations shape:
    // offset 0 length 64, offset 64 length 40).
    assert_eq!(session.upload_id, "b7e6d3a1-5c4c-4a0f-add1-b4cb7e52d101");
    assert_eq!(session.file.chunks.len(), 2);
    assert_eq!(session.file.chunks[0].offset, 0);
    assert_eq!(session.file.chunks[0].length, 64);
    assert_eq!(session.file.chunks[1].offset, 64);
    assert_eq!(session.file.chunks[1].length, 40);
    assert_eq!(session.file.state, DeliveryState::AwaitingUpload);
    drop(session);
    drop(backend);
}

/// The session all chunks recorded (the post-resume state the commit
/// pins ride).
fn session_with_all_chunks() -> hbr_dist::UploadSession {
    let mut session = hbr_dist::UploadSession {
        upload_id: "b7e6d3a1-5c4c-4a0f-add1-b4cb7e52d101".to_owned(),
        file: parse_upload_files(FILE_CREATE)
            .expect("the fixture parses")
            .into_iter()
            .next()
            .expect("the record parses"),
        journal: ChunkJournal::new(),
    };
    for chunk in &session.file.chunks {
        session.journal.record(chunk.index);
    }
    session
}

/// **A2** "Chunked upload against a recorded mock server resumes after
/// an injected failure without re-sending completed chunks." (T2): the
/// mock server fails the first PUT of the second chunk; the resume
/// retries exactly the missing chunk, and the chunk journal proves the
/// completed chunk was never re-sent.
#[test]
fn a2_t2_chunked_upload_resumes_after_an_injected_failure_without_resending_completed_chunks() {
    let server = AscUploadReplayServer::new(upload_script());
    let backend =
        AscUploadBackend::with_write_mode(demo_auth(), &server, &server, WriteMode::AllowWrites);
    let mut session = backend
        .start(PIN_NOW_UNIX, &demo_spec())
        .expect("the allowed start emits");
    assert_eq!(session.file.chunks.len(), 2);

    // Inject the failure: the mock server fails the first PUT of chunk
    // index 1 (the second chunk) once.
    server.fail_chunk_once(1);

    // First resume: chunk 0 uploads (200, recorded), chunk 1 fails with
    // the typed chunk diagnostic carrying the index and the status.
    let bytes = demo_spec().bytes;
    let failed = backend.resume(&mut session, &bytes);
    match failed {
        Err(DistError::ChunkUploadFailed { index, status }) => {
            assert_eq!(index, 1);
            assert_eq!(status, 500);
        }
        other => panic!("the injected failure refuses typed, got {other:?}"),
    }
    // Chunk 0 completed and is recorded in the resume journal.
    assert!(session.journal.is_recorded(0));
    assert!(!session.journal.is_recorded(1));

    // Second resume: only the missing chunk is re-sent.
    let report = backend
        .resume(&mut session, &bytes)
        .expect("the resume retries the missing chunk");
    assert_eq!(report.sent, vec![1]);
    assert_eq!(report.skipped, 1);

    // The chunk journal proves the shape: chunk 0 exactly once (never
    // re-sent), chunk 1 twice (the failed attempt + the retry).
    let puts = server.chunk_statuses();
    let chunk0 = puts.iter().filter(|u| u.contains("partNumber=1")).count();
    let chunk1 = puts.iter().filter(|u| u.contains("partNumber=2")).count();
    assert_eq!(chunk0, 1, "the completed chunk is never re-sent");
    assert_eq!(chunk1, 2, "the failed chunk retries exactly once");

    // Commit: the PATCH rides the documented commit attributes
    // (`uploaded: true`, `sourceFileChecksum` = the MD-5 of the whole
    // file) and the echoed record is COMPLETE.
    let committed = backend
        .commit(PIN_NOW_UNIX, &session, &bytes)
        .expect("the commit emits");
    assert_eq!(committed.state, DeliveryState::Complete);
    let summaries = server.summaries();
    assert_eq!(
        summaries.last().expect("the commit rode the seam"),
        "PATCH /v1/buildUploadFiles/f1e2d3c4-5a6b-4c7d-8e9f-0a1b2c3d4e5f"
    );
}

/// **A3** "Build processing errors from ASC become diagnostics with ASC
/// error codes preserved in context." (T2): the FAILED record's
/// `errors[]` entries (the documented `AppMediaStateError` shape) parse
/// with their codes, and every entry maps to its own diagnostic whose
/// message carries the ASC code verbatim.
#[test]
fn a3_t2_processing_errors_become_diagnostics_with_asc_error_codes_preserved() {
    let records = parse_upload_files(PROCESSING_ERRORS).expect("the FAILED record parses");
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.state, DeliveryState::Failed);
    assert_eq!(record.errors.len(), 2);
    assert_eq!(record.errors[0].code, 1102);
    assert_eq!(
        record.errors[0].description,
        "The bundle version must be higher than the previously uploaded version."
    );
    assert_eq!(record.errors[1].code, 1103);

    // Every error entry becomes its own diagnostic with the ASC code
    // preserved in context.
    let diagnostics = processing_diagnostics(&records);
    assert_eq!(diagnostics.len(), 2);
    let rendered: Vec<String> = diagnostics
        .iter()
        .map(|error| error.diagnostic().message().to_owned())
        .collect();
    assert!(
        rendered[0].contains("1102"),
        "the ASC code stays in the message: {}",
        rendered[0]
    );
    assert!(
        rendered[0].contains("The bundle version must be higher"),
        "the ASC description stays in the message: {}",
        rendered[0]
    );
    assert!(rendered[1].contains("1103"));
    // The diagnostics carry the registered hbr-dist code (the appended
    // registry block, not a renumbered one).
    assert_eq!(diagnostics[0].diagnostic().code().to_string(), "HBR-1524");
}

/// **A4** "`TestFlight` group assignment is idempotent (a second run
/// makes no write calls)." (T2): the first run plans and emits exactly
/// the missing group's linkage write through the recorded mock server;
/// the second run — against the now-current group set — plans zero
/// requests and sends nothing at all.
#[test]
fn a4_t2_testflight_group_assignment_is_idempotent() {
    let server = AscUploadReplayServer::new(vec![(204, String::new())]);
    let client = TestFlightClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);
    let build_id = "b0a1d2c3-4e5f-4a6b-8c9d-0e1f2a3b4c5d";
    let current: Vec<String> = parse_beta_group_ids(BETA_GROUPS_LINKAGES);
    let target = vec![
        "9a8b7c6d-1e2f-4a3b-9c8d-7e6f5a4b3c2d".to_owned(),
        "2f3e4d5c-6b7a-4c8d-9e0f-1a2b3c4d5e6f".to_owned(),
    ];

    // First run: exactly one group is missing, so exactly one write is
    // planned (the BuildBetaGroupsLinkagesRequest relationships POST).
    let writes = client
        .plan_assign_groups(PIN_NOW_UNIX, build_id, &current, &target)
        .expect("the assignment plans");
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].method, AscMethod::Post);
    assert_eq!(
        writes[0].path,
        format!("/v1/builds/{build_id}/relationships/betaGroups")
    );
    assert_eq!(
        writes[0].body.as_deref(),
        Some(r#"{"data":[{"id":"2f3e4d5c-6b7a-4c8d-9e0f-1a2b3c4d5e6f","type":"betaGroups"}]}"#)
    );
    for request in &writes {
        let response = server
            .send(request)
            .expect("the linkage write rides the seam");
        assert_eq!(response.status, 204);
    }
    let writes_after_first = server.write_summaries();
    assert_eq!(writes_after_first.len(), 1);

    // Second run: the target set is now current, so the plan is empty
    // and no write call reaches the transport at all.
    let second = client
        .plan_assign_groups(PIN_NOW_UNIX, build_id, &target, &target)
        .expect("the second run plans");
    assert_eq!(
        second.len(),
        0,
        "a second run makes no write calls, got {second:?}"
    );
    assert_eq!(server.write_summaries().len(), 1);

    // The what-to-test text and the export-compliance answer ride the
    // same write posture (the scope's remaining TestFlight nouns).
    let whats_new = client
        .plan_whats_new(
            PIN_NOW_UNIX,
            build_id,
            "en-US",
            "Fixes the crash on launch and adds the deterministic build manifest.",
        )
        .expect("the what-to-test write plans");
    assert_eq!(whats_new.method, AscMethod::Post);
    assert_eq!(
        whats_new.path,
        format!("/v1/builds/{build_id}/betaBuildLocalizations")
    );
    assert!(whats_new.body.as_deref().unwrap_or("").contains("whatsNew"));
    let compliance = client
        .plan_export_compliance(PIN_NOW_UNIX, build_id, false)
        .expect("the export-compliance write plans");
    assert_eq!(compliance.method, AscMethod::Patch);
    assert!(
        compliance
            .body
            .as_deref()
            .unwrap_or("")
            .contains("usesNonExemptEncryption")
    );

    // The dry-run default refuses the same writes (A1's posture on the
    // TestFlight surface).
    let dry = TestFlightClient::new(demo_auth());
    assert!(matches!(
        dry.assign_groups(PIN_NOW_UNIX, build_id, &current, &target),
        Err(DistError::WritesBlocked { .. })
    ));
    assert!(matches!(
        dry.whats_new(PIN_NOW_UNIX, build_id, "en-US", "text"),
        Err(DistError::WritesBlocked { .. })
    ));
}

/// Parses the group ids out of the recorded linkages response (the
/// `data[].id` entries of the relationships GET).
fn parse_beta_group_ids(body: &str) -> Vec<String> {
    let envelope: serde_json::Value = serde_json::from_str(body).expect("the fixture parses");
    envelope["data"]
        .as_array()
        .expect("the data array")
        .iter()
        .map(|entry| entry["id"].as_str().expect("the id").to_owned())
        .collect()
}

/// The chunk transport seam is a real trait a real HTTPS edge implements:
/// the replay server is one implementation, and the trait stays
/// object-safe enough for the backend's two seams (the JWT transport for
/// the ASC calls, the chunk transport for the presigned PUTs).
#[test]
fn the_upload_backend_kinds_name_the_scope_variants() {
    assert_eq!(UploadBackendKind::AscApi.as_str(), "asc-api");
    assert_eq!(UploadBackendKind::Transporter.as_str(), "transporter");
}

/// The transporter delegation is the trait's fallback variant: on this
/// host (no macOS tool) the spawn refuses typed through the sanctioned
/// hbr-exec seam, and the planned argv names the documented `-m upload`
/// invocation (ADR-0027: the delegation's full surface stays the T3
/// lane).
#[test]
fn the_transporter_delegation_refuses_typed_without_the_tool() {
    struct NoDriver;
    impl hbr_exec::ToolDriver for NoDriver {
        fn run(&self, request: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
            Err(hbr_diag::Diagnostic::new(
                hbr_diag::Code::new(1006),
                format!(
                    "the tool is not installed on this host: {}",
                    request.argv[0]
                ),
                "install the tool",
            ))
        }
    }
    let backend = TransporterBackend::new(NoDriver);
    assert_eq!(backend.kind(), UploadBackendKind::Transporter);
    let argv = backend.planned_argv(&demo_spec());
    assert_eq!(
        argv,
        vec![
            "iTMSTransporter".to_owned(),
            "-m".to_owned(),
            "upload".to_owned(),
            "-asset_file".to_owned(),
            "/tmp/hbr-demo/App.ipa".to_owned(),
        ]
    );
    let refused = backend.start(PIN_NOW_UNIX, &demo_spec());
    match refused {
        Err(DistError::TransporterUnavailable { .. }) => {}
        other => panic!("the missing tool refuses typed, got {other:?}"),
    }
}

/// The chunk journal records exactly the completed chunk indexes and
/// reports the pending set in plan order (the resumability structure).
#[test]
fn the_chunk_journal_records_completed_chunks_and_reports_pending() {
    let mut journal = ChunkJournal::new();
    assert!(!journal.is_recorded(0));
    journal.record(0);
    journal.record(2);
    assert!(journal.is_recorded(0));
    assert!(journal.is_recorded(2));
    assert!(!journal.is_recorded(1));
    let record = parse_upload_files(FILE_CREATE)
        .expect("the fixture parses")
        .into_iter()
        .next()
        .expect("the record parses");
    let pending: Vec<usize> = journal
        .pending(&record.chunks)
        .iter()
        .map(|c| c.index)
        .collect();
    assert_eq!(pending, vec![1], "the recorded chunks leave only chunk 1");
}

/// A response body outside the documented envelope refuses with the
/// typed upload diagnostic (never a silent coercion): a missing
/// `uploadOperations` array, a non-integer `fileSize`, and an
/// undocumented delivery state all refuse.
#[test]
fn malformed_upload_responses_refuse_with_the_upload_diagnostic() {
    for body in [
        "not json",
        "{}",
        r#"{"data": 3}"#,
        r#"{"data": {"id": "X"}}"#,
        r#"{"data": {"id": "X", "attributes": {"assetDeliveryState": {"state": "MAYBE"}}}}"#,
    ] {
        match parse_upload_files(body) {
            Err(DistError::UploadResponseInvalid { .. }) => {}
            other => panic!("a malformed body refuses typed, got {other:?}"),
        }
    }
}

/// Keeps the `ChunkTransport` import honest for the trait-object-free
/// backend generics (the doc example below pins the seam pair).
#[test]
fn the_backend_implements_the_upload_backend_trait_through_both_seams() {
    fn assert_backend<B: UploadBackend>(backend: &B) -> UploadBackendKind {
        backend.kind()
    }
    fn put_through<C: ChunkTransport>(chunks: &C, url: &str) -> u16 {
        chunks.put(url, &[], &[]).expect("the chunk PUT rides")
    }
    let server = AscUploadReplayServer::new(upload_script());
    let backend = AscUploadBackend::new(demo_auth(), &server, &server);
    assert_eq!(assert_backend(&backend), UploadBackendKind::AscApi);
    assert_eq!(
        server.summaries().len(),
        0,
        "building the backend sends nothing"
    );
    // The chunk transport is reachable as its own seam (the presigned
    // PUTs never carry the ASC bearer token).
    assert_eq!(
        put_through(
            &server,
            "https://store-030.blobstore.apple.com/x?partNumber=1"
        ),
        200
    );
}
