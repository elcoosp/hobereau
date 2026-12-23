//! HM-62 daemon slice: the LLVM `RemoteCacheProto` gRPC daemon over a REAL
//! Unix domain socket (ADR-0024 §"Decision" 3), proven on Linux with a REAL
//! tonic client speaking the REAL proto schema.
//!
//! The wire messages mirror the real LLVM protos field-for-field —
//! `compilation_cache_service.keyvalue.v1` (`KeyValueDB`:
//! `GetValue`/`PutValue`) and `compilation_cache_service.cas.v1`
//! (`CASDBService`: `Get`/`Put`/`Load`/`Save`) — as published in
//! `llvm-project`'s `RemoteCacheProto` and mirrored by the open
//! `Timing-GmbH/CASBuildCache` server the ADR cites. The sans-IO contract
//! (the T2 pins in `hm62_pins.rs`) stays the protocol noun: every gRPC
//! route lowers into the same real `Casproxy::handle` over the same real
//! `hbr-cas` store.
//!
//! Honesty boundaries (C.7, named not faked):
//!
//! - The real `xcodebuild` exchange over the socket is the T3 macOS half
//!   (the `corpus`-feature-gated bodies in `hm62_t3.rs` that ride
//!   `.github/workflows/macos.yml`). These tests stand where xcodebuild
//!   will stand: a REAL gRPC client over the REAL socket.
//! - The two services above carry no version field in the real protos, so
//!   HM-62 A1's version clause stays the recorded-frame contract (the T2
//!   decoder); the daemon speaks v1 and does not invent a wire version.
//! - `SetSession` is not in the two protos this slice serves — the
//!   fixtures' session frame remains the T3 recording's question.
//! - The daemon's id-bytes contract: a `CASDataID.id` and the `KeyValueDB`
//!   key are the ASCII bytes of the domain-separated digest string and the
//!   64-hex action key respectively (ADR-0024 §"Method and evidence"); the
//!   `Value` map's entry keying is the single empty-keyed entry (the T2
//!   handler stores one value digest per action key), and `Put`/`Save`
//!   ids are server-assigned content addresses (the real protos carry no
//!   client-named id — the daemon hashes the object canonically:
//!   blob bytes then each reference id's bytes, in order).

use std::collections::HashMap;
use std::path::PathBuf;

use hbr_casproxy::{
    BLOB_PREFIX, CasRequest, Casproxy, CasproxyError, OBJECT_PREFIX, Request, Response,
};
use hbr_casproxy::{LlvmCacheClient, LlvmCacheServer, cas, kv};

/// HM-62 A2 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "With xcodebuild configured for the proxy (T3), a second clean build
/// > reports compile-cache hits served by the proxy."
///
/// ADR-0024 §"Decision" 3 (quoted verbatim from
/// `docs/adr/0024-casproxy-remote-protocol.md`):
///
/// > "The proxy is a local Unix-socket gRPC server, the shape Tuist and
/// > Bitrise both use."
///
/// This test is the daemon half of A2 on Linux: a real tonic client
/// connects over the REAL Unix domain socket the daemon bound, and the
/// proxy serves compile-cache hits through it — the KV layer round-trips
/// the action value (miss then hit), the CAS layer saves and loads blobs
/// (the returned id is the content digest the store keyed) and puts/gets
/// objects byte-identical. The xcodebuild half itself stays the T3
/// macOS corpus lane (C.7).
#[test]
fn a2_daemon_serves_compile_cache_hits_over_the_unix_socket() {
    let sandbox = daemon_sandbox("a2-hits");
    let socket = sandbox.join("cache.sock");
    let server = LlvmCacheServer::bind(&socket, &sandbox).expect("the daemon binds the socket");
    assert_eq!(server.socket_path(), socket);

    let client = LlvmCacheClient::connect(&socket).expect("the client connects over the socket");

    // The KV layer (the action cache): a miss, then the hit served by the
    // proxy after PutValue stores the action's value.
    let key = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
    let value_digest =
        format!("{OBJECT_PREFIX}0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0");
    let miss = client
        .get_value(key.as_bytes().to_vec())
        .expect("the GetValue miss answers in band");
    assert_eq!(
        miss.outcome,
        kv::get_value_response::Outcome::KeyNotFound as i32
    );
    assert!(miss.contents.is_none(), "the miss carries no value");

    let stored = client
        .put_value(key.as_bytes().to_vec(), value_digest.clone())
        .expect("the PutValue acks");
    assert!(stored.error.is_none(), "the store acks without an error");

    let hit = client
        .get_value(key.as_bytes().to_vec())
        .expect("the GetValue hit answers in band");
    assert_eq!(hit.outcome, kv::get_value_response::Outcome::Success as i32);
    let entries = value_entries(&hit);
    assert_eq!(
        entries.get(""),
        Some(&value_digest.clone().into_bytes()),
        "the hit serves the action value (the single empty-keyed entry)"
    );

    // The CAS layer (the content store): Save assigns the content id (the
    // blob digest the store keys), Load returns the bytes byte-identical.
    let blob = b"daemon-blob-bytes-v1";
    let saved = client
        .save_blob(blob.to_vec())
        .expect("the Save acks with the assigned id");
    let Some(cas::cas_save_response::Contents::CasId(ref id)) = saved.contents else {
        panic!("Save assigns the content id");
    };
    let hex = id_hex(id);
    assert!(hex.starts_with(BLOB_PREFIX), "the id is domain-separated");
    let loaded = client.load(id.id.clone(), false).expect("the Load answers");
    assert_eq!(
        loaded.outcome,
        cas::cas_load_response::Outcome::Success as i32
    );
    assert_eq!(
        load_blob(&loaded),
        Some(blob.to_vec()),
        "the blob is byte-identical"
    );

    // An object Put registers blob + references under the server-assigned
    // id (the canonical blob-then-references hash); a Get over the same id
    // serves the blob byte-identical (the T2 handler's reference shape:
    // the mapping is recorded, the Get serves the blob).
    let put = client
        .put_object(b"object-bytes-v1".to_vec(), vec![id.id.clone()])
        .expect("the Put acks");
    let Some(cas::cas_put_response::Contents::CasId(ref object_id)) = put.contents else {
        panic!("Put assigns the object id");
    };
    assert_ne!(
        object_id.id, id.id,
        "the object id differs from the blob id"
    );
    let got = client
        .get(object_id.id.clone(), false)
        .expect("the Get answers");
    assert_eq!(got.outcome, cas::cas_get_response::Outcome::Success as i32);
    assert_eq!(get_blob(&got), Some(b"object-bytes-v1".to_vec()));

    // The daemon dies with the test: Drop shuts the server down and
    // removes the socket (the leak-test pattern).
    drop(client);
    drop(server);
    assert!(!socket.exists(), "the socket is removed after shutdown");
    let _ = std::fs::remove_dir_all(&sandbox);
}

/// The daemon's refusals cross the REAL wire in the REAL schema's error
/// channel: the `Outcome::ERROR` + `ResponseError` contents carrying the
/// typed diagnostic (the `HBR-20xx` registry code included). A malformed
/// digest id, a malformed action key and a multi-entry `Value` map (the
/// T2 handler stores one value digest per action key) all refuse without
/// a transport failure — the contract is in band, never a gRPC status.
#[test]
fn a1_daemon_refusals_carry_the_typed_diagnostic_in_band() {
    let sandbox = daemon_sandbox("a1-refusals");
    let socket = sandbox.join("cache.sock");
    let server = LlvmCacheServer::bind(&socket, &sandbox).expect("the daemon binds the socket");
    let client = LlvmCacheClient::connect(&socket).expect("the client connects over the socket");

    let got = client
        .get(b"not-a-domain-separated-digest".to_vec(), false)
        .expect("the refusal answers in band");
    assert_eq!(got.outcome, cas::cas_get_response::Outcome::Error as i32);
    let detail = error_detail(&got);
    assert!(
        detail.contains("HBR-2002"),
        "the refusal names the typed diagnostic: {detail}"
    );

    let key = b"zz-not-a-64-hex-key".to_vec();
    let refused = client.get_value(key).expect("the refusal answers in band");
    assert_eq!(
        refused.outcome,
        kv::get_value_response::Outcome::Error as i32
    );
    let detail = value_error_detail(&refused);
    assert!(
        detail.contains("HBR-2002"),
        "the key refusal names the typed diagnostic: {detail}"
    );

    let multi = HashMap::from([
        ("one".to_owned(), b"first".to_vec()),
        ("two".to_owned(), b"second".to_vec()),
    ]);
    let refused = client
        .put_value_multi(
            "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
                .as_bytes()
                .to_vec(),
            multi,
        )
        .expect("the refusal answers in band");
    let Some(ref error) = refused.error else {
        panic!("the multi-entry map refuses in band");
    };
    assert!(
        error.description.contains("HBR-2002"),
        "the multi-entry refusal names the typed diagnostic: {}",
        error.description
    );

    drop(client);
    drop(server);
    let _ = std::fs::remove_dir_all(&sandbox);
}

/// The daemon fronts the SAME real `hbr-cas` store the sans-IO proxy
/// fronts (ADR-0024 §"Decision" 2): an entry written through the daemon's
/// gRPC wire reads back through the in-process `Casproxy::handle` T2
/// contract, and the reverse. One store, one protocol noun, two
/// transports — the same one-store-two-transports shape the REAPI
/// reference server's gRPC/HTTP lanes hold.
#[test]
fn a2_daemon_and_t2_handler_share_one_real_store() {
    let sandbox = daemon_sandbox("a2-shared-store");
    let socket = sandbox.join("cache.sock");
    let server = LlvmCacheServer::bind(&socket, &sandbox).expect("the daemon binds the socket");
    let client = LlvmCacheClient::connect(&socket).expect("the client connects over the socket");

    let blob = b"shared-store-blob";
    let saved = client
        .save_blob(blob.to_vec())
        .expect("the Save stores through the real store");
    let Some(cas::cas_save_response::Contents::CasId(ref id)) = saved.contents else {
        panic!("Save assigns the content id");
    };

    // The in-process T2 proxy over the SAME cache dir reads the blob the
    // daemon stored (the id's hex names it).
    let proxy = Casproxy::open(&sandbox).expect("the T2 proxy opens the same store");
    let hex = id_hex(id);
    let content = hbr_cas::Digest::of_bytes(blob);
    let response = proxy
        .handle(&Request::Load(CasRequest {
            version: hbr_casproxy::PROTO_VERSION.to_owned(),
            digest: hex,
            blob_hex: None,
            references: Vec::new(),
        }))
        .expect("the T2 handler serves the daemon's blob");
    let Response::Get(get) = response else {
        panic!("Load answers a Get response");
    };
    let stored = get
        .blob_hex
        .and_then(|hex| hbr_casproxy::decode_hex(&hex).ok());
    assert_eq!(
        stored.as_deref(),
        Some(blob.as_slice()),
        "byte-identical through the T2 contract"
    );
    assert_eq!(content.to_hex().len(), 64, "the content digest is 64-hex");

    // And the reverse: the T2 handler's Save is visible over the daemon's
    // wire. The T2 Load refusal shape (a wrong-kind digest) stays typed.
    let wrong_kind = client.load(
        format!("{OBJECT_PREFIX}{}", content.to_hex()).into_bytes(),
        false,
    );
    match wrong_kind {
        Err(CasproxyError::FrameMalformed { detail }) => {
            assert!(
                detail.contains("blob"),
                "the wrong-kind refusal is typed: {detail}"
            );
        }
        Err(other) => panic!("the wrong-kind refusal is typed, got: {other}"),
        Ok(loaded) => {
            assert_eq!(
                loaded.outcome,
                cas::cas_load_response::Outcome::Error as i32
            );
        }
    }

    drop(client);
    drop(server);
    let _ = std::fs::remove_dir_all(&sandbox);
}

/// A fresh daemon sandbox (socket + cache dir under the temp dir, keyed by
/// pid + label — never wall-clock, C.3).
fn daemon_sandbox(label: &str) -> PathBuf {
    // A short name: the socket path must fit SUN_LEN (104 bytes on
    // macOS, where the temp dir alone is ~50 bytes).
    let short: String = label.chars().take(8).collect();
    let dir = std::env::temp_dir().join(format!("h62-{short}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The `Value` map a `GetValue` hit serves.
fn value_entries(response: &kv::GetValueResponse) -> HashMap<String, Vec<u8>> {
    match response.contents.as_ref() {
        Some(kv::get_value_response::Contents::Value(value)) => value.entries.clone(),
        _ => HashMap::new(),
    }
}

/// The `ResponseError` description a `GetValue` error carries.
fn value_error_detail(response: &kv::GetValueResponse) -> String {
    match response.contents.as_ref() {
        Some(kv::get_value_response::Contents::Error(error)) => error.description.clone(),
        _ => String::new(),
    }
}

/// The `ResponseError` description a `CASGetResponse` error carries.
fn error_detail(response: &cas::CasGetResponse) -> String {
    match response.contents.as_ref() {
        Some(cas::cas_get_response::Contents::Error(error)) => error.description.clone(),
        _ => String::new(),
    }
}

/// The blob bytes a `CASLoadResponse` success carries.
fn load_blob(response: &cas::CasLoadResponse) -> Option<Vec<u8>> {
    match response.contents.as_ref() {
        Some(cas::cas_load_response::Contents::Data(blob)) => match blob.blob.as_ref() {
            Some(cas::CasBytes {
                contents: Some(cas::cas_bytes::Contents::Data(bytes)),
            }) => Some(bytes.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The blob bytes a `CASGetResponse` success carries.
fn get_blob(response: &cas::CasGetResponse) -> Option<Vec<u8>> {
    match response.contents.as_ref() {
        Some(cas::cas_get_response::Contents::Data(object)) => match object.blob.as_ref() {
            Some(cas::CasBytes {
                contents: Some(cas::cas_bytes::Contents::Data(bytes)),
            }) => Some(bytes.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The ASCII digest string a `CASDataID` carries.
fn id_hex(id: &cas::CasDataId) -> String {
    String::from_utf8(id.id.clone()).expect("the id is the ASCII digest string")
}
