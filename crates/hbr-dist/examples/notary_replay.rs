//! The HM-85 runnable demo: the full notarization flow against the
//! recorded-fixture mock server — submit, poll to `Accepted`, fetch the
//! log URL, read the log, and map every issue the log reports into its
//! HBR diagnostic. Uses fakes on Linux (the recorded fixtures); the
//! real HTTPS edge and the stapler ride the macOS T3/T4 lanes.
//!
//! Run: `cargo run -p hbr-dist --example notary_replay`.

use hbr_dist::{
    NotaryClient, NotaryReplayServer, NotaryTransport, WriteMode, issue_diagnostics,
    parse_log_url_response, parse_notary_log, parse_status_response, parse_submission_response,
};
use hbr_model::Secret;

/// The fixed demo clock (the pin suites' fixed "now").
const DEMO_NOW_UNIX: u64 = 1_767_225_600;

const SUBMIT_RESPONSE: &str = include_str!("../../../fixtures/notary/submit-response.json");
const STATUS_IN_PROGRESS: &str = include_str!("../../../fixtures/notary/status-in-progress.json");
const STATUS_ACCEPTED: &str = include_str!("../../../fixtures/notary/status-accepted.json");
const LOG_URL_RESPONSE: &str = include_str!("../../../fixtures/notary/log-url-response.json");
const NOTARIZATION_LOG: &str = include_str!("../../../fixtures/notary/notarization-log.json");

fn main() {
    // The recorded-fixture mock server: the four documented steps in
    // order. The real HTTPS edge implements the same transport seam on
    // the macOS lane.
    let server = NotaryReplayServer::new(vec![
        (201, SUBMIT_RESPONSE.to_owned()),
        (200, STATUS_IN_PROGRESS.to_owned()),
        (200, STATUS_ACCEPTED.to_owned()),
        (200, LOG_URL_RESPONSE.to_owned()),
    ]);

    // The demo key: 32 bytes of 0x42 (a valid P-256 scalar; the notary
    // service takes the same App Store Connect key, Apple's guide).
    let demo_auth = || {
        let demo_key = Secret::new(vec![0x42; 32]);
        hbr_dist::AscAuth::from_raw_scalar(
            "HBRDEMOKEY",
            "00000000-0000-0000-0000-000000000000",
            &demo_key,
        )
        .expect("the fixed scalar builds the auth")
    };

    // Submit — dry-run by default (A3): the default posture refuses
    // with HBR-1503, the demo switches to --allow-writes to run the
    // recorded flow.
    let client = NotaryClient::new(demo_auth());
    let spec = hbr_dist::NotarySubmissionSpec {
        submission_name: "OvernightTextEditor_11.6.8.zip".to_owned(),
        sha256: "3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59729b".to_owned(),
        notification_targets: Vec::new(),
    };
    match client.submit(DEMO_NOW_UNIX, &spec) {
        Err(refused) => {
            let diagnostic = refused.diagnostic();
            println!("dry-run: {} ({})", diagnostic.message(), diagnostic.code());
            println!("  fix: {}", diagnostic.remediation());
        }
        Ok(_) => unreachable!("the default posture is dry-run"),
    }

    let client = NotaryClient::with_write_mode(demo_auth(), WriteMode::AllowWrites);
    let request = client
        .submit(DEMO_NOW_UNIX, &spec)
        .expect("the allowed posture emits the submit");
    println!("submit: {}", request.summary());
    let response = server.send(&request).expect("the mock serves the submit");
    let submission =
        parse_submission_response(&response.body).expect("the recorded submit response parses");
    println!("  submission id: {}", submission.id);
    println!(
        "  upload: bucket {:?}, object {:?} (the credentials stay sealed)",
        submission.upload.expose().bucket,
        submission.upload.expose().object
    );

    // Poll: the documented statuses map to their typed outcomes.
    let poll = client
        .status(DEMO_NOW_UNIX, &submission.id)
        .expect("the poll builds");
    for _ in 0..2 {
        let response = server.send(&poll).expect("the mock serves the poll");
        let status = parse_status_response(&response.body).expect("the status parses");
        println!("poll: {}", status.status.as_str());
    }

    // Fetch the log URL and read the log.
    let logs = client
        .log_url(DEMO_NOW_UNIX, &submission.id)
        .expect("the log fetch builds");
    let response = server.send(&logs).expect("the mock serves the log fetch");
    let url = parse_log_url_response(&response.body).expect("the log URL parses");
    println!("log URL: {url}");

    // The recorded Rejected log: every issue becomes its own HBR
    // diagnostic (A2) carrying path, message, severity and doc URL.
    let log = parse_notary_log(NOTARIZATION_LOG).expect("the log parses");
    println!(
        "log: status {}, {} ticket entries, {} issues",
        log.status.as_deref().unwrap_or("(absent)"),
        log.ticket_contents.len(),
        log.issues.len()
    );
    for diagnostic in issue_diagnostics(&log) {
        println!(
            "  {} [{}]: {}",
            diagnostic.severity().sarif_level(),
            diagnostic.code(),
            diagnostic.message()
        );
        println!("    fix: {}", diagnostic.remediation());
    }

    // The stapled ticket (A4): the ticket lives at the documented
    // location inside a bundle. When the operator points the demo at a
    // real stapled .app (`HBR_STAPLE_BUNDLE`), the reader checks it.
    println!("ticket location: {}", hbr_dist::BUNDLE_TICKET_LOCATION);
    if let Some(bundle) = std::env::var_os("HBR_STAPLE_BUNDLE") {
        match hbr_dist::read_stapled_ticket(std::path::Path::new(&bundle)) {
            Ok(ticket) => println!("stapled ticket: {}", ticket.summary()),
            Err(error) => {
                let diagnostic = error.diagnostic();
                println!(
                    "ticket refused [{}]: {}",
                    diagnostic.code(),
                    diagnostic.message()
                );
                println!("  fix: {}", diagnostic.remediation());
            }
        }
    }
}
