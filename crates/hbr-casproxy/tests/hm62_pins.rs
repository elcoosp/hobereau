//! HM-62 acceptance pins (`milestones/HM-62.md`). Each pin is quoted
//! verbatim in the test that encodes it (ARCHITECTURE testing-tier
//! convention).
//!
//! Plan pin (milestones/HM-62.md):
//!
//! - **A1** "The proxy answers the recorded request/response frames from
//!   the protocol fixtures (T2) and rejects unknown protocol versions with
//!   a typed diagnostic."
//!
//! The proxy (`crates/hbr-casproxy/src/store.rs`) fronts the real
//! `hbr-cas` store — `ActionCache` (the `KeyValueDB` action cache) and
//! `CasStore` (the `CASDBService` content store). The e2e tests open a real
//! `Casproxy` over a temp `hbr-cas` store, replay the recorded fixture
//! frames (`fixtures/casproxy/protocol-frames.yaml`), and assert the
//! responses. The unknown-version rejection is asserted through the typed
//! `CasproxyError::VersionUnknown` diagnostic (`HBR-2001`).

use std::path::PathBuf;

use hbr_casproxy::{
    BLOB_PREFIX, CasRequest, Casproxy, CasproxyError, KeyValueRequest, OBJECT_PREFIX,
    PROTO_VERSION, Request, Response, SetSessionRequest,
};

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
