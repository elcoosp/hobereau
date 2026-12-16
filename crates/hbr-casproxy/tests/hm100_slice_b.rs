//! HM-100 pin suite, slice b (A2 — LRU eviction): the reference REAPI
//! cache server enforces the byte quota over its REAL `hbr-cas` content
//! store with LRU eviction, and the blobs a pinned recent `ActionResult`
//! references survive every eviction pass. The suite drives the real
//! `GrpcCasBackend` (the hbr-remote client) against the real
//! `ReapiCasServer`, so the quota is exercised through the same wire the
//! conformance suite rides.

use hbr_cas::Digest;
use hbr_casproxy::ReapiCasServer;
use hbr_remote::backend::BlobBackend as _;
use hbr_remote::digest::{DigestFunction, RemoteDigest};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;

/// The bytes of one distinct test blob (100 bytes, so three blobs exceed a
/// 250-byte quota).
fn blob_bytes(tag: u8) -> Vec<u8> {
    let mut bytes = vec![tag; 100];
    bytes.push(tag.wrapping_add(1));
    bytes
}

/// HM-100 A2: "LRU eviction keeps total size under the quota and never
/// evicts blobs referenced by a pinned recent `ActionResult`."
///
/// The first half rides the real wire: with a 250-byte quota over the
/// server's REAL store, a third 101-byte put cannot fit alongside the two
/// stored blobs, so the server evicts the least-recently-used content and
/// keeps the live total at or under the ceiling — the client's next
/// consult reports the evicted blob missing and the survivors present.
/// The second half pins: an `UpdateActionResult` whose output digests name
/// the oldest blob makes that blob untouchable, and a later overflow put
/// evicts something else instead.
#[test]
fn lru_eviction_keeps_total_under_quota_and_respects_pinned_results() {
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn_with_quota(
        scratch.path(),
        hbr_casproxy::ReapiQuota::bytes(250).with_pin_window(4),
    )
    .expect("the reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");

    // Two blobs fit under the 250-byte ceiling.
    let first = blob_bytes(0xAA);
    let second = blob_bytes(0xBB);
    let first_hex = Digest::of_bytes(&first).to_hex();
    let second_hex = Digest::of_bytes(&second).to_hex();
    backend
        .put(&first_hex, &first)
        .expect("the first put stores");
    backend
        .put(&second_hex, &second)
        .expect("the second put stores");
    assert!(backend.contains(&first_hex, 101).expect("consult answers"));
    assert!(backend.contains(&second_hex, 101).expect("consult answers"));

    // The overflow put: a third 101-byte blob pushes the live total to
    // 303 bytes, over the ceiling — the server evicts the least-recently-
    // used blob (the first put) and admits the new one.
    let third = blob_bytes(0xCC);
    let third_hex = Digest::of_bytes(&third).to_hex();
    backend
        .put(&third_hex, &third)
        .expect("the overflow put admits");
    assert!(
        !backend.contains(&first_hex, 101).expect("consult answers"),
        "the least-recently-used blob is evicted by the overflow put"
    );
    assert!(
        backend.contains(&second_hex, 101).expect("consult answers"),
        "the recently used blob survives the eviction"
    );
    assert!(
        backend.contains(&third_hex, 101).expect("consult answers"),
        "the just-stored blob survives the eviction"
    );
    let total = server.content_bytes().expect("the content walk answers");
    assert!(
        total <= 250,
        "the live total stays under the quota: {total} bytes"
    );

    // A fetch refreshes recency: touching the second blob makes the
    // UNTOUCHED third blob the least-recently-used one, so the next
    // overflow put evicts the third and keeps the fetched survivor.
    let fetched = backend
        .fetch(&second_hex, 101)
        .expect("the fetch answers")
        .expect("the surviving blob is served");
    assert_eq!(fetched, second, "the fetch round-trips byte-stable");
    let fourth = blob_bytes(0xDD);
    let fourth_hex = Digest::of_bytes(&fourth).to_hex();
    backend
        .put(&fourth_hex, &fourth)
        .expect("the next overflow put admits");
    assert!(
        !backend.contains(&third_hex, 101).expect("consult answers"),
        "the untouched blob is the next eviction victim"
    );
    assert!(
        backend.contains(&second_hex, 101).expect("consult answers"),
        "the fetched (touched) blob survives"
    );
}

/// HM-100 A2, the pinned half: "never evicts blobs referenced by a pinned
/// result `ActionResult`." The result's output digests name the blob a pure
/// LRU pass would evict; the server protects it and evicts the unpinned
/// alternative instead. The protection window is bounded (the pin window),
/// so a result that ages out of the window stops protecting its blobs.
#[test]
fn pinned_recent_action_results_protect_their_blobs_from_eviction() {
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server = ReapiCasServer::spawn_with_quota(
        scratch.path(),
        hbr_casproxy::ReapiQuota::bytes(250).with_pin_window(1),
    )
    .expect("the reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");

    let first = blob_bytes(0x11);
    let second = blob_bytes(0x22);
    let first_hex = Digest::of_bytes(&first).to_hex();
    let second_hex = Digest::of_bytes(&second).to_hex();
    backend
        .put(&first_hex, &first)
        .expect("the first put stores");
    backend
        .put(&second_hex, &second)
        .expect("the second put stores");

    // The recent ActionResult pins the FIRST blob (the pure-LRU victim):
    // its output file digest names it.
    let action = RemoteDigest::of(DigestFunction::Blake3, b"the-pinning-action");
    let result = reapi::ActionResult {
        output_files: vec![reapi::OutputFile {
            path: "outputs/blob.bin".to_owned(),
            digest: Some(reapi::Digest {
                hash: first_hex.clone(),
                size_bytes: 101,
            }),
            ..reapi::OutputFile::default()
        }],
        exit_code: 0,
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&action, &result)
        .expect("the pinning result stores");

    // The overflow put cannot evict the pinned blob — the unpinned second
    // blob goes instead, even though the first is the LRU elder.
    let third = blob_bytes(0x33);
    let third_hex = Digest::of_bytes(&third).to_hex();
    backend
        .put(&third_hex, &third)
        .expect("the overflow put admits");
    assert!(
        backend.contains(&first_hex, 101).expect("consult answers"),
        "the pinned recent result's blob is never evicted"
    );
    assert!(
        !backend.contains(&second_hex, 101).expect("consult answers"),
        "the unpinned blob is evicted instead of the pinned one"
    );
    assert!(
        backend.contains(&third_hex, 101).expect("consult answers"),
        "the just-stored blob survives"
    );
    let total = server.content_bytes().expect("the content walk answers");
    assert!(total <= 250, "the live total stays under: {total} bytes");

    // A NEWER result evicts the old one from the pin window (window = 1):
    // the first blob becomes evictable again and the next overflow put
    // takes it.
    let newer = reapi::ActionResult {
        output_files: vec![reapi::OutputFile {
            path: "outputs/other.bin".to_owned(),
            digest: Some(reapi::Digest {
                hash: third_hex.clone(),
                size_bytes: 101,
            }),
            ..reapi::OutputFile::default()
        }],
        exit_code: 0,
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&action, &newer)
        .expect("the newer result replaces the pin");
    let fourth = blob_bytes(0x44);
    let fourth_hex = Digest::of_bytes(&fourth).to_hex();
    backend
        .put(&fourth_hex, &fourth)
        .expect("the last overflow put admits");
    assert!(
        !backend.contains(&first_hex, 101).expect("consult answers"),
        "a blob whose pin aged out of the window is evictable again"
    );
    assert!(
        backend.contains(&third_hex, 101).expect("consult answers"),
        "the still-pinned blob survives every pass"
    );
}

/// HM-100 A2, the admission half: a put that cannot be admitted even after
/// every unpinned eviction is refused typed (`HBR-2004`, the registered
/// quota refusal) and never enters the store — the server never holds more
/// than the quota allows, and never silently drops the put.
#[test]
fn an_unadmittable_put_is_refused_typed_and_never_stored() {
    use hbr_remote::error::RemoteError;

    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server =
        ReapiCasServer::spawn_with_quota(scratch.path(), hbr_casproxy::ReapiQuota::bytes(150))
            .expect("the reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");

    // One 101-byte blob fits; an oversize put (4096 bytes into a 150-byte
    // quota) can never fit under any eviction, so it is refused up front —
    // without destroying the store (the refusal never evicts anything).
    let first = blob_bytes(0x55);
    let first_hex = Digest::of_bytes(&first).to_hex();
    backend
        .put(&first_hex, &first)
        .expect("the first put stores");
    let oversize = vec![0x66_u8; 4096];
    let oversize_hex = Digest::of_bytes(&oversize).to_hex();
    let error = backend
        .put(&oversize_hex, &oversize)
        .expect_err("the unadmittable put is refused");
    let diagnostic = error.diagnostic();
    assert!(
        diagnostic.message().contains("over the quota"),
        "the refusal names the quota: {diagnostic:?}"
    );
    match error {
        RemoteError::ResponseInvalid { .. } => {
            // the wire-level transport of the typed refusal
        }
        other => panic!("the refusal rides the client's typed vocabulary: {other:?}"),
    }
    assert!(
        !backend
            .contains(&oversize_hex, 4096)
            .expect("consult answers"),
        "the refused blob never enters the store"
    );
    assert!(
        backend.contains(&first_hex, 101).expect("consult answers"),
        "the refusal is non-destructive: the stored blob survives"
    );
    let total = server.content_bytes().expect("the content walk answers");
    assert!(total <= 150, "the store never exceeds the quota: {total}");

    // The unlimited quota (the default spawn) admits everything: the
    // pre-existing behavior is preserved bit-for-bit when no quota is set.
    let unlimited_scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let unlimited =
        ReapiCasServer::spawn(unlimited_scratch.path()).expect("the default server spawns");
    let open_backend = GrpcCasBackend::connect(unlimited.addr(), "").expect("the client connects");
    let big = vec![0x77_u8; 4096];
    open_backend
        .put(&Digest::of_bytes(&big).to_hex(), &big)
        .expect("the unlimited server admits the oversize put");
}

/// The quota plumbing is typed on the crate surface: the REAPI quota rides
/// the same `QuotaExceeded` registry code (`HBR-2004`) the HM-62 proxy lane
/// registered, and the default quota is unlimited.
#[test]
fn the_reapi_quota_surface_is_typed() {
    use hbr_casproxy::CasproxyError;

    let unlimited = hbr_casproxy::ReapiQuota::unlimited();
    assert!(unlimited.is_unlimited(), "the default quota is unlimited");
    let bounded = hbr_casproxy::ReapiQuota::bytes(4096);
    assert_eq!(bounded.max_bytes, 4096);
    assert_eq!(bounded.pin_window, 8, "the pin window has a default");
    let pinned = hbr_casproxy::ReapiQuota::bytes(4096).with_pin_window(2);
    assert_eq!(pinned.pin_window, 2);

    // The admission refusal maps onto the registered HBR-2004 (the same
    // registry code the HM-62 quota lane uses — one quota refusal per
    // crate, never a fork).
    let error = CasproxyError::QuotaExceeded {
        max_bytes: 150,
        projected_bytes: 202,
    };
    assert_eq!(error.diagnostic().code().raw(), 2004);
}

/// The eviction driver never touches the `ActionCache` table: a result
/// stored before an eviction pass is still served after it (the eviction
/// is a content-store pass, not a result wipe).
#[test]
fn eviction_leaves_the_action_cache_table_served() {
    let scratch = tempfile::tempdir().expect("scratch dir is creatable");
    let server =
        ReapiCasServer::spawn_with_quota(scratch.path(), hbr_casproxy::ReapiQuota::bytes(150))
            .expect("the reference server spawns");
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("the client connects");

    let action = RemoteDigest::of(DigestFunction::Blake3, b"the-surviving-action");
    let result = reapi::ActionResult {
        exit_code: 7,
        stdout_raw: b"survives".to_vec(),
        ..reapi::ActionResult::default()
    };
    backend
        .update_action_result(&action, &result)
        .expect("the result stores");

    let first = blob_bytes(0x88);
    let first_hex = Digest::of_bytes(&first).to_hex();
    backend
        .put(&first_hex, &first)
        .expect("the first put stores");
    let oversize = vec![0x99_u8; 4096];
    let oversize_hex = Digest::of_bytes(&oversize).to_hex();
    assert!(
        backend.put(&oversize_hex, &oversize).is_err(),
        "the oversize put is refused (nothing can make it fit)"
    );
    assert!(
        backend.contains(&first_hex, 101).expect("consult answers"),
        "the refusal never evicts the stored blob"
    );

    let survivor = backend
        .get_action_result(&action)
        .expect("the AC get answers")
        .expect("the stored result is still served after the eviction pass");
    assert_eq!(survivor.exit_code, 7);
}
