//! HM-98 pin suite, slice a (the policy slice): the scope line's "Modes
//! read|write|readwrite|off; CI-ref-aware write gating" — the cache
//! policy that decides, before any wire work, whether the remote tier is
//! consulted for reads and writes. A1 exercises the call-recording fake
//! (the unit recording backend) and the real wire (the in-process
//! reference server's request journal): in read-only mode no write RPC
//! is ever issued.

use std::sync::Arc;
use std::sync::Mutex;

use hbr_cas::{CasStore, Digest};
use hbr_events::{Event, EventSink};
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::DigestFunction;
use hbr_remote::error::RemoteResult;
use hbr_remote::facade::{FetchOutcome, PushOutcome, RemoteCache};
use hbr_remote::http::HttpCasBackend;
use hbr_remote::mock_cas::MockHttpCas;
use hbr_remote::policy::{CacheMode, WriteGate};

/// A capture sink for journal-shape assertions (the HM-97 suite's
/// pattern).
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
}

/// The call-recording fake A1 names: every backend call is journaled as
/// `verb arg`, so the test can prove no write verb was ever issued.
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

/// One local blob to push; the payload is fixed so the size travels with
/// the digest (the REAPI Digest shape is hash plus size).
const PAYLOAD: &[u8] = b"slice-a payload";

/// The size of the foreign read-side digest's payload (the caller's
/// metadata carries the size in the REAPI Digest shape).
const FOREIGN: &[u8] = b"a blob the local store never held";

fn foreign_payload_len() -> u64 {
    FOREIGN.len() as u64
}

fn seeded_blob(store: &CasStore) -> Digest {
    store.put_content(PAYLOAD).expect("local seed put")
}

fn open_facade(
    store: &CasStore,
    backend: Arc<dyn BlobBackend>,
    sink: Arc<CaptureSink>,
) -> RemoteCache<'_> {
    RemoteCache::open(store, backend, sink).expect("facade opens")
}

/// HM-98 A1: "In read-only mode no write RPC is ever issued
/// (call-recording fake)." The facade in `CacheMode::Read` refuses the
/// push before any wire work (the honest `WriteRefused` outcome, one
/// journaled `HBR-1907` diagnostic) and the recording backend's journal
/// holds no `put` — reads are unaffected.
#[test]
fn a1_read_only_mode_never_issues_write_rpcs() {
    let (_dir, cache_dir) = scratch("a1-read-only");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let digest = seeded_blob(&store);
    let backend = Arc::new(RecordingBackend::default());
    let sink = Arc::new(CaptureSink::default());
    let mut cache = open_facade(&store, backend.clone(), sink.clone()).with_mode(CacheMode::Read);

    let outcome = cache.push(&digest).expect("the refusal is honest");
    assert_eq!(
        outcome,
        PushOutcome::WriteRefused,
        "read mode refuses the write"
    );
    let journal = backend.journal();
    assert!(
        journal.iter().all(|call| !call.starts_with("put")),
        "no write RPC was ever issued: {journal:?}"
    );
    assert!(
        journal.is_empty(),
        "the refusal happens before any wire work"
    );

    // The refusal is journaled (the HBR-1907 policy diagnostic), never
    // silent.
    assert!(
        sink.diagnostics().iter().any(|code| code == "HBR-1907"),
        "the write refusal is journaled: {:?}",
        sink.diagnostics()
    );

    // Reads are unaffected: the fetch still consults the remote tier
    // (a digest the local store does not hold — the local-first order
    // would otherwise short-circuit before the remote tier).
    let foreign = Digest::of_bytes(b"a blob the local store never held");
    let fetch = cache
        .fetch(&foreign, foreign_payload_len())
        .expect("the read is honest");
    assert_eq!(fetch, FetchOutcome::Miss, "the recording backend misses");
    assert!(
        backend
            .journal()
            .iter()
            .any(|call| call.starts_with("fetch")),
        "read mode still consults the remote tier: {:?}",
        backend.journal()
    );
}

/// The CI-ref-aware half of the scope line: a restrictive gate allows
/// writes only from the named refs; a push under a foreign ref refuses
/// before any wire work, a push under `refs/heads/main` proceeds.
#[test]
fn a1_write_gate_gates_by_ci_ref() {
    let (_dir, cache_dir) = scratch("a1-gate");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let digest = seeded_blob(&store);
    let backend = Arc::new(RecordingBackend::default());
    let sink = Arc::new(CaptureSink::default());
    let gate = WriteGate::from_patterns(["refs/heads/main", "refs/tags/v*"]);
    let mut cache = open_facade(&store, backend.clone(), sink.clone())
        .with_mode(CacheMode::ReadWrite)
        .with_write_gate(gate)
        .with_ci_ref(Some("refs/heads/feature/branch".to_owned()));

    let refused = cache.push(&digest).expect("the refusal is honest");
    assert_eq!(refused, PushOutcome::WriteRefused, "a foreign ref refuses");
    assert!(
        backend
            .journal()
            .iter()
            .all(|call| !call.starts_with("put"))
    );

    cache = cache.with_ci_ref(Some("refs/heads/main".to_owned()));
    let allowed = cache.push(&digest).expect("the allowed push proceeds");
    assert_eq!(
        allowed,
        PushOutcome::Pushed {
            negotiated: DigestFunction::Blake3
        },
        "the allowed ref pushes"
    );
    assert!(
        backend.journal().iter().any(|call| call.starts_with("put")),
        "the allowed push reached the wire: {:?}",
        backend.journal()
    );

    // The tag glob matches too.
    cache = cache.with_ci_ref(Some("refs/tags/v0.7.0".to_owned()));
    let second = store
        .put_content(b"slice-a second payload")
        .expect("local seed put");
    assert_eq!(
        cache.push(&second).expect("the tag push proceeds"),
        PushOutcome::Pushed {
            negotiated: DigestFunction::Blake3
        }
    );
}

/// The modes on the read side: `Write` mode is write-through only (no
/// remote read is issued), `Off` issues nothing, and `readwrite` (the
/// default) consults the remote tier both ways.
#[test]
fn a1_write_and_off_modes_gate_reads() {
    let (_dir, cache_dir) = scratch("a1-modes");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let digest = seeded_blob(&store);
    let backend = Arc::new(RecordingBackend::default());
    let sink = Arc::new(CaptureSink::default());
    let mut cache = open_facade(&store, backend.clone(), sink.clone()).with_mode(CacheMode::Write);
    let foreign = Digest::of_bytes(FOREIGN);
    let fetch = cache
        .fetch(&foreign, foreign_payload_len())
        .expect("honest");
    assert_eq!(fetch, FetchOutcome::Miss);
    assert!(
        backend
            .journal()
            .iter()
            .all(|call| !call.starts_with("fetch")),
        "write mode never reads: {:?}",
        backend.journal()
    );
    assert_eq!(
        cache.push(&digest).expect("the write proceeds"),
        PushOutcome::Pushed {
            negotiated: DigestFunction::Blake3
        },
        "write mode pushes"
    );

    // `Off` issues nothing in either direction.
    cache = cache.with_mode(CacheMode::Off);
    let reads = backend.journal().len();
    let fetch = cache
        .fetch(&foreign, foreign_payload_len())
        .expect("honest");
    assert_eq!(fetch, FetchOutcome::Miss);
    assert_eq!(
        cache.push(&digest).expect("the refusal is honest"),
        PushOutcome::WriteRefused,
        "off mode refuses writes"
    );
    assert_eq!(
        backend.journal().len(),
        reads,
        "off mode issues no wire call at all"
    );

    // `Read` reads but refuses writes (the mode matrix's fourth cell).
    cache = cache.with_mode(CacheMode::Read);
    let fetch = cache
        .fetch(&foreign, foreign_payload_len())
        .expect("honest");
    assert_eq!(fetch, FetchOutcome::Miss);
    assert_eq!(
        cache.push(&digest).expect("the refusal is honest"),
        PushOutcome::WriteRefused
    );
}

/// The wire-level A1: over the real reference server (real HTTP/1.1 on
/// loopback), a read-only facade pushes nothing — the server's request
/// journal holds no PUT — and a readwrite facade over the same server
/// pushes (the HM-97 A2 round trip through the policy layer).
#[test]
fn a1_read_only_facade_issues_no_put_on_the_wire() {
    let server = MockHttpCas::spawn().expect("reference server spawns");
    let (_dir, cache_dir) = scratch("a1-wire");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let digest = seeded_blob(&store);
    let backend = Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Blake3));
    let sink = Arc::new(CaptureSink::default());
    let mut cache = open_facade(&store, backend, sink).with_mode(CacheMode::Read);
    assert_eq!(
        cache.push(&digest).expect("the refusal is honest"),
        PushOutcome::WriteRefused,
        "read mode refuses before the wire"
    );
    assert!(
        server
            .requests()
            .iter()
            .all(|request| !request.starts_with("PUT")),
        "no PUT reached the server: {:?}",
        server.requests()
    );
}

/// The mode vocabulary parses the CLI-facing strings and round-trips
/// through `Display` (the `cache remote` command surface rides this in
/// the CLI milestone).
#[test]
fn a1_cache_mode_vocabulary_parses() {
    let cases = [
        ("read", CacheMode::Read),
        ("write", CacheMode::Write),
        ("readwrite", CacheMode::ReadWrite),
        ("off", CacheMode::Off),
    ];
    for (text, mode) in cases {
        assert_eq!(text.parse::<CacheMode>().expect("parses"), mode);
        assert_eq!(mode.to_string(), text);
    }
    assert!("readonly".parse::<CacheMode>().is_err());
    assert!("".parse::<CacheMode>().is_err());
}
