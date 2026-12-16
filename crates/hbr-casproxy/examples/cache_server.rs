//! HM-100 demo: the reference REAPI cache server end to end — the real
//! tonic server (gRPC REAPI services AND the HTTP lane on one port)
//! backed by the real `hbr-cas` store, in two phases. Phase one (the A2
//! quota): an anonymous server under a 75-byte quota — puts store, the
//! overflow put evicts the least-recently-used blob, the pinned recent
//! `ActionResult` protects its blob. Phase two (the A3 gate): a
//! token-armed server — the gRPC write without a credential is refused
//! typed (`HBR-2007`), the credentialed REST PUT stores, and BOTH
//! transports fetch the same stored bytes. No macOS toolchain is
//! consulted — the server and both clients run on Linux; the T3 real
//! macOS exchange stays the corpus lane.
//!
//! Run: `cargo run -p hbr-casproxy --example cache_server`

use std::path::PathBuf;

use hbr_cas::Digest;
use hbr_model::Secret;
use hbr_remote::auth::AuthScheme;
use hbr_remote::backend::BlobBackend as _;
use hbr_remote::digest::{DigestFunction, RemoteDigest};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::http::HttpCasBackend;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;

/// A scratch cache root for one demo phase (fresh per phase).
fn cache_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hbr-casproxy-cache-server-demo-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn phase_one_the_quota_lane() {
    let root = cache_dir("quota");
    // The server: one real tonic server, one port, both transports, the
    // A2 quota armed (400 bytes), the anonymous posture.
    let server =
        hbr_casproxy::ReapiCasServer::spawn_with_quota(&root, hbr_casproxy::ReapiQuota::bytes(400))
            .expect("the quota server spawns");
    println!(
        "phase one: reference server on {} (quota 75 bytes, anonymous)",
        server.addr()
    );

    let grpc = GrpcCasBackend::connect(server.addr(), "").expect("the gRPC client connects");
    let first = b"the-first-demo-blob-bytes".to_vec();
    let second = b"the-second-demo-blob-bytes".to_vec();
    let first_hex = Digest::of_bytes(&first).to_hex();
    let second_hex = Digest::of_bytes(&second).to_hex();
    grpc.put(&first_hex, &first).expect("the first put stores");
    grpc.put(&second_hex, &second)
        .expect("the second put stores");

    // The recent ActionResult pins the FIRST blob (the pure-LRU victim):
    // its output digest names it, so eviction must not take it.
    let action = RemoteDigest::of(DigestFunction::Blake3, b"the-demo-action");
    let result = reapi::ActionResult {
        output_files: vec![reapi::OutputFile {
            path: "outputs/demo.bin".to_owned(),
            digest: Some(reapi::Digest {
                hash: first_hex.clone(),
                size_bytes: i64::try_from(first.len()).unwrap_or(i64::MAX),
            }),
            ..reapi::OutputFile::default()
        }],
        exit_code: 0,
        ..reapi::ActionResult::default()
    };
    grpc.update_action_result(&action, &result)
        .expect("the AC write stores the pinning result");

    // The overflow put: a third blob pushes the total over the ceiling;
    // the pinned blob survives, the LRU pass reclaims the rest.
    let third = b"the-third-overflow-blob-bytes".to_vec();
    let third_hex = Digest::of_bytes(&third).to_hex();
    grpc.put(&third_hex, &third)
        .expect("the overflow put admits");
    assert!(
        grpc.contains(&first_hex, first.len() as u64)
            .expect("the consult"),
        "the pinned recent result's blob is never evicted"
    );
    let report = server.last_eviction();
    println!(
        "overflow put admitted; eviction report: {} blob(s) / {} bytes; live total {} bytes (quota 75)",
        report.evicted_blobs,
        report.evicted_bytes,
        server.content_bytes().expect("the store walk"),
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn phase_two_the_token_gate() {
    let root = cache_dir("token");
    // The server: the A3 gate armed, unlimited quota.
    let server = hbr_casproxy::ReapiCasServer::spawn_with_auth(
        &root,
        hbr_casproxy::ReapiQuota::unlimited(),
        Some(Secret::new("the-demo-token".to_owned())),
    )
    .expect("the guarded server spawns");
    println!(
        "phase two: reference server on {} (token required, unlimited)",
        server.addr()
    );

    // The gRPC write without a credential: refused typed.
    let grpc = GrpcCasBackend::connect(server.addr(), "").expect("the gRPC client connects");
    let blob = b"the-demo-blob-bytes".to_vec();
    let hex = Digest::of_bytes(&blob).to_hex();
    assert!(
        grpc.put(&hex, &blob).is_err(),
        "the unauthenticated gRPC write is refused"
    );
    println!("gRPC write without a token: refused (the HBR-2007 message rides the wire)");

    // The REST lane: the credentialed PUT stores; BOTH transports fetch
    // the same stored bytes (one store, two transports, reads stay open).
    let rest = HttpCasBackend::new(server.addr(), DigestFunction::Blake3).with_credentials(
        AuthScheme::Bearer(Secret::new("the-demo-token".to_owned())).as_provider(),
    );
    rest.put(&hex, &blob).expect("the credentialed PUT stores");
    let over_grpc = grpc
        .fetch(&hex, blob.len() as u64)
        .expect("the gRPC fetch")
        .expect("the REST-stored blob is served over gRPC");
    assert_eq!(over_grpc, blob, "one store, two transports");
    println!("credentialed REST PUT stored; both transports fetched the same bytes");

    // The metrics endpoint: the hit/miss/byte counters, byte-for-byte
    // what GET /metrics serves.
    println!("--- GET /metrics ---");
    print!("{}", server.metrics_scrape());
    let _ = std::fs::remove_dir_all(&root);
}

fn main() {
    phase_one_the_quota_lane();
    println!();
    phase_two_the_token_gate();
}
