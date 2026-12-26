//! HM-62 acceptance pins (`milestones/HM-62.md`). Each pin is quoted
//! verbatim in the test that encodes it (ARCHITECTURE testing-tier
//! convention).
//!
//! Plan pins (milestones/HM-62.md):
//!
//! - **A1** "The proxy answers the recorded request/response frames from
//!   the protocol fixtures (T2) and rejects unknown protocol versions with
//!   a typed diagnostic."
//! - **A4** "Proxy storage is the hbr-cas store; GC and quota apply."
//!
//! The proxy (`crates/hbr-casproxy/src/store.rs`) fronts the real
//! `hbr-cas` store — `ActionCache` (the `KeyValueDB` action cache) and
//! `CasStore` (the `CASDBService` content store). The e2e tests open a real
//! `Casproxy` over a temp `hbr-cas` store, replay the recorded fixture
//! frames (`fixtures/casproxy/protocol-frames.yaml`), and assert the
//! responses. The unknown-version rejection is asserted through the typed
//! `CasproxyError::VersionUnknown` diagnostic (`HBR-2001`). The A4 pins
//! exercise the proxy's mark-sweep GC and its byte-budget quota over the
//! real `CasStore` (HM-10's `mark_sweep_content` + `stats`).

use std::path::PathBuf;

use hbr_cas::{Get, SweepReport};
use hbr_casproxy::{
    BLOB_PREFIX, CasRequest, Casproxy, CasproxyError, KeyValueRequest, OBJECT_PREFIX,
    PROTO_VERSION, Quota, Request, Response, SetSessionRequest,
};
use hbr_fs::Digest;

/// HM-62 A1 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "The proxy answers the recorded request/response frames from the
/// > protocol fixtures (T2) and rejects unknown protocol versions with a
/// > typed diagnostic."
///
/// This test replays the `SetSession`, `GetValue` (miss/hit), `PutValue`,
/// `Save`/`Load` blob and `Put`/`Get` object frames against a real
/// `Casproxy` over a real `hbr-cas` store. Each recorded frame shape is
/// asserted in its own focused helper; this is the orchestrating entry
/// point that confirms the full recorded sequence answers end-to-end.
#[test]
fn a1_proxy_answers_recorded_frames_sequence() {
    let dir = cache_dir("a1-seq");
    let proxy = Casproxy::open(&dir).expect("open proxy over real hbr-cas store");

    assert_set_session_acks(&proxy);
    assert_get_value_miss_then_hit(&proxy);
    assert_save_load_blob_roundtrip(&proxy);
    assert_put_get_object_roundtrip(&proxy);

    let _ = std::fs::remove_dir_all(&dir);
}

/// The `SetSession` frame (no version field) acks.
fn assert_set_session_acks(proxy: &Casproxy) {
    let resp = proxy
        .handle(&Request::SetSession(SetSessionRequest {
            invocation_id: "01a269c47b2d00000e18".to_owned(),
        }))
        .expect("SetSession answers");
    let Response::SetSession(set) = resp else {
        panic!("SetSession response shape: {resp:?}");
    };
    assert!(set.ok, "SetSession acks");
}

/// `GetValue` misses before `PutValue`, then hits with the stored digest.
fn assert_get_value_miss_then_hit(proxy: &Casproxy) {
    let resp = proxy
        .handle(&Request::GetValue(key_value_request(KEY, None)))
        .expect("GetValue miss answers");
    let Response::GetValue(get) = resp else {
        panic!("GetValue response shape: {resp:?}");
    };
    assert!(!get.found, "GetValue miss before PutValue");

    let value_digest = object_digest(VALUE_HEX);
    let resp = proxy
        .handle(&Request::PutValue(key_value_request(
            KEY,
            Some(&value_digest),
        )))
        .expect("PutValue answers");
    let Response::PutValue(put) = resp else {
        panic!("PutValue response shape: {resp:?}");
    };
    assert!(put.stored, "PutValue stores");

    let resp = proxy
        .handle(&Request::GetValue(key_value_request(KEY, None)))
        .expect("GetValue hit answers");
    let Response::GetValue(get) = resp else {
        panic!("GetValue response shape: {resp:?}");
    };
    assert!(get.found, "GetValue hit after PutValue");
    assert_eq!(
        get.value_digest.as_deref(),
        Some(value_digest.as_str()),
        "GetValue returns the stored value digest"
    );
}

/// `Save` stores a blob under a domain-separated blob digest; `Load`
/// returns the same blob bytes.
fn assert_save_load_blob_roundtrip(proxy: &Casproxy) {
    let resp = proxy
        .handle(&Request::Save(cas_request(
            BLOB_DIGEST,
            Some(BLOB_HEX),
            &[],
        )))
        .expect("Save answers");
    let Response::Put(put) = resp else {
        panic!("Save response shape: {resp:?}");
    };
    assert!(put.stored, "Save stores");

    let resp = proxy
        .handle(&Request::Load(cas_request(BLOB_DIGEST, None, &[])))
        .expect("Load answers");
    let Response::Get(get) = resp else {
        panic!("Load response shape: {resp:?}");
    };
    assert!(get.found, "Load hit after Save");
    assert_eq!(
        get.blob_hex.as_deref(),
        Some(BLOB_HEX),
        "Load returns the stored blob bytes"
    );
}

/// `Put` stores an object (blob + references); `Get` returns the stored
/// blob.
fn assert_put_get_object_roundtrip(proxy: &Casproxy) {
    let ref_digest = object_digest(REF_HEX);
    let resp = proxy
        .handle(&Request::Put(cas_request(
            OBJECT_DIGEST,
            Some(BLOB_HEX),
            &[ref_digest.as_str()],
        )))
        .expect("Put answers");
    let Response::Put(put) = resp else {
        panic!("Put response shape: {resp:?}");
    };
    assert!(put.stored, "Put stores");

    let resp = proxy
        .handle(&Request::Get(cas_request(OBJECT_DIGEST, None, &[])))
        .expect("Get answers");
    let Response::Get(get) = resp else {
        panic!("Get response shape: {resp:?}");
    };
    assert!(get.found, "Get hit after Put");
    assert_eq!(
        get.references,
        vec![ref_digest],
        "Get serves the object's recorded references (in order, domain-separated)"
    );
}

/// HM-62 A1's second clause: a request carrying an unknown protocol
/// version is rejected with the typed `CasproxyError::VersionUnknown`
/// diagnostic (`HBR-2001`).
#[test]
fn a1_rejects_unknown_protocol_version_with_typed_diagnostic() {
    let dir = cache_dir("a1-version");
    let proxy = Casproxy::open(&dir).expect("open proxy over real hbr-cas store");
    let err = proxy
        .handle(&Request::GetValue(KeyValueRequest {
            version: "v9".to_owned(),
            key: KEY.to_owned(),
            value_digest: None,
        }))
        .expect_err("unknown version is rejected");
    assert!(
        matches!(err, CasproxyError::VersionUnknown { ref version } if version == "v9"),
        "unknown version surfaces VersionUnknown: {err:?}"
    );
    let diag = err.diagnostic();
    assert_eq!(
        diag.message(),
        "the proxy rejected an unknown protocol version: v9",
        "the typed diagnostic message names the rejected version"
    );
    assert_eq!(
        diag.context().get("accepted_version"),
        Some(&PROTO_VERSION.to_owned()),
        "the diagnostic carries the accepted version as context"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sanity check that the blob prefix is the recorded domain-separation
/// prefix (guards against a silent rename of the constant).
#[test]
fn a1_blob_prefix_is_recorded() {
    assert_eq!(BLOB_PREFIX, "cas-build-cache:blob:v1:");
    assert_eq!(OBJECT_PREFIX, "cas-build-cache:object:v1:");
}

/// A scratch cache dir for the e2e tests (fresh per test, rooted under the
/// temp dir — never a wall-clock or hostname, C.3).
fn cache_dir(label: &str) -> PathBuf {
    let name = format!("hbr-casproxy-hm62-{label}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A 64-char lowercase hex placeholder action key (the fixture's shape; the
/// real key is the Xcode action fingerprint).
const KEY: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// A 64-char lowercase hex placeholder value/reference digest.
const VALUE_HEX: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
const REF_HEX: &str = "3ff6c05723bb069d19953340320fa9512f0be584742703e60226ded28bb43861";

/// A domain-separated blob digest the `CASDBService` keys on.
const BLOB_DIGEST: &str =
    "cas-build-cache:blob:v1:2b3c4d5e6f7081929394959697989990a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// A domain-separated object digest the `CASDBService` keys on.
const OBJECT_DIGEST: &str =
    "cas-build-cache:object:v1:2958d416d08aa5a472d7b509036cb7eafd542add84527e66a145ea64cb4cdc75";

/// The placeholder blob bytes the fixture carries ("OBJECT-BYTES-V1").
const BLOB_HEX: &str = "4f424a4543542d42595445532d5631";

/// Builds a domain-separated object digest string from a 64-char hex.
fn object_digest(hex: &str) -> String {
    format!("{OBJECT_PREFIX}{hex}")
}

/// Builds a `KeyValueRequest` from the fixture's key/value-digest shape.
fn key_value_request(key: &str, value_digest: Option<&str>) -> KeyValueRequest {
    KeyValueRequest {
        version: PROTO_VERSION.to_owned(),
        key: key.to_owned(),
        value_digest: value_digest.map(str::to_owned),
    }
}

/// Builds a `CasRequest` from the fixture's digest/blob/references shape.
fn cas_request(digest: &str, blob_hex: Option<&str>, references: &[&str]) -> CasRequest {
    CasRequest {
        version: PROTO_VERSION.to_owned(),
        digest: digest.to_owned(),
        blob_hex: blob_hex.map(str::to_owned),
        references: references.iter().copied().map(str::to_owned).collect(),
    }
}

// ===== HM-62 A4: "Proxy storage is the hbr-cas store; GC and quota apply." =====

/// A second domain-separated blob digest, distinct from `BLOB_DIGEST`, for
/// the quota pin (a second, larger blob that cannot be admitted).
const BLOB2_DIGEST: &str =
    "cas-build-cache:blob:v1:7c8d9e0f1a2b3c4d5e6f7081929394959697989990a1b2c3d4e5f60718293a4b";

/// HM-62 A4 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "Proxy storage is the hbr-cas store; GC and quota apply."
///
/// The GC clause: the proxy's mark-sweep runs over the real `hbr-cas`
/// content store. A `Save` records an index manifest pointing at the live
/// blob; an orphan blob planted directly via `CasStore::put_content`
/// (simulating a `Put` that crashed after `put_content` but before the
/// index manifest landed) has no manifest. `proxy.gc()` walks the action
/// cache, marks the live blob's digest, and sweeps the orphan through the
/// real `CasStore::mark_sweep_content` (HM-10's advisory-locked GC).
#[test]
fn a4_gc_sweeps_orphan_keeps_live_over_real_store() {
    let dir = cache_dir("a4-gc");
    let proxy = Casproxy::open(&dir).expect("open proxy over real hbr-cas store");

    // A live blob: `Save` writes the content blob AND its index manifest.
    let live_hex = hex_of_pattern(b'L', 32);
    let resp = proxy
        .handle(&Request::Save(cas_request(
            BLOB_DIGEST,
            Some(&live_hex),
            &[],
        )))
        .expect("Save answers");
    let Response::Put(put) = resp else {
        panic!("Save response shape: {resp:?}");
    };
    assert!(put.stored, "Save stores the live blob");
    let live_digest = Digest::of_bytes(&bytes_of_pattern(b'L', 32));

    // An orphan: a content blob written directly to the real store with no
    // index manifest — exactly the state a crashed `Put` leaves behind.
    let orphan_bytes = bytes_of_pattern(b'O', 48);
    let orphan_digest = proxy
        .cas_store()
        .put_content(&orphan_bytes)
        .expect("plant orphan content blob directly in the real store");
    assert!(
        matches!(
            proxy
                .cas_store()
                .get_content(&orphan_digest)
                .expect("orphan read"),
            Get::Hit(_)
        ),
        "the orphan is present before gc"
    );

    // GC over the real store: the live blob is marked (its manifest is in
    // the action cache), the orphan is not.
    let report: SweepReport = proxy.gc().expect("gc runs over the real store");
    assert!(
        report.removed_blobs >= 1,
        "gc removed the orphan: {report:?}"
    );
    assert!(report.kept_blobs >= 1, "gc kept the live blob: {report:?}");
    assert!(
        matches!(
            proxy
                .cas_store()
                .get_content(&orphan_digest)
                .expect("orphan re-read"),
            Get::Miss
        ),
        "the orphan is gone after gc"
    );
    assert!(
        matches!(
            proxy
                .cas_store()
                .get_content(&live_digest)
                .expect("live re-read"),
            Get::Hit(_)
        ),
        "the live blob survives gc"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-62 A4 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "Proxy storage is the hbr-cas store; GC and quota apply."
///
/// The quota clause: a `Casproxy` opened with a byte-budget [`Quota`]
/// admits a `Save` that fits the ceiling, then refuses a second `Save`
/// that would push the store over it — first reclaiming via `gc`, then —
/// still over — rejecting with the typed
/// `CasproxyError::QuotaExceeded` (`HBR-2004`). The rejected blob is never
/// stored, and the store stays under the ceiling.
#[test]
fn a4_quota_rejects_put_over_ceiling_after_gc() {
    let dir = cache_dir("a4-quota-reject");
    // A ceiling that fits the small blob (32 bytes) but not the small blob
    // plus the large blob (32 + 200 = 232 bytes).
    let ceiling: u64 = 64;
    let proxy =
        Casproxy::open_with_quota(&dir, Quota::bytes(ceiling)).expect("open proxy with quota");

    // A small blob fits the ceiling and is admitted.
    let small_hex = hex_of_pattern(b'S', 32);
    let resp = proxy
        .handle(&Request::Save(cas_request(
            BLOB_DIGEST,
            Some(&small_hex),
            &[],
        )))
        .expect("Save answers");
    let Response::Put(put) = resp else {
        panic!("Save response shape: {resp:?}");
    };
    assert!(put.stored, "the under-ceiling blob is admitted");
    let stats = proxy.cas_store().stats().expect("stats");
    assert!(
        stats.bytes <= ceiling,
        "store stays under the ceiling after the admitted put: {stats:?}"
    );

    // A large, distinct blob would push the store over the ceiling. The
    // admission gate runs gc (which keeps the small blob — it is live),
    // then refuses with QuotaExceeded.
    let large_hex = hex_of_pattern(b'X', 200);
    let err = proxy
        .handle(&Request::Save(cas_request(
            BLOB2_DIGEST,
            Some(&large_hex),
            &[],
        )))
        .expect_err("the over-ceiling put is refused");
    assert!(
        matches!(err, CasproxyError::QuotaExceeded { max_bytes, projected_bytes }
            if max_bytes == ceiling && projected_bytes > ceiling),
        "over-ceiling put surfaces QuotaExceeded: {err:?}"
    );
    let diag = err.diagnostic();
    assert!(
        diag.message().contains("quota"),
        "the typed diagnostic names the quota refusal: {}",
        diag.message()
    );
    assert_eq!(
        diag.context().get("max_bytes").map(String::as_str),
        Some("64"),
        "the diagnostic carries the ceiling as context"
    );

    // The rejected blob was never stored.
    let large_digest = Digest::of_bytes(&bytes_of_pattern(b'X', 200));
    assert!(
        matches!(
            proxy
                .cas_store()
                .get_content(&large_digest)
                .expect("large re-read"),
            Get::Miss
        ),
        "the rejected blob is not stored"
    );
    let stats = proxy.cas_store().stats().expect("stats after reject");
    assert!(
        stats.bytes <= ceiling,
        "store stays under the ceiling after the refused put: {stats:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-62 A4 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "Proxy storage is the hbr-cas store; GC and quota apply."
///
/// The composition clause: under a generous quota a `Save` is admitted, and
/// a subsequent `gc` keeps the live blob (the manifest marks it reachable)
/// — GC and quota apply together over the real store, neither evicting a
/// still-referenced blob nor admitting past the ceiling.
#[test]
fn a4_quota_admits_and_gc_keeps_live_under_real_store() {
    let dir = cache_dir("a4-quota-admit");
    let ceiling: u64 = 4096;
    let proxy =
        Casproxy::open_with_quota(&dir, Quota::bytes(ceiling)).expect("open proxy with quota");
    assert_eq!(proxy.quota(), Quota::bytes(ceiling));

    let blob_hex = hex_of_pattern(b'V', 64);
    let resp = proxy
        .handle(&Request::Save(cas_request(
            BLOB_DIGEST,
            Some(&blob_hex),
            &[],
        )))
        .expect("Save answers");
    let Response::Put(put) = resp else {
        panic!("Save response shape: {resp:?}");
    };
    assert!(put.stored, "the under-ceiling blob is admitted");
    let live_digest = Digest::of_bytes(&bytes_of_pattern(b'V', 64));

    // GC over the real store keeps the live blob (its manifest marks it).
    let report = proxy.gc().expect("gc runs");
    assert!(report.kept_blobs >= 1, "gc kept the live blob: {report:?}");
    assert_eq!(
        report.removed_blobs, 0,
        "nothing to sweep — the only blob is live: {report:?}"
    );
    assert!(
        matches!(
            proxy
                .cas_store()
                .get_content(&live_digest)
                .expect("live re-read"),
            Get::Hit(_)
        ),
        "the live blob survives gc"
    );
    let stats = proxy.cas_store().stats().expect("stats");
    assert!(
        stats.bytes <= ceiling,
        "store stays under the ceiling: {stats:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The A1 default (unlimited quota) admits every put — the A4 quota gate
/// is a no-op when no ceiling is set, preserving A1 behavior bit-for-bit.
#[test]
fn a4_unlimited_quota_is_the_a1_default() {
    assert!(Quota::unlimited().is_unlimited());
    assert!(Quota::default().is_unlimited());
    assert_eq!(Quota::bytes(128).max_bytes, 128);

    let dir = cache_dir("a4-unlimited");
    let proxy = Casproxy::open(&dir).expect("open proxy");
    assert!(
        proxy.quota().is_unlimited(),
        "open() sets an unlimited quota"
    );
    // A blob well over any reasonable ceiling is admitted under unlimited.
    let big_hex = hex_of_pattern(b'Z', 512);
    let resp = proxy
        .handle(&Request::Save(cas_request(
            BLOB_DIGEST,
            Some(&big_hex),
            &[],
        )))
        .expect("Save answers under unlimited quota");
    let Response::Put(put) = resp else {
        panic!("Save response shape: {resp:?}");
    };
    assert!(put.stored, "unlimited quota admits a large blob");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `n` bytes of a single repeated `byte`, for distinct blob payloads.
fn bytes_of_pattern(byte: u8, n: usize) -> Vec<u8> {
    vec![byte; n]
}

/// Lowercase-hex encodes `n` bytes of a single repeated `byte`.
fn hex_of_pattern(byte: u8, n: usize) -> String {
    const HEX: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let mut s = String::with_capacity(n * 2);
    for _ in 0..n {
        s.push(HEX[(byte >> 4) as usize]);
        s.push(HEX[(byte & 0x0F) as usize]);
    }
    s
}
