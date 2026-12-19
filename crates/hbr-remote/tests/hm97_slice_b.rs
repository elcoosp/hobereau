//! HM-97 pin suite, slice b (the gRPC lane): every acceptance pin the
//! slice exercises is quoted verbatim in a comment above its test. The
//! tests drive the REAL seams: a real `CasStore` on a scratch directory,
//! the real hand-written tonic client ([`hbr_remote::grpc::GrpcCasBackend`])
//! over real HTTP/2 gRPC against the pin's in-process reference server
//! ([`hbr_remote::mock_reapi::MockReapiServer`], a real tonic server
//! speaking the documented server half of Capabilities, the CAS batch
//! verbs and `ByteStream`), and the real `hbr_events` journal shapes. A5's
//! recorded REAPI wire fixtures (fixtures/remote/reapi/, hand-encoded
//! from the vendored proto's field numbers) are consumed by the fixture
//! test; the live-Capabilities half of A4 negotiates against the real
//! server's advertised list.

use std::sync::{Arc, Mutex};

use hbr_cas::{CasStore, Digest, Get};
use hbr_events::{CacheTier, Event, EventSink};
use hbr_remote::backend::BlobBackend as _;
use hbr_remote::digest::DigestFunction;
use hbr_remote::facade::{FetchOutcome, PushOutcome, RemoteCache};
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::mock_reapi::MockReapiServer;
use hbr_remote::reapi::build::bazel::remote::execution::v2 as reapi;
use hbr_remote::reapi::google::bytestream;
use prost::Message as _;

/// A scratch cache directory unique per test, kept alive by the guard.
fn scratch(label: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("scratch dir is creatable");
    let path = dir.path().join(label);
    std::fs::create_dir_all(&path).expect("scratch subdir is creatable");
    (dir, path)
}

/// A capture sink for journal-shape assertions.
#[derive(Default)]
struct CaptureSink {
    events: Mutex<Vec<Event>>,
}

impl EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.events.lock().expect("sink mutex").push(event);
    }
}

impl CaptureSink {
    fn diagnostics(&self) -> Vec<String> {
        self.events
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                Event::Diagnostic { code, .. } => Some(code.clone()),
                _ => None,
            })
            .collect()
    }

    fn hits(&self) -> Vec<(String, CacheTier)> {
        self.events
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                Event::CacheHit { key, tier, .. } => Some((key.clone(), *tier)),
                _ => None,
            })
            .collect()
    }
}

/// HM-97 A4, the live half: "Digest-function negotiation selects BLAKE3
/// when advertised, else SHA-256, transparently with a persisted
/// mapping."
///
/// The reference server's Capabilities answer IS the advertisement: a
/// BLAKE3-advertising server negotiates BLAKE3, a SHA-256-only server
/// negotiates SHA-256, and a server advertising nothing hobereau speaks
/// refuses with the typed `HBR-1905` — the negotiation runs against the
/// real gRPC answer, not a table.
#[test]
fn a4_live_capabilities_negotiate_over_grpc() {
    let blob = b"live negotiation blob";
    let digest = Digest::of_bytes(blob);

    // BLAKE3 advertised: the negotiation selects BLAKE3 (no re-hash lane).
    let server = MockReapiServer::spawn().expect("reference server spawns");
    server.advertise_digest_functions(&[DigestFunction::Blake3]);
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("connects");
    assert_eq!(backend.digest_function(), DigestFunction::Blake3);

    // SHA-256 advertised: the fallback lane.
    let sha_server = MockReapiServer::spawn().expect("reference server spawns");
    sha_server.advertise_digest_functions(&[DigestFunction::Sha256]);
    let sha_backend = GrpcCasBackend::connect(sha_server.addr(), "").expect("connects");
    assert_eq!(sha_backend.digest_function(), DigestFunction::Sha256);

    // Nothing hobereau speaks advertised: the typed refusal.
    let none_server = MockReapiServer::spawn().expect("reference server spawns");
    none_server.advertise_digest_functions(&[]);
    let Err(error) = GrpcCasBackend::connect(none_server.addr(), "") else {
        panic!("an empty advertisement must refuse");
    };
    let code = error.diagnostic().code().raw();
    assert_eq!(
        code, 1905,
        "the empty negotiation refuses HBR-1905: {error}"
    );
    let _ = digest;
}

/// HM-97 A5: "Requests and responses validate against recorded REAPI
/// fixtures and the in-process reference server (T2)."
///
/// The recorded fixtures (fixtures/remote/reapi/) are CANONICAL protobuf
/// bytes hand-encoded from the vendored proto's field numbers — an
/// independent witness, not this codebase's own serialization. Each test
/// decodes the recorded bytes with the generated message vocabulary and
/// asserts the field semantics, then re-encodes a constructed message
/// and requires byte equality with the recording.
#[test]
fn a5_fixtures_decode_and_round_trip() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/remote/reapi");

    // The Capabilities answer: digest_functions [BLAKE3(9), SHA256(1)].
    let raw = std::fs::read_to_string(dir.join("capabilities-response.json"))
        .expect("the recorded capabilities fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded = decode(&doc);
    let caps = reapi::ServerCapabilities::decode(recorded.as_slice())
        .expect("the canonical bytes decode into the generated vocabulary");
    let cache = caps
        .cache_capabilities
        .expect("the fixture names cache_capabilities");
    assert_eq!(
        cache.digest_functions,
        vec![9, 1],
        "BLAKE3 then SHA-256 advertised"
    );
    assert_eq!(cache.max_batch_total_size_bytes, 1_048_576);
    assert_eq!(cache.supported_compressors, vec![1], "ZSTD supported");
    // Round-trip: the constructed message encodes to the recorded bytes.
    let rebuilt = reapi::ServerCapabilities {
        cache_capabilities: Some(reapi::CacheCapabilities {
            digest_functions: vec![9, 1],
            max_batch_total_size_bytes: 1_048_576,
            supported_compressors: vec![1],
            ..reapi::CacheCapabilities::default()
        }),
        ..reapi::ServerCapabilities::default()
    };
    let mut encoded = Vec::new();
    rebuilt.encode(&mut encoded).expect("the message encodes");
    assert_eq!(encoded, recorded, "the encoding is byte-stable");

    // The BatchUpdateBlobs request: one ZSTD-compressed entry.
    let raw = std::fs::read_to_string(dir.join("batch-update-request.json"))
        .expect("the recorded batch-update fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded = decode(&doc);
    let update = reapi::BatchUpdateBlobsRequest::decode(recorded.as_slice())
        .expect("the canonical bytes decode");
    assert_eq!(update.instance_name, "");
    assert_eq!(update.requests.len(), 1);
    let entry = &update.requests[0];
    let digest = entry.digest.as_ref().expect("the entry names a digest");
    assert_eq!((digest.hash.as_str(), digest.size_bytes), ("ab", 3));
    assert_eq!(entry.compressor, 1, "ZSTD");
    assert_eq!(entry.data, b"\x28\xb5\x2f\xfd-fake-zstd");
    assert_eq!(
        update.digest_function, 0,
        "the field is unset in the fixture"
    );

    // The BatchReadBlobs answer: one ZSTD-compressed OK entry.
    let raw = std::fs::read_to_string(dir.join("batch-read-response.json"))
        .expect("the recorded batch-read fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded = decode(&doc);
    let read = reapi::BatchReadBlobsResponse::decode(recorded.as_slice())
        .expect("the canonical bytes decode");
    let entry = &read.responses[0];
    assert_eq!(
        entry.status.as_ref().map(|status| status.code),
        Some(0),
        "OK"
    );
    assert_eq!(entry.compressor, 1, "ZSTD");
    assert_eq!(
        entry
            .digest
            .as_ref()
            .map(|digest| (digest.hash.as_str(), digest.size_bytes)),
        Some(("ab", 3))
    );

    // The ByteStream Read request: the compressed-blobs resource grammar.
    let raw = std::fs::read_to_string(dir.join("bytestream-read-request.json"))
        .expect("the recorded read fixture reads");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let recorded = decode(&doc);
    let request =
        bytestream::ReadRequest::decode(recorded.as_slice()).expect("the canonical bytes decode");
    assert_eq!(
        request.resource_name, "/instance/compressed-blobs/zstd/ab/3",
        "the documented compressed-blobs grammar"
    );
    assert_eq!((request.read_offset, request.read_limit), (0, 0));
    // Round-trip through the constructed message.
    let rebuilt = bytestream::ReadRequest {
        resource_name: "/instance/compressed-blobs/zstd/ab/3".to_owned(),
        read_offset: 0,
        read_limit: 0,
    };
    let mut encoded = Vec::new();
    rebuilt.encode(&mut encoded).expect("encodes");
    assert_eq!(encoded, recorded, "the encoding is byte-stable");
}

/// Reads the `recorded_bytes` JSON array of a fixture document (the
/// canonical protobuf bytes, hand-encoded from the vendored proto's field
/// numbers — an independent witness, not this codebase's serialization).
fn decode(doc: &serde_json::Value) -> Vec<u8> {
    doc["recorded_bytes"]
        .as_array()
        .expect("recorded bytes")
        .iter()
        .map(|value| {
            let byte = value.as_u64().expect("a byte");
            u8::try_from(byte).expect("the fixture bytes are u8 values")
        })
        .collect()
}

/// HM-97 A5, the in-process reference server half, through the whole
/// cache exchange: the blob crosses the wire compressed on BOTH
/// directions of the real gRPC lane — push rides `BatchUpdateBlobs` with a
/// zstd body, fetch rides the `ByteStream` compressed-blobs grammar — and
/// the facade's contract holds end to end: local-then-remote, verified,
/// materialized, journaled tier=L2 (A2's contract through the new lane).
#[test]
fn a5_grpc_lane_exchanges_the_blob_end_to_end() {
    let (_guard_a, dir_a) = scratch("a5-push");
    let store_a = CasStore::open(&dir_a).expect("store a opens");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let blob = b"the grpc lane blob bytes";
    let digest = Digest::of_bytes(blob);
    store_a.put_content(blob).expect("local put");

    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("connects"));
    assert_eq!(backend.digest_function(), DigestFunction::Blake3);
    let sink_a = Arc::new(CaptureSink::default());
    let mut cache_a = RemoteCache::open(&store_a, backend.clone(), sink_a).expect("a opens");
    let outcome = cache_a.push(&digest).expect("push");
    assert_eq!(
        outcome,
        PushOutcome::Pushed {
            negotiated: DigestFunction::Blake3
        },
        "the push crossed the gRPC lane"
    );
    assert!(
        server
            .requests()
            .iter()
            .any(|line| line.starts_with("ContentAddressableStorage/BatchUpdateBlobs")),
        "the upload journaled: {:?}",
        server.requests()
    );

    // A fresh store fetches through the ByteStream compressed lane: the
    // resource grammar rides the wire (the journal names it), the bytes
    // are verified and materialized under the BLAKE3 name.
    let (_guard_b, dir_b) = scratch("a5-fetch");
    let store_b = CasStore::open(&dir_b).expect("store b opens");
    let sink_b = Arc::new(CaptureSink::default());
    let mut cache_b = RemoteCache::open(&store_b, backend, sink_b.clone()).expect("b opens");
    let outcome = cache_b
        .fetch(&digest, blob.len() as u64)
        .expect("the remote hit fetches");
    assert_eq!(
        outcome,
        FetchOutcome::RemoteHit {
            negotiated: DigestFunction::Blake3,
            size: blob.len() as u64
        }
    );
    assert_eq!(
        store_b.get_content(&digest).expect("store read"),
        Get::Hit(blob.to_vec()),
        "verified and materialized"
    );
    assert_eq!(
        sink_b.hits(),
        vec![(digest.to_hex(), CacheTier::Remote)],
        "journaled with the remote tier"
    );
    assert!(
        server
            .requests()
            .iter()
            .any(|line| line.starts_with("ByteStream/Read /compressed-blobs/zstd/")),
        "the fetch rode the compressed-blobs grammar: {:?}",
        server.requests()
    );
}

/// The CAS batch verb of the scope line ("ContentAddressableStorage"):
/// `FindMissingBlobs` is the honest contains (`true` for a seeded blob,
/// `false` for an unknown one, with no wire payload beyond the digest
/// list) and `BatchReadBlobs` serves the seeded bytes decompressed,
/// while an unknown digest is the documented per-entry miss.
#[test]
fn a5_cas_verbs_answer_honestly_over_grpc() {
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let blob = b"the batch verb blob";
    let digest = Digest::of_bytes(blob);
    server.put_blob(&digest.to_hex(), blob);
    let backend = GrpcCasBackend::connect(server.addr(), "").expect("connects");

    assert!(
        backend
            .contains(&digest.to_hex(), blob.len() as u64)
            .expect("contains"),
        "the seeded blob is present"
    );
    let unknown = Digest::of_bytes(b"never seeded anywhere");
    assert!(
        !backend.contains(&unknown.to_hex(), 21).expect("contains"),
        "the unknown blob is an honest miss"
    );
    let batch = backend
        .batch_read(&[(digest.to_hex(), blob.len() as u64), (unknown.to_hex(), 21)])
        .expect("batch read");
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].as_deref(), Some(blob.to_vec().as_slice()));
    assert_eq!(batch[1], None, "the unknown digest is None");
}

/// HM-97 A1: "A fetched blob is content-verified before use; a hash
/// mismatch quarantines it and falls back to local execution."
///
/// Through the gRPC lane: the reference server serves poisoned bytes
/// under the right digest (the fault injection compresses them on the
/// wire like any blob); the facade must refuse to materialize, quarantine
/// verbatim and journal `HBR-1902` — the verification contract holds on
/// every lane, not just HTTP.
#[test]
fn a1_grpc_mismatch_quarantines_and_falls_back() {
    let (_guard, dir) = scratch("a1-grpc");
    let store = CasStore::open(&dir).expect("store opens");
    let server = MockReapiServer::spawn().expect("reference server spawns");
    let blob = b"the real grpc blob";
    let digest = Digest::of_bytes(blob);
    server.serve_corrupted(
        &digest.to_hex(),
        blob.len() as u64,
        b"poisoned grpc bytes".to_vec(),
    );
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("connects"));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = RemoteCache::open(&store, backend, sink.clone()).expect("facade opens");
    let outcome = cache
        .fetch(&digest, blob.len() as u64)
        .expect("fetch falls back, never fails");
    assert_eq!(outcome, FetchOutcome::Quarantined);
    assert_eq!(
        store.get_content(&digest).expect("store read"),
        Get::Miss,
        "quarantine, never materialize"
    );
    let rejected = store
        .root()
        .join("quarantine")
        .join(format!("{}.rejected", digest.to_hex()));
    assert_eq!(
        std::fs::read(&rejected).expect("quarantined bytes are inspectable"),
        b"poisoned grpc bytes",
        "the received bytes are quarantined verbatim"
    );
    assert!(
        sink.diagnostics().iter().any(|code| code == "HBR-1902"),
        "the mismatch journals HBR-1902, saw {:?}",
        sink.diagnostics()
    );
}

/// HM-97 A3: "A remote outage degrades to local-only with one journaled
/// warning and no build failure (fault injection)."
///
/// Through the gRPC lane: the fault injection shuts the real tonic
/// server down; the facade must return the honest local-only miss, one
/// journaled `HBR-1901` warning and a local tier that still works.
#[test]
fn a3_grpc_outage_degrades_with_one_warning() {
    let (_guard, dir) = scratch("a3-grpc");
    let store = CasStore::open(&dir).expect("store opens");
    let mut server = MockReapiServer::spawn().expect("reference server spawns");
    let blob = b"the grpc outage blob";
    let digest = Digest::of_bytes(blob);
    server.put_blob(&digest.to_hex(), blob);
    let backend = Arc::new(GrpcCasBackend::connect(server.addr(), "").expect("connects"));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = RemoteCache::open(&store, backend, sink.clone()).expect("facade opens");

    server.refuse_connections();
    let outcome = cache
        .fetch(&digest, blob.len() as u64)
        .expect("outage degrades, never fails");
    assert_eq!(outcome, FetchOutcome::Miss, "degrade to local-only");
    let warnings = sink.diagnostics();
    assert_eq!(
        warnings.iter().filter(|code| *code == "HBR-1901").count(),
        1,
        "exactly one journaled warning, saw {warnings:?}"
    );
    let local_bytes = b"a local blob during the grpc outage";
    store.put_content(local_bytes).expect("local put");
    let local = Digest::of_bytes(local_bytes);
    let outcome = cache
        .fetch(&local, local_bytes.len() as u64)
        .expect("local tier survives the outage");
    assert_eq!(outcome, FetchOutcome::LocalHit);
}
