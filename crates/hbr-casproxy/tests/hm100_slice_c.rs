//! HM-100 pin suite, slice c (A3 + A4 + the HTTP lane): the reference
//! REAPI cache server refuses unauthenticated writes when tokens are
//! required, reports hit, miss and byte counters on its metrics endpoint
//! (the golden scrape), and serves the same content store through the
//! bazel-remote-style HTTP lane the hbr-remote client speaks — the real
//! client and a raw HTTP/1.1 exchange against the real server, on one
//! port with the gRPC services.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;

use hbr_cas::Digest;
use hbr_casproxy::ReapiCasServer;
use hbr_model::Secret;
use hbr_remote::auth::AuthScheme;
use hbr_remote::backend::BlobBackend as _;
use hbr_remote::digest::{DigestFunction, RemoteDigest};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::http::HttpCasBackend;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;

const TOKEN: &str = "the-operator-cache-token";

/// One raw HTTP/1.1 exchange (the hbr-remote HTTP lane's shape:
/// `Connection: close`, status line, headers, body until close).
fn raw_http(addr: SocketAddr, request: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).expect("the server accepts");
    stream
        .write_all(request.as_bytes())
        .expect("the request writes");
    stream.write_all(body).expect("the request body writes");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("the answer reads");
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("the header terminator");
    let headers = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .expect("a status line");
    (status, headers, raw[header_end + 4..].to_vec())
}

fn get_request(addr: SocketAddr, path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
}

/// A bearer-credential HTTP client for the REST lane.
fn http_backend(addr: SocketAddr, token: Option<&str>) -> HttpCasBackend {
    let backend = HttpCasBackend::new(addr, DigestFunction::Blake3);
    match token {
        Some(token) => backend
            .with_credentials(AuthScheme::Bearer(Secret::new(token.to_owned())).as_provider()),
        None => backend,
    }
}

/// HM-100 A3: "Unauthenticated writes are refused when tokens are
/// required." The gate is a WRITE gate on both transports: the gRPC
/// `BatchUpdateBlobs` (the real client presents no credential — the
/// default posture) is refused typed, the REST PUT with no credential is
/// `401`, a mismatching credential is `403` — and the credentialed PUT
/// stores, the GET fetch round-trips byte-stable.
#[test]
fn unauthenticated_writes_are_refused_when_tokens_are_required() {
    use hbr_remote::error::RemoteError;

    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn_with_auth(
        scratch.path(),
        hbr_casproxy::ReapiQuota::unlimited(),
        Some(Secret::new(TOKEN.to_owned())),
    )
    .expect("the guarded server spawns");

    // The gRPC write verbs without a credential: refused typed on both
    // ends (the server answers UNAUTHENTICATED with the registered
    // HBR-2007 message; the client surfaces it as its typed vocabulary).
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");
    let blob = b"the-guarded-blob".to_vec();
    let hex = Digest::of_bytes(&blob).to_hex();
    let error = backend
        .put(&hex, &blob)
        .expect_err("the unauthenticated gRPC write is refused");
    let diagnostic = error.diagnostic();
    assert!(
        diagnostic
            .message()
            .contains("refused an unauthenticated write"),
        "the HBR-2007 message rides the wire: {diagnostic:?}"
    );
    match error {
        RemoteError::ResponseInvalid { .. } => {}
        other => panic!("the refusal rides the client's typed vocabulary: {other:?}"),
    }
    let action = RemoteDigest::of(DigestFunction::Blake3, b"the-guarded-action");
    let result = reapi::ActionResult {
        exit_code: 0,
        ..reapi::ActionResult::default()
    };
    assert!(
        backend.update_action_result(&action, &result).is_err(),
        "the unauthenticated AC write is refused too"
    );
    // The REST PUT without a credential: 401 (the HBR-2007 message).
    let (status, _, body) = raw_http(
        server.addr(),
        &format!(
            "PUT /cache/blobs/{hex}-{} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            blob.len(),
            blob.len()
        ),
        &blob,
    );
    assert_eq!(status, 401, "the credential-less PUT is 401");
    assert!(
        String::from_utf8_lossy(&body).contains("refused an unauthenticated write"),
        "the typed refusal message rides the HTTP body"
    );

    // A mismatching credential: 403 (the HBR-2008 message).
    let wrong = http_backend(server.addr(), Some("not-the-token"));
    wrong
        .put(&hex, &blob)
        .expect_err("the wrong token is refused (the client sees the 403)");
    let (_, _, body) = raw_http(
        server.addr(),
        &format!(
            "PUT /cache/blobs/{hex}-{} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer not-the-token\r\nContent-Length: {}\r\n\r\n",
            blob.len(),
            blob.len()
        ),
        &blob,
    );
    assert!(
        String::from_utf8_lossy(&body).contains("refused the presented credential"),
        "the HBR-2008 message rides the HTTP body"
    );

    // The credentialed PUT stores and the GET round-trips: the accepted
    // half of the gate, through the real client's secrets-layer provider.
    let right = http_backend(server.addr(), Some(TOKEN));
    right.put(&hex, &blob).expect("the credentialed PUT stores");
    let fetched = right
        .fetch(&hex, blob.len() as u64)
        .expect("the fetch answers")
        .expect("the stored blob is served");
    assert_eq!(fetched, blob, "the REST lane round-trips byte-stable");

    // The gate is a WRITE gate: reads stay open without any credential.
    let anonymous = http_backend(server.addr(), None);
    let fetched = anonymous
        .fetch(&hex, blob.len() as u64)
        .expect("the anonymous fetch answers")
        .expect("reads stay open");
    assert_eq!(fetched, blob, "the anonymous GET is served");
}

/// HM-100 A4: "The metrics endpoint reports hit, miss and byte counters
/// (golden scrape)." The scripted exchange drives both transports —
/// the gRPC consult/put/fetch and the REST lane's GET — then scrapes
/// `GET /metrics` on the same port and compares the exposition against
/// the recorded golden (`HBR_UPDATE_GOLDENS=1` re-records it).
#[test]
fn the_metrics_endpoint_reports_hit_miss_and_byte_counters() {
    use hbr_fixtures::golden_check_str;

    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn(scratch.path()).expect("the open server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");

    // The scripted exchange, deterministic in counters: one consult miss,
    // one put, one ByteStream fetch (hit), one AC miss/put/get round
    // trip, one REST hit, one REST miss.
    let blob = b"the-counted-blob-bytes".to_vec();
    let hex = Digest::of_bytes(&blob).to_hex();
    assert!(
        !backend.contains(&hex, blob.len() as u64).expect("consult"),
        "the fresh blob is missing (consult miss)"
    );
    backend.put(&hex, &blob).expect("the put stores");
    let fetched = backend
        .fetch(&hex, blob.len() as u64)
        .expect("the fetch")
        .expect("the stored blob");
    assert_eq!(fetched, blob);
    let action = RemoteDigest::of(DigestFunction::Blake3, b"the-counted-action");
    let first = backend.get_action_result(&action).expect("the AC get");
    assert!(first.is_none(), "the fresh result is a miss");
    let result = reapi::ActionResult {
        exit_code: 0,
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&action, &result)
        .expect("the AC put");
    let second = backend
        .get_action_result(&action)
        .expect("the AC get")
        .expect("the stored result");
    assert_eq!(second.exit_code, 0);

    let rest = http_backend(server.addr(), None);
    let served_bytes = rest
        .fetch(&hex, blob.len() as u64)
        .expect("the REST fetch")
        .expect("the stored blob");
    assert_eq!(served_bytes, blob, "the REST lane serves the same bytes");
    let missing_hex = Digest::of_bytes(b"never-stored-bytes").to_hex();
    assert!(
        !rest.contains(&missing_hex, 17).expect("the REST consult"),
        "the missing blob is a REST miss"
    );

    // The scrape: the golden compares the full exposition byte-for-byte.
    let (status, headers, body) =
        raw_http(server.addr(), &get_request(server.addr(), "/metrics"), &[]);
    assert_eq!(status, 200, "the scrape answers");
    assert!(
        headers.to_ascii_lowercase().contains("text/plain"),
        "the exposition is text: {headers}"
    );
    let scrape = String::from_utf8(body).expect("the exposition is UTF-8");
    assert!(
        scrape.contains("casproxy_cas_hits_total 2\n"),
        "the ByteStream and REST fetches are the two hits: {scrape}"
    );
    assert!(
        scrape.contains("casproxy_cas_misses_total 2\n"),
        "the gRPC consult and the REST consult are the two misses"
    );
    assert!(
        scrape.contains("casproxy_ac_hits_total 1\n"),
        "the stored action result is one AC hit"
    );
    assert!(
        scrape.contains("casproxy_ac_misses_total 1\n"),
        "the fresh action result is one AC miss"
    );
    assert!(
        scrape.contains("casproxy_bytes_uploaded_total 22\n"),
        "the put's bytes are counted once"
    );
    assert!(
        scrape.contains("casproxy_bytes_served_total 44\n"),
        "the two fetches serve the blob twice"
    );
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/casproxy/metrics-scrape.txt");
    golden_check_str(&golden, &scrape).expect("the golden scrape matches");
}

/// The HTTP lane is a full peer of the gRPC lane (HM-100 scope: "CAS and
/// `ActionCache` over gRPC and HTTP"): the real client's documented verb
/// set — HEAD consults, PUT stores, GET fetches — rides the same port as
/// the gRPC services, and the identity contract holds on both (a lying
/// REST body is refused, the store never holds it).
#[test]
fn the_http_lane_is_a_full_peer_of_the_grpc_lane() {
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn(scratch.path()).expect("the open server spawns");
    let rest = http_backend(server.addr(), None);

    // HEAD consults without a body; PUT stores; GET fetches byte-stable.
    let blob = b"the-rest-lane-blob".to_vec();
    let hex = Digest::of_bytes(&blob).to_hex();
    assert!(
        !rest.contains(&hex, blob.len() as u64).expect("the HEAD"),
        "the fresh blob is a REST miss"
    );
    rest.put(&hex, &blob).expect("the REST PUT stores");
    assert!(rest.contains(&hex, blob.len() as u64).expect("the HEAD"));
    let fetched = rest
        .fetch(&hex, blob.len() as u64)
        .expect("the REST GET")
        .expect("the stored blob");
    assert_eq!(fetched, blob);

    // The two transports share ONE store: the gRPC client sees what the
    // REST client stored, and the identity contract holds on both.
    let grpc = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");
    let fetched = grpc
        .fetch(&hex, blob.len() as u64)
        .expect("the gRPC fetch")
        .expect("the REST-stored blob is served over gRPC");
    assert_eq!(fetched, blob, "one store, two transports");
    rest.put(&Digest::of_bytes(b"other-bytes").to_hex(), b"not-it")
        .expect_err("the lying body is refused (the client sees the 400)");
    assert!(
        !rest
            .contains(&Digest::of_bytes(b"not-it").to_hex(), 6)
            .expect("the consult"),
        "the refused body never entered the store"
    );
}

/// The fallback preserves slice-a's behavior for every unmatched path:
/// an unknown path gets the exact `gRPC` UNIMPLEMENTED answer (the
/// `grpc-status` header), and the metrics path answers plain text — the
/// two surface families stay separate.
#[test]
fn the_fallback_keeps_the_grpc_unimplemented_answer() {
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn(scratch.path()).expect("the open server spawns");
    let (status, headers, _) = raw_http(server.addr(), &get_request(server.addr(), "/nope"), &[]);
    assert_eq!(status, 200, "the gRPC fallback answers over HTTP semantics");
    assert!(
        headers.to_ascii_lowercase().contains("grpc-status: 12"),
        "the UNIMPLEMENTED code rides the grpc-status header: {headers}"
    );
    let (status, headers, _) =
        raw_http(server.addr(), &get_request(server.addr(), "/metrics"), &[]);
    assert_eq!(status, 200);
    assert!(
        !headers.to_ascii_lowercase().contains("grpc-status"),
        "the metrics endpoint is plain HTTP, never a gRPC answer"
    );
}
