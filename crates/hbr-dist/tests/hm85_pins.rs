//! The HM-85 slice-a pin suite (`hbr-dist`, the Notary API client). The
//! pins ride the real interfaces: the same [`AscAuth`] ES256 token the
//! App Store Connect client signs (Apple documents one key for both
//! services), the requests are byte-compared, the write gate refuses
//! through the real client posture, and the recorded fixtures replay
//! through the real [`NotaryTransport`] seam (the recorded-fixture mock
//! server).
//!
//! Plan pins, quoted verbatim from `milestones/HM-85.md`:
//!
//! > **A1** "The Notary API client submits, polls and fetches logs
//! > against a recorded-fixture mock server; every status maps to a
//! > typed outcome."
//!
//! > **A3** "Uploads and other write operations are dry-run by default
//! > and require --allow-writes."

use hbr_dist::{
    AscAuth, AscMethod, DistError, NotaryIssueSeverity, NotaryReplayServer, NotarySubmissionSpec,
    NotarySubmissionStatus, NotaryTransport, StaplerDelegate, WriteMode, issue_diagnostics,
    parse_error_response, parse_log_url_response, parse_notary_log, parse_status_response,
    parse_submission_response,
};
use hbr_model::Secret;

/// The fixed "now" of the HM-85 pins (the same fixed clock the other
/// hbr-dist pin suites ride): 2026-01-01T00:00:00Z.
const PIN_NOW_UNIX: u64 = 1_767_225_600;

/// The fixed demo key material: 32 bytes of 0x42, a valid P-256 scalar.
/// The bytes never print (the auth debug shape hides them, HM-79 A5).
fn demo_auth() -> AscAuth {
    let demo_key = Secret::new(vec![0x42; 32]);
    AscAuth::from_raw_scalar(
        "HBRDEMOKEY",
        "00000000-0000-0000-0000-000000000000",
        &demo_key,
    )
    .expect("the fixed scalar builds the auth")
}

/// The recorded fixtures (documentation-derived, see
/// `fixtures/notary/provenance.md` for the field-by-field sources).
const SUBMIT_RESPONSE: &str = include_str!("../../../fixtures/notary/submit-response.json");
const STATUS_IN_PROGRESS: &str = include_str!("../../../fixtures/notary/status-in-progress.json");
const STATUS_ACCEPTED: &str = include_str!("../../../fixtures/notary/status-accepted.json");
const LOG_URL_RESPONSE: &str = include_str!("../../../fixtures/notary/log-url-response.json");
const ERROR_RESPONSE: &str = include_str!("../../../fixtures/notary/error-response.json");

/// The submission spec the flow pins: the file name (with its archive
/// extension) and the SHA-256 of the exact bytes that ride the upload.
fn demo_spec() -> NotarySubmissionSpec {
    NotarySubmissionSpec {
        submission_name: "OvernightTextEditor_11.6.8.zip".to_owned(),
        sha256: "3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59729b".to_owned(),
        notification_targets: Vec::new(),
    }
}

/// **A1** "The Notary API client submits, polls and fetches logs against
/// a recorded-fixture mock server; every status maps to a typed
/// outcome." (T2): the full submit → poll → log-URL flow rides the real
/// [`NotaryTransport`] seam backed by the recorded fixtures; the submit
/// response yields the submission id plus the S3 upload credentials as a
/// [`Secret`]; the polling sequence maps `In Progress` then `Accepted`
/// to their typed outcomes.
#[test]
fn a1_t2_the_notary_client_submits_polls_and_fetches_logs_against_a_recorded_fixture_mock_server() {
    let server = NotaryReplayServer::new(vec![
        (201, SUBMIT_RESPONSE.to_owned()),
        (200, STATUS_IN_PROGRESS.to_owned()),
        (200, STATUS_ACCEPTED.to_owned()),
        (200, LOG_URL_RESPONSE.to_owned()),
    ]);
    let client = hbr_dist::NotaryClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);

    // Submit: POST /v2/submissions through the seam; the response parses
    // into the typed submission (id + upload credentials).
    let request = client
        .submit(PIN_NOW_UNIX, &demo_spec())
        .expect("the allowed posture emits the submit");
    assert_eq!(request.method, AscMethod::Post);
    assert_eq!(request.path, "/v2/submissions");
    let response = server.send(&request).expect("the mock serves the submit");
    let submission =
        parse_submission_response(&response.body).expect("the recorded submit response parses");
    assert_eq!(submission.id, "11112222-3333-4444-5555-666677778888");
    let credentials = submission.upload.expose();
    assert_eq!(credentials.aws_access_key_id, "AKIAIOSFODNN7EXAMPLE");
    assert_eq!(credentials.bucket, "notaryuploads-prod");
    assert!(credentials.aws_secret_access_key.len() > 8);

    // Poll: GET /v2/submissions/{id}; the documented statuses map to
    // their typed outcomes in sequence.
    let poll = client
        .status(PIN_NOW_UNIX, &submission.id)
        .expect("the poll builds");
    assert_eq!(poll.method, AscMethod::Get);
    assert_eq!(
        poll.path,
        "/v2/submissions/11112222-3333-4444-5555-666677778888"
    );
    let first = server.send(&poll).expect("the mock serves the poll");
    let status = parse_status_response(&first.body).expect("the in-progress fixture parses");
    assert_eq!(status.status, NotarySubmissionStatus::InProgress);
    assert_eq!(
        status.name.as_deref(),
        Some("OvernightTextEditor_11.6.8.zip")
    );
    let second = server.send(&poll).expect("the mock serves the poll again");
    let status = parse_status_response(&second.body).expect("the accepted fixture parses");
    assert_eq!(status.status, NotarySubmissionStatus::Accepted);

    // Fetch the log URL: GET /v2/submissions/{id}/logs.
    let logs = client
        .log_url(PIN_NOW_UNIX, &submission.id)
        .expect("the log fetch builds");
    assert_eq!(logs.method, AscMethod::Get);
    assert_eq!(
        logs.path,
        "/v2/submissions/11112222-3333-4444-5555-666677778888/logs"
    );
    let response = server.send(&logs).expect("the mock serves the log fetch");
    let url = parse_log_url_response(&response.body).expect("the log-url fixture parses");
    assert!(url.starts_with("https://"));

    // The mock server saw exactly the recorded flow, in order, and the
    // summaries never carry the bearer token.
    let summaries = server.summaries();
    assert_eq!(summaries.len(), 4);
    assert_eq!(summaries[0], "POST /v2/submissions");
    assert_eq!(
        summaries[1],
        "GET /v2/submissions/11112222-3333-4444-5555-666677778888"
    );
    for summary in &summaries {
        assert!(!summary.contains("Bearer"), "no token in {summary}");
        assert!(!summary.contains("ey"), "no JWT segment in {summary}");
    }
}

/// **A1** (T2, the typed-outcome table): every documented status string
/// maps to its typed outcome, and an undocumented status string refuses
/// with the typed notary-response diagnostic naming the value.
#[test]
fn a1_t2_every_documented_status_maps_to_a_typed_outcome() {
    for (wire, expected) in [
        ("In Progress", NotarySubmissionStatus::InProgress),
        ("Accepted", NotarySubmissionStatus::Accepted),
        ("Rejected", NotarySubmissionStatus::Rejected),
        ("Invalid", NotarySubmissionStatus::Invalid),
    ] {
        let body = format!(
            r#"{{"data": {{"id": "X", "type": "submissions", "attributes": {{"status": "{wire}"}}}}, "meta": {{}}}}"#
        );
        let status = parse_status_response(&body).expect("the documented status parses");
        assert_eq!(status.status, expected, "{wire} maps to its outcome");
    }
    let body = r#"{"data": {"id": "X", "type": "submissions", "attributes": {"status": "Queued"}}, "meta": {}}"#;
    match parse_status_response(body) {
        Err(DistError::NotaryResponseInvalid { detail }) => {
            assert!(detail.contains("Queued"), "the detail names the value");
        }
        other => panic!("an undocumented status refuses typed, got {other:?}"),
    }
}

/// **A1** (T2, the service-error half): a non-2xx body parses into the
/// typed notary service error (name, description, labels) instead of an
/// untyped string.
#[test]
fn a1_t2_the_notary_service_error_body_parses_typed() {
    let error = parse_error_response(ERROR_RESPONSE).expect("the error fixture parses");
    assert_eq!(error.name, "resourceNotFound");
    assert_eq!(error.description, "The requested resource was not found.");
    assert_eq!(error.labels, vec!["INVALID_SUBMISSION_ID"]);
}

/// **A3** "Uploads and other write operations are dry-run by default and
/// require --allow-writes." (T2): the default posture is dry-run — the
/// submission (the upload-credential operation) refuses with the
/// `HBR-1503` diagnostic; `plan_submit` previews the exact request; the
/// `--allow-writes` posture emits byte-identically; the reads never gate.
#[test]
fn a3_t2_uploads_and_other_write_operations_are_dry_run_by_default_and_require_allow_writes() {
    // The default posture is dry-run.
    let client = hbr_dist::NotaryClient::new(demo_auth());
    assert_eq!(client.write_mode(), WriteMode::DryRun);

    // The submission is a write: it refuses through the real posture.
    let refused = client
        .submit(PIN_NOW_UNIX, &demo_spec())
        .expect_err("the dry-run posture refuses the submission");
    match &refused {
        DistError::WritesBlocked { op } => {
            assert!(
                op.contains("POST /v2/submissions"),
                "the op names the write"
            );
        }
        other => panic!("the dry-run refusal is WritesBlocked, got {other:?}"),
    }
    let diagnostic = refused.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-1503");

    // The preview builds the exact request the allowed posture emits.
    let preview = client
        .plan_submit(PIN_NOW_UNIX, &demo_spec())
        .expect("the preview builds in the dry-run posture");
    let allowed = hbr_dist::NotaryClient::with_write_mode(demo_auth(), WriteMode::AllowWrites)
        .submit(PIN_NOW_UNIX, &demo_spec())
        .expect("the allowed posture emits");
    assert_eq!(preview, allowed, "the preview is byte-identical");
    assert_eq!(
        preview.url(),
        "https://appstoreconnect.apple.com/notary/v2/submissions"
    );

    // Reads never gate: status and log fetches build in the dry-run
    // posture.
    assert!(client.status(PIN_NOW_UNIX, "SUB-1").is_ok());
    assert!(client.log_url(PIN_NOW_UNIX, "SUB-1").is_ok());
}

/// **A1** (T2, request hygiene): the submit body carries the documented
/// keys (`submissionName`, `sha256`) with the optional notifications
/// array, and a spec whose SHA-256 is not 64 hexadecimal digits refuses
/// with the request diagnostic.
#[test]
fn a1_t2_the_submit_body_carries_the_documented_keys_and_validates_the_sha256() {
    let client = hbr_dist::NotaryClient::new(demo_auth());
    let request = client
        .plan_submit(PIN_NOW_UNIX, &demo_spec())
        .expect("the spec builds");
    let body = request.body.expect("the submit carries a body");
    let json: serde_json::Value = serde_json::from_str(&body).expect("the body is JSON");
    assert_eq!(
        json.get("submissionName")
            .and_then(serde_json::Value::as_str),
        Some("OvernightTextEditor_11.6.8.zip")
    );
    assert_eq!(
        json.get("sha256").and_then(serde_json::Value::as_str),
        Some("3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59729b")
    );
    assert!(json.get("notifications").is_none(), "no targets, no key");

    let with_targets = NotarySubmissionSpec {
        notification_targets: vec!["https://hooks.example/hobereau".to_owned()],
        ..demo_spec()
    };
    let request = client
        .plan_submit(PIN_NOW_UNIX, &with_targets)
        .expect("the notification spec builds");
    let json: serde_json::Value =
        serde_json::from_str(&request.body.expect("a body")).expect("JSON");
    assert_eq!(
        json.get("notifications")
            .and_then(serde_json::Value::as_array),
        Some(&vec![serde_json::json!({
            "target": "https://hooks.example/hobereau"
        })]),
        "the targets ride the documented notifications array",
    );

    let bad_sha = NotarySubmissionSpec {
        sha256: "not-a-digest".to_owned(),
        ..demo_spec()
    };
    match client.plan_submit(PIN_NOW_UNIX, &bad_sha) {
        Err(DistError::RequestInvalid { detail }) => {
            assert!(detail.contains("sha256"), "the detail names the field");
        }
        other => panic!("a malformed digest refuses typed, got {other:?}"),
    }
}

/// **A1** (T2, the credential contract): the S3 upload credentials ride
/// the HM-79 `Secret` — the submission's `Debug` output never carries
/// them, and the credentials zeroize on drop (the type contract).
#[test]
fn a1_t2_the_upload_credentials_ride_the_hm79_secret_contract() {
    let client = hbr_dist::NotaryClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);
    let request = client
        .submit(PIN_NOW_UNIX, &demo_spec())
        .expect("the allowed posture emits");
    let server = NotaryReplayServer::new(vec![(201, SUBMIT_RESPONSE.to_owned())]);
    let response = server.send(&request).expect("the mock serves the submit");
    let submission = parse_submission_response(&response.body).expect("parses");
    let rendered = format!("{submission:?}");
    assert!(
        !rendered.contains("wJalrXUtnFEMI"),
        "the secret access key never debug-prints"
    );
    assert!(
        !rendered.contains("AKIAIOSFODNN7EXAMPLE"),
        "the access key id never debug-prints"
    );
}

/// The recorded notarization log (fetched by the `developerLogUrl`).
const NOTARIZATION_LOG: &str = include_str!("../../../fixtures/notary/notarization-log.json");

/// **A2** "Invalid notarization logs become HBR diagnostics per issue
/// (path, message, severity, doc URL)." (T2): the recorded Rejected log
/// parses into typed issues — every issue carries its path, message,
/// severity and doc URL — and each issue maps to its own `HBR-1510`
/// diagnostic carrying the same four fields.
#[test]
fn a2_t2_invalid_notarization_logs_become_hbr_diagnostics_per_issue() {
    let log = parse_notary_log(NOTARIZATION_LOG).expect("the recorded log parses");
    assert_eq!(log.status.as_deref(), Some("Rejected"));
    assert_eq!(log.issues.len(), 2, "the log enumerates its issues");

    let first = &log.issues[0];
    assert_eq!(first.severity, NotaryIssueSeverity::Error);
    assert_eq!(
        first.path.as_deref(),
        Some("OvernightTextEditor.app/Contents/Resources/OvernightTextEditorHelper")
    );
    assert!(first.message.contains("get-task-allow"));
    assert_eq!(
        first.doc_url.as_deref(),
        Some("https://developer.apple.com/documentation/security/hardened_runtime")
    );
    let second = &log.issues[1];
    assert_eq!(second.severity, NotaryIssueSeverity::Warning);

    let diagnostics = issue_diagnostics(&log);
    assert_eq!(diagnostics.len(), 2, "one diagnostic per issue");
    for (diagnostic, issue) in diagnostics.iter().zip(&log.issues) {
        assert_eq!(diagnostic.code().to_string(), "HBR-1510");
        let text = diagnostic.message();
        assert!(text.contains(issue.severity.as_str()), "severity in {text}");
        if let Some(path) = &issue.path {
            assert!(text.contains(path), "path in {text}");
        }
        assert!(text.contains(&issue.message), "message in {text}");
        if let Some(doc_url) = &issue.doc_url {
            assert!(text.contains(doc_url), "doc URL in {text}");
        }
    }
}

/// **A2** (T2, the refusal half): a body that is not the documented
/// notarization log shape — unparseable JSON, no issues array, an
/// undocumented severity — refuses with the typed `HBR-1511`
/// diagnostic.
#[test]
fn a2_t2_logs_outside_the_documented_shape_refuse_typed() {
    for body in [
        "not json",
        r#"{"issues": 3}"#,
        r#"{"issues": [{"severity": "fatal", "message": "m"}]}"#,
        r#"{"issues": [{"severity": "error"}]}"#,
    ] {
        match parse_notary_log(body) {
            Err(DistError::NotaryLogUnreadable { detail }) => {
                assert_ne!(detail, String::new());
            }
            other => panic!("a non-log body refuses typed, got {other:?}"),
        }
    }
    let diagnostic = parse_notary_log("not json")
        .expect_err("refuses")
        .diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-1511");
}

/// **A2** (T2, the accepted-log half): an Accepted log carries no
/// issues, so no diagnostics — the same reader answers both outcomes
/// (the guide: always check the log, even on success, for warnings).
#[test]
fn a2_t2_an_accepted_log_yields_no_issue_diagnostics() {
    let body = r#"{"logFormatVersion": 1, "status": "Accepted", "issues": [],
                    "ticketContents": [{"path": "App.app", "digestAlgorithm": "SHA-256",
                    "cdhash": "abc", "arch": null}]}"#;
    let log = parse_notary_log(body).expect("the accepted log parses");
    assert_eq!(log.issues, Vec::new());
    assert_eq!(issue_diagnostics(&log).len(), 0);
    assert_eq!(log.ticket_contents.len(), 1);
    assert_eq!(log.ticket_contents[0].path, "App.app");
    assert_eq!(
        log.ticket_contents[0].digest_algorithm.as_deref(),
        Some("SHA-256")
    );
    assert_eq!(log.ticket_contents[0].arch, None);
}

/// The scripted tool driver the staple pins ride: canned
/// [`ToolResponse`]s in order (the T2 `FakeDriver`; the real spawn rides
/// the macOS lane).
struct ScriptedDriver {
    responses: std::sync::Mutex<
        std::collections::VecDeque<Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic>>,
    >,
}

impl ScriptedDriver {
    fn ok(exit: i32, stdout: &str, stderr: &str) -> Self {
        Self::one(Ok(hbr_exec::ToolResponse {
            exit,
            signal: None,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            dur: std::time::Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        }))
    }

    fn one(result: Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic>) -> Self {
        Self {
            responses: std::sync::Mutex::new(std::collections::VecDeque::from([result])),
        }
    }
}

impl hbr_exec::ToolDriver for ScriptedDriver {
    fn run(
        &self,
        req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        assert_eq!(req.argv.first().map(String::as_str), Some("xcrun"));
        assert_eq!(req.argv.get(1).map(String::as_str), Some("stapler"));
        assert!(
            req.argv.iter().all(|a| !a.contains("Bearer")),
            "no token in the stapler argv"
        );
        self.responses
            .lock()
            .expect("the script lock")
            .pop_front()
            .expect("the script has a response left")
    }
}

/// **A4** "A stapled bundle contains the ticket at the documented
/// location and stapler validate accepts it (T3/T4)." (T2 half): the
/// stapler delegation seam drives the real `xcrun stapler` argv through
/// the sanctioned `hbr-exec` driver seam — staple exits map to typed
/// outcomes (`HBR-1513` on the tool's own failure), the validate call
/// reports acceptance as an outcome, and a spawn that cannot run
/// refuses typed (`HBR-1512`). The ticket's contents ride the log's
/// `ticketContents` (A2's reader); the ticket location itself stays the
/// T3 spike.
#[test]
fn a4_t2_the_stapler_delegation_maps_the_tool_outcomes_typed() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("tests/goldens/hm85_staple_bundle.txt");

    // The staple succeeds: exit 0, the argv is the documented stapler
    // invocation over the bundle path.
    let delegate = StaplerDelegate::new(ScriptedDriver::ok(0, "stapled\n", ""));
    let outcome = delegate.staple(&path).expect("the staple succeeds");
    assert_eq!(outcome.exit, 0);
    assert_eq!(
        outcome.argv,
        vec![
            "xcrun",
            "stapler",
            "staple",
            path.to_string_lossy().as_ref(),
        ]
    );

    // The tool's own failure (the man page's EX_NOINPUT) maps to the
    // typed HBR-1513 diagnostic carrying the tool's stderr.
    let delegate = StaplerDelegate::new(ScriptedDriver::ok(
        66,
        "",
        "Could not connect to the ticketing service",
    ));
    let refused = delegate
        .staple(&path)
        .expect_err("the tool failure refuses typed");
    match &refused {
        DistError::StaplerFailed { exit, detail } => {
            assert_eq!(*exit, 66);
            assert!(detail.contains("ticketing service"));
        }
        other => panic!("a stapler failure is typed, got {other:?}"),
    }
    assert_eq!(refused.diagnostic().code().to_string(), "HBR-1513");

    // A spawn that cannot run (the Linux lane) refuses typed too.
    let spawn_refused = hbr_diag::Diagnostic::new(
        hbr_diag::Code::new(1006),
        "the tool could not be spawned: xcrun",
        "run the flow where the tool exists",
    );
    let delegate = StaplerDelegate::new(ScriptedDriver::one(Err(spawn_refused)));
    let refused = delegate
        .staple(&path)
        .expect_err("the unavailable stapler refuses typed");
    assert!(matches!(refused, DistError::StaplerUnavailable { .. }));
    assert_eq!(refused.diagnostic().code().to_string(), "HBR-1512");
}

/// **A4** (T2, the validate half): `stapler validate` reports acceptance
/// as an outcome (exit 0 accepts, a sysexits exit refuses with the
/// tool's detail) — never an error, so the caller sees the verdict.
#[test]
fn a4_t2_the_stapler_validate_reports_acceptance_as_an_outcome() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("tests/goldens/hm85_staple_bundle.txt");

    let delegate = StaplerDelegate::new(ScriptedDriver::ok(0, "", ""));
    let verdict = delegate.validate(&path).expect("the validate runs");
    assert!(verdict.accepted);
    assert_eq!(verdict.exit, 0);

    let delegate = StaplerDelegate::new(ScriptedDriver::ok(
        65,
        "",
        "the existing ticket is missing or invalid",
    ));
    let verdict = delegate.validate(&path).expect("the validate runs");
    assert!(!verdict.accepted);
    assert!(verdict.detail.contains("ticket is missing"));
}

/// **A4** (T3, the macOS lane): the real `xcrun stapler validate`
/// accepts the stapled bundle the operator points at
/// (`HBR_STAPLE_BUNDLE`). Never a session gate; the bundle must be
/// Developer ID-signed and stapled (the T4 notarization flow).
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a stapled bundle (HBR_STAPLE_BUNDLE) on macOS"]
#[test]
fn a4_t3_stapler_validate_accepts_the_stapled_bundle() {
    let Some(path) = std::env::var_os("HBR_STAPLE_BUNDLE") else {
        panic!("set HBR_STAPLE_BUNDLE to a stapled .app/.dmg/.pkg path");
    };
    let delegate = StaplerDelegate::new(hbr_exec::RealDriver::new());
    let verdict = delegate
        .validate(std::path::Path::new(&path))
        .expect("the real stapler runs on the macOS lane");
    assert!(
        verdict.accepted,
        "stapler validate accepts the stapled bundle: {}",
        verdict.detail
    );
}
