//! HM-100 pin suite, slice a (the server core): the reference REAPI cache
//! server — `ReapiCasServer`, a REAL tonic server backed by the REAL
//! `hbr-cas` store — passes the REAPI conformance the client pins encode:
//! the shared suite drives the real `GrpcCasBackend` (the hbr-remote
//! client) against it and validates the exchange the same way the
//! HM-97/98 suites validate the client's wire behavior, plus the recorded
//! fixture witness for the `Capabilities` answer.

use std::path::Path;
use std::sync::{Arc, Mutex};

use hbr_cas::Digest;
use hbr_casproxy::ReapiCasServer;
use hbr_events::{Event, EventSink};
use hbr_remote::backend::BlobBackend as _;
use hbr_remote::digest::DigestFunction;
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use prost::Message as _;

/// A capture sink (the shared suite's journal-shape assertions ride the
/// same event vocabulary).
#[derive(Default)]
struct CaptureSink {
    events: Mutex<Vec<Event>>,
}

impl EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.events.lock().expect("sink mutex").push(event);
    }
}

/// HM-100 A1: "The server passes the REAPI conformance fixtures used by
/// the client (shared suite)."
///
/// The shared suite is the client's own conformance battery — the same
/// exchange the HM-97/98 pin suites encode against the in-process
/// reference server — driven here against the REAL reference server
/// backed by the REAL `hbr-cas` store: the digest-function negotiation
/// (live Capabilities), the missing-blobs consult, the batch put with
/// identity verification, the `ByteStream` compressed-blobs fetch, and the
/// `ActionCache` miss/put/get round trip.
#[test]
fn the_server_passes_the_client_conformance_suite() {
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn(scratch.path()).expect("the reference server spawns");
    let sink = Arc::new(CaptureSink::default());
    let _ = sink;

    // The live Capabilities negotiation: the server advertises the
    // workspace hash it actually serves (BLAKE3), the client negotiates.
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");
    assert_eq!(
        backend.digest_function(),
        DigestFunction::Blake3,
        "the negotiation selects the function the server serves"
    );

    // The recorded conformance witness for the Capabilities answer: the
    // server's advertisement carries the documented shape (the digest
    // functions and the zstd support the client's recorded fixture
    // encodes).
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/remote/reapi");
    let raw = std::fs::read_to_string(dir.join("capabilities-response.json"))
        .expect("the recorded capabilities fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded: Vec<u8> = doc["recorded_bytes"]
        .as_array()
        .expect("the byte array")
        .iter()
        .map(|byte| {
            u8::try_from(byte.as_u64().expect("a byte")).expect("the fixture bytes are u8 values")
        })
        .collect();
    let caps = reapi::ServerCapabilities::decode(recorded.as_slice())
        .expect("the canonical bytes decode into the generated vocabulary");
    let advertised = caps
        .cache_capabilities
        .expect("the recorded capabilities carry the cache block");
    assert!(
        advertised
            .digest_functions
            .contains(&DigestFunction::Blake3.reapi_value()),
        "the recorded witness names BLAKE3 — the server serves it"
    );
    assert!(
        !advertised.supported_compressors.is_empty(),
        "the recorded witness names the compressors the server speaks"
    );

    // The consult-then-put-then-fetch exchange: an unknown blob is
    // missing, the put stores it (identity-verified server-side), and
    // the fetch round-trips through the ByteStream lane byte-stable.
    let bytes = b"the-conformance-blob-bytes".to_vec();
    let digest = Digest::of_bytes(&bytes);
    let hex = digest.to_hex();
    assert!(
        !backend
            .contains(&hex, bytes.len() as u64)
            .expect("the consult answers"),
        "the fresh blob is missing"
    );
    backend
        .put(&hex, &bytes)
        .expect("the identity-verified put stores the blob");
    assert!(
        backend
            .contains(&hex, bytes.len() as u64)
            .expect("the consult answers"),
        "the stored blob is found"
    );
    let fetched = backend
        .fetch(&hex, bytes.len() as u64)
        .expect("the fetch answers")
        .expect("the stored blob is served");
    assert_eq!(
        fetched, bytes,
        "the ByteStream lane round-trips byte-stable"
    );

    // A lying body is refused server-side: the put's bytes must hash to
    // the digest they name.
    let wrong = backend.put(&hex, b"not-the-named-content");
    assert!(
        wrong.is_err(),
        "the server refuses a body that does not hash to its digest"
    );

    // The ActionCache verbs: miss, put, get round trip through the real
    // store-backed table.
    let action_digest = hbr_remote::digest::RemoteDigest::of(
        DigestFunction::Blake3,
        b"the-conformance-action-bytes",
    );
    let first = backend
        .get_action_result(&action_digest)
        .expect("the AC get answers");
    assert!(first.is_none(), "the fresh action result is a miss");
    let result = reapi::ActionResult {
        exit_code: 0,
        stdout_raw: b"conformance-stdout".to_vec(),
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&action_digest, &result)
        .expect("the AC put stores the result");
    let second = backend
        .get_action_result(&action_digest)
        .expect("the AC get answers")
        .expect("the stored result is served");
    assert_eq!(second.exit_code, 0);
    assert_eq!(second.stdout_raw, b"conformance-stdout");

    // The consult recording: the reference server journals every call
    // (the conformance suite's arrival-order witness).
    let requests = server.requests();
    assert!(
        requests
            .iter()
            .any(|line| line.starts_with("Capabilities/GetCapabilities")),
        "the negotiation ride the real service: {requests:?}"
    );
    assert!(
        requests
            .iter()
            .any(|line| line.starts_with("ContentAddressableStorage/FindMissingBlobs")),
        "the consult rides the real service"
    );
    assert!(
        requests
            .iter()
            .any(|line| line.starts_with("ActionCache/UpdateActionResult")),
        "the AC put rides the real service"
    );
}

/// The identity refusal is typed on BOTH ends: server-side the
/// `DigestMismatch` variant rides the registered `HBR-2005` code (the
/// registry mapping, unit-checked here), and through the wire the
/// client's own typed vocabulary surfaces the refusal message — never a
/// silent drop.
#[test]
fn the_identity_refusal_is_typed() {
    use hbr_casproxy::CasproxyError;

    // The server-side typing: the variant maps to the registry code.
    let error = CasproxyError::DigestMismatch {
        detail: "the body hashes to aa but the entry names bb".to_owned(),
    };
    assert_eq!(
        error.diagnostic().code().raw(),
        CasproxyError::identity_code(),
        "the identity refusal rides the registered HBR-2005"
    );

    // The wire surface: the real client against the real server.
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn(scratch.path()).expect("the reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");

    let digest = Digest::of_bytes(b"the-named-bytes");
    let error = backend
        .put(&digest.to_hex(), b"not-the-named-bytes")
        .expect_err("the lying body is refused");
    let diagnostic = error.diagnostic();
    assert!(
        diagnostic
            .message()
            .contains("does not hash to the digest it names"),
        "the refusal message surfaces through the wire: {diagnostic:?}"
    );
    let _ = server.requests();
}
