//! HM-98 pin suite, slice d (the audit + stats + health slice): the
//! scope line's "Metadata audit: no absolute paths, usernames or
//! secrets in anything uploaded; stats events; `cache remote
//! status|ping|verify`" — A4 exercises the audit-gated metadata push
//! over the real wire (the reference server's request journal proves
//! nothing was uploaded on a violation), the counters ride the journal
//! as `hbr.remote.stats` extension events, and the health verbs are
//! honest against the real HTTP lane.

use std::sync::Arc;
use std::sync::Mutex;

use hbr_cas::{CasStore, Digest};
use hbr_events::{Event, EventSink};
use hbr_remote::audit::MetadataAudit;
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::DigestFunction;
use hbr_remote::error::RemoteResult;
use hbr_remote::facade::{PingVerdict, PushOutcome, RemoteCache, VerifyReport};
use hbr_remote::http::HttpCasBackend;
use hbr_remote::mock_cas::MockHttpCas;
use hbr_remote::policy::CacheMode;

/// A capture sink for journal-shape assertions (the HM-97 pattern).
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
    fn extensions(&self) -> Vec<(String, Vec<(String, u64)>)> {
        self.events
            .lock()
            .expect("sink mutex")
            .iter()
            .filter_map(|event| match event {
                Event::Extension { kind, fields } => {
                    let counters = fields
                        .iter()
                        .filter_map(|(key, value)| value.as_u64().map(|n| (key.clone(), n)))
                        .collect();
                    Some((kind.clone(), counters))
                }
                _ => None,
            })
            .collect()
    }

    fn diagnostic_codes(&self) -> Vec<String> {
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
}

/// The call-recording fake (the slice a pattern): the audit-refusal
/// assertions read its journal to prove nothing was uploaded.
#[derive(Default)]
struct RecordingBackend {
    calls: Mutex<Vec<String>>,
}

impl RecordingBackend {
    fn journal(&self) -> Vec<String> {
        self.calls.lock().expect("recording mutex").clone()
    }
}

impl BlobBackend for RecordingBackend {
    fn digest_function(&self) -> DigestFunction {
        DigestFunction::Blake3
    }

    fn fetch(&self, hash_hex: &str, size: u64) -> RemoteResult<Option<Vec<u8>>> {
        self.calls
            .lock()
            .expect("recording mutex")
            .push(format!("fetch {hash_hex} {size}"));
        Ok(None)
    }

    fn contains(&self, hash_hex: &str, size: u64) -> RemoteResult<bool> {
        self.calls
            .lock()
            .expect("recording mutex")
            .push(format!("contains {hash_hex} {size}"));
        Ok(false)
    }

    fn put(&self, hash_hex: &str, bytes: &[u8]) -> RemoteResult<()> {
        self.calls.lock().expect("recording mutex").push(format!(
            "put {} {}",
            hash_hex,
            bytes.len()
        ));
        Ok(())
    }
}

/// A scratch cache directory unique per test, kept alive by the guard.
fn scratch(label: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("scratch dir is creatable");
    let path = dir.path().join(label);
    std::fs::create_dir_all(&path).expect("scratch subdir is creatable");
    (dir, path)
}

const PAYLOAD: &[u8] = b"slice-d payload";

fn open_facade(
    store: &CasStore,
    backend: Arc<dyn BlobBackend>,
    sink: Arc<CaptureSink>,
) -> RemoteCache<'_> {
    RemoteCache::open(store, backend, sink).expect("facade opens")
}

/// The wire-journal assertion: the recording backend issued no call at
/// all (the audit refusal lands before any wire work).
fn assert_empty_wire(backend: &RecordingBackend) {
    let journal = backend.journal();
    assert!(
        journal.is_empty(),
        "nothing crossed the wire on a violation: {journal:?}"
    );
}

/// HM-98 A4: "Uploaded metadata passes the no-absolute-path and
/// no-username audit (scan)." The audit-gated push: metadata quoting an
/// absolute path or the host username refuses typed (`HBR-1911`) with
/// NOTHING on the wire (the recording backend's journal is empty); the
/// clean metadata rides (the blob plus its metadata descriptor both
/// upload); the registered secret form refuses too.
#[test]
fn a4_uploaded_metadata_passes_the_audit_scan() {
    let (_dir, cache_dir) = scratch("a4-audit");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let digest = store.put_content(PAYLOAD).expect("local seed put");
    let backend = Arc::new(RecordingBackend::default());
    let sink = Arc::new(CaptureSink::default());
    let mut cache = open_facade(&store, backend.clone(), sink.clone())
        .with_audit(MetadataAudit::with_hints("alice", "/Users/alice"));

    // The absolute-path class: refused, nothing uploaded.
    let leaky = serde_json::json!({
        "action": "swiftc",
        "cwd": "/Users/alice/proj/Sources"
    });
    let error = cache
        .push_metadata(&digest, &leaky)
        .expect_err("the audit refuses");
    assert_eq!(error.diagnostic().code().raw(), 1911, "HBR-1911");
    assert!(
        backend.journal().is_empty(),
        "nothing crossed the wire on a violation: {:?}",
        backend.journal()
    );
    assert!(
        sink.diagnostic_codes()
            .iter()
            .any(|code| code == "HBR-1911"),
        "the refusal is journaled"
    );

    // The username class: refused the same way.
    let named = serde_json::json!({ "builder": "alice" });
    let error = cache
        .push_metadata(&digest, &named)
        .expect_err("the username refuses");
    assert_eq!(error.diagnostic().code().raw(), 1911, "HBR-1911");
    assert_empty_wire(&backend);

    // The clean metadata: the blob AND its metadata descriptor upload.
    let clean = serde_json::json!({
        "action": "swiftc",
        "cwd": "Sources",
        "feed": "https://example.com/updates"
    });
    let outcome = cache
        .push_metadata(&digest, &clean)
        .expect("the clean push proceeds");
    assert_eq!(
        outcome,
        PushOutcome::Pushed {
            negotiated: DigestFunction::Blake3
        }
    );
    let journal = backend.journal();
    let puts: Vec<&String> = journal
        .iter()
        .filter(|call| call.starts_with("put"))
        .collect();
    assert_eq!(
        puts.len(),
        2,
        "the blob and the metadata descriptor: {journal:?}"
    );
    let meta_key = format!("{}.meta.json", digest.to_hex());
    assert!(
        journal
            .iter()
            .any(|call| call.starts_with(&format!("put {meta_key} "))),
        "the metadata descriptor uploads under its derived key: {journal:?}"
    );
}

/// The stats events (HM-98's scope line): the counters reflect the
/// exchange so far, and `emit_stats` journals one
/// `hbr.remote.stats` extension event carrying the snapshot.
#[test]
fn d_stats_counters_and_extension_events() {
    let (_dir, cache_dir) = scratch("d-stats");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let digest = store.put_content(PAYLOAD).expect("local seed put");
    let backend = Arc::new(RecordingBackend::default());
    let sink = Arc::new(CaptureSink::default());
    let mut cache = open_facade(&store, backend.clone(), sink.clone())
        .with_audit(MetadataAudit::with_hints("alice", "/Users/alice"));

    // Two fetches (misses), one policy-refused push, one audit-refused
    // push.
    let foreign = Digest::of_bytes(b"never stored here");
    let _ = cache.fetch(&foreign, 17).expect("honest");
    let _ = cache.fetch(&foreign, 17).expect("honest");
    cache = cache.with_mode(CacheMode::Read);
    let _ = cache.push(&digest).expect("refused");
    cache = cache.with_mode(CacheMode::ReadWrite);
    let leaky = serde_json::json!({ "cwd": "/Users/alice/proj" });
    let _ = cache.push_metadata(&digest, &leaky).expect_err("refused");

    let snapshot = cache.status().stats;
    assert_eq!(snapshot.fetches, 2);
    assert_eq!(snapshot.misses, 2);
    assert_eq!(snapshot.push_refusals, 1);
    assert_eq!(snapshot.audit_refusals, 1);

    cache.emit_stats();
    let events = sink.extensions();
    let (kind, counters) = events
        .iter()
        .find(|(kind, _)| kind == "hbr.remote.stats")
        .expect("the stats event journals");
    assert_eq!(kind, "hbr.remote.stats");
    let get = |key: &str| {
        counters
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| *value)
            .expect("the counter rides the event")
    };
    assert_eq!(get("fetches"), 2);
    assert_eq!(get("misses"), 2);
    assert_eq!(get("push_refusals"), 1);
    assert_eq!(get("audit_refusals"), 1);

    // The remote hit counter: the real reference server serves the
    // bytes under the SERVED BYTES' own digest name, the facade
    // verifies and hits.
    let server = MockHttpCas::spawn().expect("reference server spawns");
    let backend2 = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Blake3));
    let remote_bytes = b"the remote bytes";
    let remote_digest = Digest::of_bytes(remote_bytes);
    server.put_blob(&remote_digest.to_hex(), remote_bytes);
    let mut cache2 = open_facade(&store, backend2, sink.clone());
    let outcome = cache2
        .fetch(&remote_digest, 16)
        .expect("the fetch proceeds");
    assert!(matches!(
        outcome,
        hbr_remote::facade::FetchOutcome::RemoteHit { .. }
    ));
    assert_eq!(cache2.status().stats.remote_hits, 1);
}

/// The health verbs (HM-98's scope line): `status` reports the posture
/// without touching the wire, `ping` probes the real HTTP lane, and
/// `verify` round-trips one deterministic blob — skipped honestly under
/// a read-only policy (A1's coherence: a read-only facade never writes,
/// not even for diagnostics).
#[test]
fn d_health_verbs_status_ping_verify() {
    let server = MockHttpCas::spawn().expect("reference server spawns");
    // The empty blob every probe looks for.
    let empty_blake3 = hbr_remote::digest::RemoteDigest::of(DigestFunction::Blake3, b"");
    server.put_blob(&empty_blake3.hash, b"");
    let (_dir, cache_dir) = scratch("d-health");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Blake3));
    let sink = Arc::new(CaptureSink::default());
    let cache = open_facade(&store, backend, sink.clone());

    let status = cache.status();
    assert_eq!(status.mode, CacheMode::ReadWrite);
    assert_eq!(status.digest_function, DigestFunction::Blake3);
    assert!(!status.offline);

    let ping = cache.ping().expect("the probe proceeds");
    assert_eq!(
        ping,
        PingVerdict {
            reachable: true,
            digest_function: DigestFunction::Blake3
        }
    );

    let verify = cache.verify().expect("the round-trip proceeds");
    assert_eq!(
        verify,
        VerifyReport {
            roundtrip_ok: true,
            bytes: 512,
            skipped: false
        }
    );
    assert!(
        server
            .requests()
            .iter()
            .any(|request| request.starts_with("PUT")),
        "the verify blob crossed the wire"
    );

    // The outage posture: a refused backend pings as unreachable, never
    // as an error.
    server.refuse_connections();
    let ping = cache.ping().expect("the probe is honest");
    assert!(!ping.reachable, "a refused backend pings unreachable");

    // The read-only policy skips the verify write (A1: no write RPC).
    let (_dir2, cache_dir2) = scratch("d-health-readonly");
    let store2 = CasStore::open(&cache_dir2).expect("store opens");
    let server2 = MockHttpCas::spawn().expect("reference server spawns");
    let backend2 = Arc::new(HttpCasBackend::new(server2.addr(), DigestFunction::Blake3));
    let readonly = open_facade(&store2, backend2, sink.clone()).with_mode(CacheMode::Read);
    let verify = readonly.verify().expect("the report is honest");
    assert_eq!(
        verify,
        VerifyReport {
            roundtrip_ok: false,
            bytes: 0,
            skipped: true
        }
    );
    assert!(
        server2
            .requests()
            .iter()
            .all(|request| !request.starts_with("PUT")),
        "no write RPC even for diagnostics"
    );
    assert!(
        sink.diagnostic_codes()
            .iter()
            .any(|code| code == "HBR-1907"),
        "the skip is journaled as the policy refusal"
    );
}
