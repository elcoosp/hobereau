//! HM-97 pin suite, slice a: every acceptance pin is quoted verbatim in a
//! comment above the test that encodes it (docs/ARCHITECTURE.md A.12; the
//! HM-29/HM-96 synthesis pattern). The tests drive the REAL seams: a real
//! `CasStore` on a scratch directory, the real `HttpCasBackend` client over
//! real TCP against the pin's in-process reference server
//! ([`hbr_remote::mock_cas::MockHttpCas`], a real `TcpListener` speaking
//! the documented bazel-remote REST server half), and the real
//! `hbr_events::Journal`. A5 (recorded REAPI wire fixtures) rides the
//! gRPC slice; the digest-capability fixture consumed here is the recorded
//! S8 table (ADR-0030).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hbr_cas::{CasStore, Digest};
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal, JournalReader};
use hbr_remote::digest::DigestFunction;
use hbr_remote::facade::{FetchOutcome, RemoteCache};
use hbr_remote::http::HttpCasBackend;
use hbr_remote::mock_cas::MockHttpCas;

/// A scratch cache directory unique per test, kept alive by the guard.
fn scratch(label: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("scratch dir is creatable");
    let path = dir.path().join(label);
    std::fs::create_dir_all(&path).expect("scratch subdir is creatable");
    (dir, path)
}

/// A capture sink for journal-shape assertions; the real `Journal` is
/// exercised by the A2 test through [`JournalReader`].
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

fn journal_in(dir: &Path, id: &str) -> Journal {
    Journal::open(dir, &BuildId::parse(id).expect("build id")).expect("journal opens")
}

/// HM-97 A1: "A fetched blob is content-verified before use; a hash
/// mismatch quarantines it and falls back to local execution."
///
/// The reference server serves the WRONG body under the right key (the
/// fault injection); the facade must refuse to materialize the poisoned
/// bytes, quarantine them under the CAS root's quarantine convention,
/// journal the typed `HBR-1902` diagnostic and return the honest
/// `Quarantined` outcome — the build falls back to the local tier instead
/// of failing.
#[test]
fn a1_mismatched_fetch_quarantines_and_falls_back() {
    let (_guard, cache_dir) = scratch("a1");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let server = MockHttpCas::spawn().expect("mock server spawns");
    let blob = b"the real blob bytes";
    let digest = Digest::of_bytes(blob);
    server.serve_corrupted(
        &digest.to_hex(),
        blob.len() as u64,
        b"poisoned bytes".to_vec(),
    );

    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Blake3));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = RemoteCache::open(&store, backend, sink.clone()).expect("facade opens");

    let outcome = cache
        .fetch(&digest, blob.len() as u64)
        .expect("fetch falls back, never fails");
    assert_eq!(outcome, FetchOutcome::Quarantined, "mismatch quarantines");

    // The poisoned bytes never entered the local CAS under the BLAKE3 name.
    assert_eq!(
        store.get_content(&digest).expect("store read"),
        hbr_cas::Get::Miss,
        "quarantine, never materialize"
    );
    // The offending bytes sit under the CAS root's quarantine convention
    // (the HM-10 A4 `quarantine/` directory) with the refused key in the
    // name, for inspection.
    let rejected = store
        .root()
        .join("quarantine")
        .join(format!("{}.rejected", digest.to_hex()));
    assert_eq!(
        std::fs::read(&rejected).expect("quarantined bytes are inspectable"),
        b"poisoned bytes",
        "the received bytes are quarantined verbatim"
    );
    // The typed diagnostic surfaced (A1's verification refusal is a
    // journaled event, never a silent drop).
    assert!(
        sink.diagnostics().iter().any(|code| code == "HBR-1902"),
        "the mismatch journals HBR-1902, saw {:?}",
        sink.diagnostics()
    );
}

/// HM-97 A2: "Cache lookup order is local then remote; a remote hit is
/// verified, materialized into the local CAS and journaled with tier=L2."
///
/// tier=L2 is the remote tier of the event schema (`CacheTier::Remote`,
/// whose doc comment names hbr-remote as its arrival). The local tier is
/// consulted first: a local hit never crosses the wire (the reference
/// server's request log stays empty); a local miss rides the real HTTP
/// lane, is verified, materialized and journaled through the real
/// `Journal`.
#[test]
fn a2_local_then_remote_hit_materializes_and_journals() {
    let (_guard, cache_dir) = scratch("a2");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let server = MockHttpCas::spawn().expect("mock server spawns");
    let blob = b"lookup order blob";
    let digest = Digest::of_bytes(blob);
    server.put_blob(&digest.to_hex(), blob);

    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Blake3));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = RemoteCache::open(&store, backend, sink.clone()).expect("facade opens");

    // The remote hit: verified, materialized, journaled.
    let outcome = cache
        .fetch(&digest, blob.len() as u64)
        .expect("remote hit fetches");
    assert_eq!(
        outcome,
        FetchOutcome::RemoteHit {
            negotiated: DigestFunction::Blake3,
            size: blob.len() as u64,
        },
        "the remote hit carries the negotiated function"
    );
    assert_eq!(
        store.get_content(&digest).expect("store read"),
        hbr_cas::Get::Hit(blob.to_vec()),
        "the hit is materialized into the local CAS"
    );
    assert_eq!(
        sink.hits(),
        vec![(digest.to_hex(), CacheTier::Remote)],
        "the remote hit journals with the remote tier (L2)"
    );

    // The local tier is consulted FIRST: the second fetch of the same
    // blob is a local hit and never crosses the wire (the request journal
    // gains nothing after the first fetch's single GET).
    let after_remote = server.requests().len();
    let outcome = cache
        .fetch(&digest, blob.len() as u64)
        .expect("second fetch");
    assert_eq!(outcome, FetchOutcome::LocalHit, "the local tier wins");
    assert_eq!(
        server.requests().len(),
        after_remote,
        "the local hit issues no remote GET, saw {:?}",
        server.requests()
    );

    // The same record the facade emitted round-trips through the REAL
    // journal: the HM-11 journal is the durable form of the tier=L2
    // record, so emit the facade's event shape, drop (the writer drains
    // on close) and replay it.
    let journal_dir = cache_dir.join("journal-a2");
    let journal = journal_in(&journal_dir, "a2-build");
    journal.emit(Event::CacheHit {
        action_id: String::new(),
        key: digest.to_hex(),
        tier: CacheTier::Remote,
        cost_ms: None,
    });
    drop(journal);
    let entries = JournalReader::read_all(&journal_dir.join("journals/a2-build.ndjson"))
        .expect("journal replays");
    let hit = entries.iter().find_map(|entry| match &entry.event {
        Event::CacheHit { key, tier, .. } if *tier == CacheTier::Remote => Some(key.clone()),
        _ => None,
    });
    assert_eq!(
        hit.as_deref(),
        Some(digest.to_hex().as_str()),
        "the real journal records the tier=remote hit"
    );
}

/// HM-97 A3: "A remote outage degrades to local-only with one journaled
/// warning and no build failure (fault injection)."
///
/// The fault injection closes the reference server's listener; the facade
/// must return the honest local-only miss (an `Ok`, never an error),
/// journal exactly ONE `HBR-1901` warning and keep the local tier usable.
#[test]
fn a3_outage_degrades_to_local_only_with_one_warning() {
    let (_guard, cache_dir) = scratch("a3");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let server = MockHttpCas::spawn().expect("mock server spawns");
    let blob = b"outage blob";
    let digest = Digest::of_bytes(blob);
    server.put_blob(&digest.to_hex(), blob);

    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Blake3));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = RemoteCache::open(&store, backend, sink.clone()).expect("facade opens");

    // The outage: the listener closes before the fetch.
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
    // The local tier still works during the outage: a locally present blob
    // is served without touching the (dead) wire.
    let local_bytes = b"a local blob during the outage";
    store.put_content(local_bytes).expect("local put");
    let local = Digest::of_bytes(local_bytes);
    let outcome = cache
        .fetch(&local, local_bytes.len() as u64)
        .expect("local tier survives the outage");
    assert_eq!(outcome, FetchOutcome::LocalHit);
}

/// HM-97 A4: "Digest-function negotiation selects BLAKE3 when advertised,
/// else SHA-256, transparently with a persisted mapping."
///
/// Two halves. (1) The negotiation decision per recorded server row: the
/// S8 capability table (ADR-0030) is the recorded fixture and every row
/// pins `DigestFunction::negotiate`. (2) The SHA-256 fallback e2e: a
/// BLAKE3-identified blob pushed to a SHA-256-only backend records the
/// mapping persistently, and a fetch on a fresh store that names the
/// remote key is verified on both digests, materialized under its BLAKE3
/// name and leaves the mapping persisted on that store too.
#[test]
fn a4_negotiation_selects_per_recorded_capabilities() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/remote/digest-capabilities.json");
    let raw = std::fs::read_to_string(&fixture).expect("recorded capability table reads");
    let value: serde_json::Value = serde_json::from_str(&raw).expect("fixture is valid JSON");
    let rows = value["recorded"].as_array().expect("recorded rows").clone();
    assert!(rows.len() >= 4, "the four S8 server families are recorded");
    for row in rows {
        let advertised: Vec<DigestFunction> = row["capabilities_digest_functions"]
            .as_array()
            .expect("advertised list")
            .iter()
            .map(|value| {
                DigestFunction::parse_name(value.as_str().expect("function name"))
                    .expect("recorded function parses")
            })
            .collect();
        let expected = DigestFunction::parse_name(row["negotiated"].as_str().expect("negotiated"))
            .expect("negotiated function parses");
        assert_eq!(
            DigestFunction::negotiate(&advertised),
            Some(expected),
            "negotiation must match the recorded decision for {}",
            row["server"].as_str().expect("server name")
        );
    }
}

#[test]
fn a4_sha256_lane_persists_the_mapping() {
    let (_guard, cache_dir_a) = scratch("a4-push");
    let store_a = CasStore::open(&cache_dir_a).expect("store a opens");
    let server = MockHttpCas::spawn().expect("mock server spawns");
    let blob = b"the sha256 fallback blob";
    let digest = Digest::of_bytes(blob);
    store_a
        .put_content(blob)
        .expect("the blob lands in store a first");

    // Store A pushes to a SHA-256-only backend (bazel-remote, per the
    // recorded table): the SHA-256 key is computed lazily, the bytes are
    // uploaded under it and the mapping is persisted.
    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Sha256));
    let sink = Arc::new(CaptureSink::default());
    let mut cache_a = RemoteCache::open(&store_a, backend.clone(), sink.clone()).expect("a opens");
    let outcome = cache_a.push(&digest).expect("push");
    assert!(matches!(
        outcome,
        hbr_remote::facade::PushOutcome::Pushed { .. }
    ));
    let uploaded = server
        .requests()
        .iter()
        .any(|request| request.starts_with("PUT /cache/blobs/"));
    assert!(
        uploaded,
        "the blob crossed the wire, saw {:?}",
        server.requests()
    );
    // The mapping is PERSISTED: a fresh reader of store A's cache root
    // finds the pair without re-hashing.
    let map = hbr_remote::mapping::DigestMap::open(store_a.root()).expect("map reopens");
    let sha256 = map
        .lookup_sha256(&digest.to_hex())
        .expect("the pushed pair is persisted");

    // Store B (a fresh CAS root, no mapping of its own) fetches with the
    // traveled remote key: verified on SHA-256 AND on the BLAKE3 identity,
    // materialized under the BLAKE3 name, mapping persisted on B.
    let (_guard_b, cache_dir_b) = scratch("a4-fetch");
    let store_b = CasStore::open(&cache_dir_b).expect("store b opens");
    let sink_b = Arc::new(CaptureSink::default());
    let mut cache_b = RemoteCache::open(&store_b, backend, sink_b).expect("b opens");
    let outcome = cache_b
        .fetch_with_key(&digest, blob.len() as u64, sha256)
        .expect("sha256 fetch");
    assert_eq!(
        outcome,
        FetchOutcome::RemoteHit {
            negotiated: DigestFunction::Sha256,
            size: blob.len() as u64,
        },
        "the sha256 lane serves the hit"
    );
    assert_eq!(
        store_b.get_content(&digest).expect("store read"),
        hbr_cas::Get::Hit(blob.to_vec()),
        "materialized under the BLAKE3 name"
    );
    let map_b = hbr_remote::mapping::DigestMap::open(store_b.root()).expect("map b reopens");
    assert_eq!(
        map_b.lookup_sha256(&digest.to_hex()),
        Some(sha256),
        "the mapping persisted on the fetching store too"
    );
}

/// The honest-miss contract of ADR-0030 decision 3: a SHA-256-keyed fetch
/// with no recorded mapping never re-hashes the CAS nor contacts the
/// wire — it is an honest miss.
#[test]
fn a4_sha256_fetch_without_mapping_is_an_honest_miss() {
    let (_guard, cache_dir) = scratch("a4-miss");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let server = MockHttpCas::spawn().expect("mock server spawns");
    let digest = Digest::of_bytes(b"never pushed anywhere");
    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Sha256));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = RemoteCache::open(&store, backend, sink).expect("facade opens");
    let outcome = cache.fetch(&digest, 21).expect("honest miss");
    assert_eq!(outcome, FetchOutcome::Miss);
    assert!(
        server.requests().is_empty(),
        "no wire traffic without a remote key, saw {:?}",
        server.requests()
    );
}
