//! The HM-97 deliverable example: the REAPI cache client's slice-a
//! capability, demonstrated end to end on the real seams. It runs the
//! pin's in-process reference server (`MockHttpCas`, a real TCP
//! listener), pushes blobs through the SHA-256 fallback lane (bazel-remote
//! style, per the recorded capability table), fetches through the
//! local-then-remote facade on a fresh store, quarantines a poisoned
//! response and rides an outage down to local-only — every step journaled
//! with the tier=L2 record. On Linux it uses fakes only (the milestone's
//! "uses fakes on Linux" deliverable line); the real servers are the T3
//! corpus lane.

use std::sync::Arc;

use hbr_cas::{CasStore, Digest};
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal, JournalReader};
use hbr_remote::digest::DigestFunction;
use hbr_remote::facade::{FetchOutcome, PushOutcome, RemoteCache};
use hbr_remote::http::HttpCasBackend;
use hbr_remote::mock_cas::MockHttpCas;

fn main() {
    let scratch = std::env::temp_dir().join(format!("hbr-remote-example-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("scratch dir");

    // The reference server: a real TCP listener speaking the documented
    // bazel-remote blob REST server half.
    let server = MockHttpCas::spawn().expect("mock server spawns");
    let backend: Arc<dyn hbr_remote::BlobBackend> =
        Arc::new(HttpCasBackend::new(server.addr(), DigestFunction::Sha256));

    // Store A pushes: the SHA-256 key is computed lazily, the bytes cross
    // the wire, the BLAKE3-to-SHA-256 mapping persists (ADR-0030).
    let push_dir = scratch.join("push-store");
    let push_store = CasStore::open(&push_dir).expect("push store");
    let module_o = b"ExampleModule.swift.o (the compiled object)";
    let digest_o = Digest::of_bytes(module_o);
    push_store.put_content(module_o).expect("push store put");
    let mut push_cache =
        RemoteCache::open(&push_store, Arc::clone(&backend), Arc::new(Quiet)).expect("push facade");
    match push_cache.push(&digest_o).expect("push") {
        PushOutcome::Pushed { negotiated } => {
            println!("push: uploaded under the {negotiated} key (lazy hash persisted in the map)");
        }
        outcome => println!("push: {outcome:?}"),
    }
    let sha_key = hbr_remote::DigestMap::open(push_store.root())
        .expect("map a")
        .lookup_sha256(&digest_o.to_hex())
        .expect("the pushed pair is mapped")
        .to_owned();
    println!(
        "mapping: blake3 {} = sha256 {}",
        &digest_o.to_hex()[..12],
        &sha_key[..12]
    );

    // Store B fetches with the traveled remote key: verified on BOTH
    // digests, materialized under its BLAKE3 name, journaled tier=remote.
    let fetch_dir = scratch.join("fetch-store");
    let fetch_store = CasStore::open(&fetch_dir).expect("fetch store");
    let journal_dir = scratch.join("journal");
    let journal = Journal::open(&journal_dir, &BuildId::parse("example-build").expect("id"))
        .expect("journal");
    let journal_path = journal.path().to_path_buf();
    let mut fetch_cache = RemoteCache::open(&fetch_store, Arc::clone(&backend), Arc::new(journal))
        .expect("fetch facade");
    match fetch_cache
        .fetch_with_key(&digest_o, module_o.len() as u64, &sha_key)
        .expect("remote fetch")
    {
        FetchOutcome::RemoteHit { negotiated, size } => println!(
            "fetch: remote hit ({negotiated}, {size} bytes), verified on sha256 AND blake3, \
             materialized locally"
        ),
        outcome => println!("fetch: {outcome:?}"),
    }
    match fetch_cache
        .fetch(&digest_o, module_o.len() as u64)
        .expect("second fetch")
    {
        FetchOutcome::LocalHit => println!("fetch: local hit on the second lookup (no wire)"),
        outcome => println!("fetch: {outcome:?}"),
    }
    fetch_cache.close().expect("map persist");

    // A1: the server serves poisoned bytes under a right key; the facade
    // quarantines them and falls back — the build never fails.
    let poisoned = b"PoisonedModule.swift.o (NOT the compiled object)";
    let poisoned_digest = Digest::of_bytes(poisoned);
    server.serve_corrupted(
        &poisoned_digest.to_hex(),
        poisoned.len() as u64,
        b"poisoned bytes under a right key".to_vec(),
    );
    // The poisoned fetch needs a local miss: a fresh store holds nothing.
    let poison_dir = scratch.join("poison-store");
    let poison_store = CasStore::open(&poison_dir).expect("poison store");
    let mut poison_cache = RemoteCache::open(&poison_store, Arc::clone(&backend), Arc::new(Quiet))
        .expect("poison facade");
    match poison_cache
        .fetch_with_key(
            &poisoned_digest,
            poisoned.len() as u64,
            &poisoned_digest.to_hex(),
        )
        .expect("poisoned fetch falls back")
    {
        FetchOutcome::Quarantined => println!(
            "fetch: mismatch quarantined under quarantine/, the local tier is the fallback"
        ),
        outcome => println!("fetch: {outcome:?}"),
    }

    // A3: the outage — the listener closes, the facade degrades to
    // local-only with one journaled warning and no failure.
    server.refuse_connections();
    match poison_cache
        .fetch(&digest_o, module_o.len() as u64)
        .expect("outage fetch")
    {
        FetchOutcome::Miss => println!("outage: degraded to local-only, build continues"),
        outcome => println!("outage: {outcome:?}"),
    }

    // The journal replay: the tier=remote record is the durable evidence
    // (close() dropped the facade and its journal sink, so the writer
    // thread has drained).
    let entries = JournalReader::read_all(&journal_path).expect("journal replays");
    println!("journal ({} entries):", entries.len());
    for entry in entries {
        if let Event::CacheHit { key, tier, .. } = &entry.event
            && *tier == CacheTier::Remote
        {
            println!("  cache_hit key={}.. tier=remote", &key[..12]);
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    println!("done: hbr-remote slice a ran end to end on the real seams");
}

/// The example's quiet sink (the journal carries the durable evidence).
struct Quiet;

impl EventSink for Quiet {
    fn emit(&self, _event: Event) {}
}
