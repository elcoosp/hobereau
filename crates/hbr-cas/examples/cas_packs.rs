//! HM-63 demo: the pack store end to end — append-only segments with the
//! manifest commit fence, crash recovery, the loose-store migration,
//! chunking of a large blob, and compaction. No macOS toolchain is
//! consulted; every seam is the real on-disk layout on Linux.
//!
//! Run: `cargo run -p hbr-cas --example cas_packs`

use std::io::Write as _;
use std::path::PathBuf;

use hbr_cas::{ChunkStore, Digest, Get, PackStore, migrate_loose_to_packs};

/// A scratch cache dir for the demo (fresh per run).
fn cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cas-packs-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Stage 1+2: append through the segments, then simulate a crash
/// mid-append (a torn tail record) and reopen — recovery truncates the
/// torn tail and reads observe the old pack, never a torn object (A1).
fn demo_append_and_crash(dir: &std::path::Path) {
    let mut store = PackStore::open(dir).expect("open pack store");
    let one = Digest::of_bytes(b"pack-payload-one");
    let two = Digest::of_bytes(b"pack-payload-two");
    store
        .append(&[(&one, b"pack-payload-one"), (&two, b"pack-payload-two")])
        .expect("append two blobs");
    println!("- segments: {:?}", store.segment_paths());
    println!(
        "- get(one): {} bytes; get(two): {} bytes; committed entries: {}",
        get_len(&store, &one),
        get_len(&store, &two),
        store.len()
    );

    let three = Digest::of_bytes(b"pack-payload-three");
    let tail = store.tail_path().expect("tail segment exists");
    let mut torn = vec![0u8]; // flags: raw
    torn.extend_from_slice(three.as_bytes());
    torn.extend_from_slice(&18u32.to_be_bytes()); // declared length
    torn.extend_from_slice(b"pack-pay"); // only 8 of the 18 declared bytes
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&tail)
        .expect("open the tail for fault injection");
    file.write_all(&torn).expect("write torn record prefix");
    let store = PackStore::open(dir).expect("reopen after crash");
    print!("- after crash, get(three): ");
    match store.get(&three).expect("get three after crash") {
        Get::Hit(_) => println!("Hit (UNEXPECTED — torn object leaked!)"),
        Get::Miss => println!("Miss — the crashed append never committed (A1)"),
    }
    println!("- the tail was truncated back to the committed records\n");
}

/// Stage 3: the loose-store migration (A2) — plant loose blobs, migrate,
/// verify equivalence, and see them read back through the pack.
fn demo_migration(dir: &std::path::Path) -> Vec<Digest> {
    let loose_store = hbr_cas::CasStore::open(dir).expect("open loose store");
    let mut loose_blobs = Vec::new();
    for i in 0..4u32 {
        let bytes: Vec<u8> = (0..96u32)
            .map(|k| u8::try_from(i.wrapping_mul(31).wrapping_add(k) % 251).unwrap_or(0))
            .collect();
        loose_blobs.push(loose_store.put_content(&bytes).expect("put loose blob"));
    }
    let report = migrate_loose_to_packs(dir).expect("migration");
    println!(
        "- migration: scanned {} migrated {} verified {} corrupt {} reclaimed {} bytes",
        report.scanned, report.migrated, report.verified, report.corrupt, report.bytes_reclaimed
    );
    // The migration is a separate writer (single-writer store); reopen to
    // observe its segments.
    let store = PackStore::open(dir).expect("reopen after migration");
    for digest in &loose_blobs {
        assert!(
            matches!(store.get(digest).expect("get migrated"), Get::Hit(_)),
            "the pack holds every migrated digest"
        );
    }
    println!("- the loose blobs now read back through the pack (digest-verified)\n");
    loose_blobs
}

/// Stage 4: chunking (A3) — the checked-in fixture binary chunks into
/// the pack; reassembly round-trips byte-for-byte.
fn demo_chunking(dir: &std::path::Path) {
    let fixture = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chunks/binary-a.bin"),
    )
    .expect("fixture binary-a.bin");
    let mut chunks = ChunkStore::open(dir).expect("open chunk store");
    let blob = chunks.put_blob(&fixture).expect("chunk the fixture");
    let round = chunks
        .reassemble(&blob)
        .expect("reassemble")
        .expect("the manifest exists");
    let chunk_count = chunks
        .manifest(&blob)
        .expect("manifest")
        .expect("the manifest exists")
        .chunks
        .len();
    println!(
        "- chunked the {}-byte fixture into {} chunks; reassembly round-trips: {}",
        fixture.len(),
        chunk_count,
        round == fixture
    );
}

/// Stage 5: compaction (A4) — GC over the reachable set reclaims the
/// unreferenced entries.
fn demo_compaction(dir: &std::path::Path, reachable: &[Digest]) {
    let mut store = PackStore::open(dir).expect("open pack store");
    let junk_payload = vec![0xA5u8; 4096];
    let junk = Digest::of_bytes(&junk_payload);
    store
        .append(&[(&junk, junk_payload.as_slice())])
        .expect("append unreachable junk");
    let report = store.compact(reachable).expect("compaction");
    println!(
        "- compaction: kept {}/{} entries, {} -> {} on-disk bytes (reclaimed {}), \
         the junk digest now reads {}",
        report.entries_kept,
        report.entries_before,
        report.bytes_before,
        report.bytes_after,
        report.bytes_before - report.bytes_after,
        match store.get(&junk).expect("get junk") {
            Get::Hit(_) => "Hit",
            Get::Miss => "Miss",
        }
    );
}

/// The byte length of the payload stored under `digest` (`Miss` → 0).
fn get_len(store: &PackStore, digest: &Digest) -> usize {
    match store.get(digest).expect("get") {
        Get::Hit(bytes) => bytes.len(),
        Get::Miss => 0,
    }
}

fn main() {
    let dir = cache_dir();
    println!("hbr-cas HM-63 demo — pack segments, migration, chunking, compaction\n");
    demo_append_and_crash(&dir);
    let reachable = demo_migration(&dir);
    demo_chunking(&dir);
    demo_compaction(&dir, &reachable);
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "\ndemo complete: segments + manifest fence, crash recovery, migration, chunking and compaction all ran over the real on-disk layout."
    );
}
