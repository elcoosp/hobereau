//! HM-63 acceptance pins (`milestones/HM-63.md`). Each pin is quoted
//! verbatim in the test that encodes it (ARCHITECTURE testing-tier
//! convention).
//!
//! Plan pins (milestones/HM-63.md):
//!
//! - **A1** "Reads after a crash during append observe either the old or
//!   the new pack, never a torn object (fault injection)."
//! - **A2** "The v1 loose store migrates to packs with digest-verified
//!   equivalence."
//! - **A3** "Large-blob chunking round-trips and reduces stored bytes for
//!   two similar binaries (fixture)."
//! - **A4** "GC reclaims space from unreferenced pack entries via
//!   compaction."
//!
//! The pack format (slice b, A2): append-only segments
//! (`pack-<seq>.pack`) of records
//! `[1-byte flags][32-byte digest][u32 BE stored length][stored bytes]`
//! plus a 4-byte CRC-32 tail over the record prefix (so a torn record is
//! decidable at scan time, not assumed away); the live segment set is
//! named by `pack.manifest`, which is the per-batch commit fence (temp +
//! atomic rename). Appends extend the tail segment in place (one
//! `write_all` per record, fsync at batch end), so append cost is
//! proportional to the new data, not the whole pack. Recovery on
//! [`PackStore::open`]: the manifest (or, when it is missing, the sorted
//! segment directory) is scanned, a torn trailing record in the tail is
//! truncated away (single-writer), and segment files the manifest does not
//! name — the garbage a crashed roll leaves — are removed.
//!
//! The fault injection in the A1 tests writes the exact bytes a crashed
//! writer leaves: a torn trailing record in the tail segment (header +
//! partial payload, no CRC), and a complete-but-uncommitted roll segment
//! that the manifest does not name yet.

use std::io::Write;
use std::path::PathBuf;

use hbr_cas::{Digest, Get, PackStore, migrate_loose_to_packs};

/// HM-63 A1 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "Reads after a crash during append observe either the old or the new
/// > pack, never a torn object (fault injection)."
///
/// The "old pack" half: append A (committed), then simulate a crash
/// mid-append of B by extending the tail segment in place with B's
/// header + only HALF of its payload and no CRC — the partial record a
/// crashed `write_all` leaves. Reopen (recovery): the torn tail is
/// truncated at the last whole record, `get(A)` is a `Hit`, `get(B)` is a
/// `Miss`, and no torn read surfaces.
#[test]
fn a1_crash_during_append_observes_old_pack_never_torn() {
    let dir = cache_dir("a1-crash-old");
    let mut store = PackStore::open(&dir).expect("open pack store");
    let a = Digest::of_bytes(b"A-payload-v1");
    store.append(&[(&a, b"A-payload-v1")]).expect("append A");
    assert!(
        matches!(store.get(&a).expect("get A"), Get::Hit(ref b) if b == b"A-payload-v1"),
        "A is committed before the crash"
    );

    // Simulate a crash mid-append of B: the tail segment grows by B's
    // record prefix — flags + digest + declared length, then only 5 of the
    // 16 declared payload bytes, no CRC tail. A crashed writer leaves
    // exactly this; no committed batch ever could.
    let b = Digest::of_bytes(b"B-payload-v2");
    let tail = store
        .tail_path()
        .expect("the tail segment exists after an append");
    let committed_len = std::fs::metadata(&tail).expect("tail metadata").len();
    drop(store);
    let mut torn = torn_record_prefix(&b, 16);
    torn.extend_from_slice(b"B-pay");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&tail)
        .expect("open tail for fault injection");
    file.write_all(&torn).expect("write torn record prefix");

    // Recovery: reopen. The torn tail is truncated at the last whole
    // record (A's); the manifest still names exactly the one segment.
    let store = PackStore::open(&dir).expect("reopen after crash");
    assert!(
        matches!(store.get(&a).expect("get A after crash"), Get::Hit(ref b) if b == b"A-payload-v1"),
        "after the crash, reads observe the OLD pack (A)"
    );
    assert!(
        matches!(store.get(&b).expect("get B after crash"), Get::Miss),
        "the crashed append of B never committed — B is a Miss, never a torn read"
    );
    assert_eq!(
        std::fs::metadata(&tail)
            .expect("tail metadata after recovery")
            .len(),
        committed_len,
        "the torn record was truncated away — the tail ends at A's whole record"
    );
    assert_eq!(store.len(), 1, "only A is indexed after recovery");
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-63 A1 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "Reads after a crash during append observe either the old or the new
/// > pack, never a torn object (fault injection)."
///
/// The "new pack" half: clean appends are observed as the new pack. Also
/// pins that a complete but uncommitted roll segment (a crash one
/// instruction before the manifest commit) is NOT observed — the manifest
/// is the commit fence, so the unreferenced segment is removed on open and
/// its entries are Misses — and the idempotent re-append (a digest already
/// in the pack is not duplicated).
#[test]
fn a1_clean_append_observes_new_pack_and_uncommitted_is_invisible() {
    let dir = cache_dir("a1-new-pack");
    let mut store = PackStore::open(&dir).expect("open pack store");
    let a = Digest::of_bytes(b"A-payload-v1");
    let b = Digest::of_bytes(b"B-payload-v2");
    store.append(&[(&a, b"A-payload-v1")]).expect("append A");
    store
        .append(&[(&b, b"B-payload-v2")])
        .expect("append B (clean)");
    assert!(
        matches!(store.get(&a).expect("get A"), Get::Hit(ref x) if x == b"A-payload-v1"),
        "the new pack holds A"
    );
    assert!(
        matches!(store.get(&b).expect("get B"), Get::Hit(ref x) if x == b"B-payload-v2"),
        "the new pack holds B (the clean append committed)"
    );

    // A crash one instruction before the manifest commit of a roll: a
    // COMPLETE segment (C's whole record, valid shape) exists on disk, but
    // the manifest still names only the first segment. Recovery: the
    // unreferenced segment is removed and C is a Miss — the old pack
    // stands until the manifest rename.
    let c = Digest::of_bytes(b"C-payload-v3");
    let uncommitted = dir.join("pack").join("v1").join("pack-000002.pack");
    std::fs::write(&uncommitted, full_record(&c, b"C-payload-v3"))
        .expect("write complete-but-uncommitted roll segment");
    let store = PackStore::open(&dir).expect("reopen");
    assert!(
        matches!(store.get(&c).expect("get C"), Get::Miss),
        "the uncommitted roll segment is invisible — C never committed"
    );
    assert!(
        !uncommitted.is_file(),
        "open removed the segment the manifest does not name"
    );
    assert_eq!(
        store.len(),
        2,
        "the committed pack still holds exactly A and B"
    );

    // Idempotent re-append: A is already in the pack; re-appending it does
    // not duplicate the record.
    let before = store.len();
    let mut store = PackStore::open(&dir).expect("reopen for idempotent re-append");
    store.append(&[(&a, b"A-payload-v1")]).expect("re-append A");
    assert_eq!(
        store.len(),
        before,
        "re-appending an existing digest does not duplicate it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-63 A2 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "The v1 loose store migrates to packs with digest-verified
/// > equivalence."
///
/// The v1 loose store (`<cache>/cas/v1`, both blob families — action-key
/// blobs and content blobs — share the one layout) migrates into the pack
/// store: every loose blob is appended to the segments, re-read through
/// the pack and compared byte-for-byte against the loose bytes (digest-
/// verified equivalence), and only then removed from the loose store. The
/// migration is idempotent: a re-run scans nothing.
#[test]
fn a2_loose_store_migrates_to_packs_with_digest_verified_equivalence() {
    let dir = cache_dir("a2-migrate");
    let loose = hbr_cas::CasStore::open(&dir).expect("open loose store");

    // Content blobs (the put_content family): small ones and one large
    // (above the pack's compression threshold).
    let mut blobs: Vec<(Digest, Vec<u8>)> = Vec::new();
    for i in 0..8u32 {
        let bytes = loose_payload(i, 96 + usize::try_from(i).unwrap_or(0) * 7);
        let digest = loose
            .put_content(&bytes)
            .expect("put_content lands the loose blob");
        blobs.push((digest, bytes));
    }
    let large = loose_payload(0x1000, 4096);
    let large_digest = loose
        .put_content(&large)
        .expect("put_content lands the large loose blob");
    blobs.push((large_digest, large));

    // Action-key blobs (the put family) share the loose layout; the
    // migration covers both families.
    let key = hbr_cas::ActionKey::of(
        &hbr_cas::KeyBuilder::new(hbr_cas::Domain::Swiftc)
            .toolchain_fingerprint("migrate-toolchain")
            .sdk_fingerprint("migrate-sdk")
            .arg(hbr_cas::ArgToken::lit("swiftc"))
            .build(),
    );
    let action_bytes = b"an action output blob, migrated alongside the content blobs".to_vec();
    loose
        .put(&key, &action_bytes, 7)
        .expect("put lands the action-key blob");
    // The action-key family is named by the KEY digest (the digest of the
    // key preimage), not by the content digest — the loose store's
    // identity the migration preserves.
    blobs.push((digest_from_hex(key.digest_hex()), action_bytes));

    let loose_stats_before = loose.stats().expect("loose stats before migration");
    assert_eq!(
        loose_stats_before.blobs,
        blobs.len(),
        "the loose store holds every blob the test planted"
    );

    let report = migrate_loose_to_packs(&dir).expect("migration succeeds");
    assert_eq!(report.scanned, blobs.len(), "every loose blob was scanned");
    assert_eq!(
        report.migrated,
        blobs.len(),
        "every scanned blob was appended"
    );
    assert_eq!(
        report.verified,
        blobs.len(),
        "every migrated blob was re-read from the pack and verified byte-for-byte"
    );
    assert_eq!(
        report.corrupt, 0,
        "no loose blob failed digest verification"
    );
    assert_eq!(
        report.left_in_place, 0,
        "every verified loose blob was removed from the loose store"
    );
    assert!(
        report.bytes_reclaimed > 0,
        "removing the loose blobs reclaims their bytes"
    );

    // Digest-verified equivalence: every migrated digest reads back from
    // the pack exactly the bytes the loose store held.
    let pack = PackStore::open(&dir).expect("open the pack after migration");
    assert_eq!(pack.len(), blobs.len(), "the pack holds every digest");
    for (digest, bytes) in &blobs {
        assert!(
            matches!(pack.get(digest).expect("pack get"), Get::Hit(ref got) if got == bytes),
            "the pack holds the exact bytes of {digest}"
        );
    }

    // The loose store is emptied: no blob files remain, so a re-run has
    // nothing to scan (the migration is idempotent).
    let loose_after = hbr_cas::CasStore::open(&dir).expect("reopen loose store");
    let stats_after = loose_after.stats().expect("loose stats after migration");
    assert_eq!(
        stats_after.blobs, 0,
        "the loose store holds no blobs anymore"
    );
    let rerun = migrate_loose_to_packs(&dir).expect("re-run succeeds");
    assert_eq!(rerun.scanned, 0, "a re-run scans nothing (idempotent)");
    assert_eq!(rerun.migrated, 0, "a re-run migrates nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-63 A2 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "The v1 loose store migrates to packs with digest-verified
/// > equivalence."
///
/// The corrupt-source half: a loose blob whose bytes do not hash to its
/// name cannot be verified, so it is never migrated (it would be a
/// silent corruption vector) — it is reported and left exactly where it
/// was, and the valid blobs around it still migrate.
#[test]
fn a2_migration_skips_a_corrupt_loose_blob_and_reports_it() {
    let dir = cache_dir("a2-corrupt");
    let loose = hbr_cas::CasStore::open(&dir).expect("open loose store");
    let mut valid: Vec<(Digest, Vec<u8>)> = Vec::new();
    for i in 0..2u32 {
        let bytes = loose_payload(i, 64);
        let digest = loose.put_content(&bytes).expect("put valid blob");
        valid.push((digest, bytes));
    }

    // Plant a corrupt blob: a file whose name is a valid digest but whose
    // bytes do not hash to it (a torn loose write the atomic-rename
    // convention normally prevents; here injected directly).
    let claimed = Digest::of_bytes(b"the bytes this name claims to hold");
    let bucket = dir.join("cas").join("v1").join(&claimed.to_hex()[0..2]);
    std::fs::create_dir_all(&bucket).expect("create bucket");
    let corrupt_path = bucket.join(claimed.to_hex());
    std::fs::write(&corrupt_path, b"bytes that do not match the claimed digest")
        .expect("plant the corrupt blob");

    let report = migrate_loose_to_packs(&dir).expect("migration succeeds");
    assert_eq!(report.scanned, 3, "all three loose blobs were scanned");
    assert_eq!(
        report.migrated, 2,
        "only the verifiable blobs were migrated"
    );
    assert_eq!(report.verified, 2, "the migrated blobs were verified");
    assert_eq!(
        report.corrupt, 1,
        "the corrupt blob is reported, not migrated"
    );
    assert!(
        corrupt_path.is_file(),
        "the corrupt blob stays in place — the migration never guesses"
    );
    assert!(
        matches!(pack_get_miss(&dir, &claimed), Get::Miss),
        "the corrupt digest never enters the pack"
    );
    for (digest, bytes) in &valid {
        assert!(
            matches!(pack_get_hit(&dir, digest), Get::Hit(ref got) if got == bytes),
            "the valid blobs migrated with digest-verified equivalence"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-63 A4 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "GC reclaims space from unreferenced pack entries via compaction."
///
/// A pack holding referenced and unreferenced entries is compacted over
/// the reachable set: the live entries are rewritten into fresh segments
/// (digest-verified: every reachable entry reads back identical), the
/// manifest is atomically swapped onto the new segment set, the old
/// segments are removed, and the on-disk pack shrinks.
#[test]
fn a4_gc_reclaims_space_from_unreferenced_pack_entries_via_compaction() {
    let dir = cache_dir("a4-compact");
    let mut store = PackStore::open(&dir).expect("open pack store");

    // Ten entries: incompressible pseudo-random payloads (a fixed
    // xorshift stream — never the wall clock, C.3), so compaction's byte
    // reduction comes from dropping the unreferenced half, not from
    // compression luck.
    let mut entries: Vec<(Digest, Vec<u8>)> = Vec::new();
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for i in 0..10u32 {
        let mut payload = vec![0u8; 2048];
        for byte in &mut payload {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = u8::try_from(state >> 56).unwrap_or(0);
        }
        payload[0..4].copy_from_slice(&i.to_be_bytes());
        let digest = Digest::of_bytes(&payload);
        entries.push((digest, payload));
    }
    let refs: Vec<(&Digest, &[u8])> = entries.iter().map(|(d, b)| (d, b.as_slice())).collect();
    store.append(&refs).expect("append ten entries");
    assert_eq!(store.len(), 10, "the pack holds all ten entries");

    // GC's reachability root: half the entries are referenced (in a real
    // run, the action-cache walk), half are garbage (a failed action's
    // outputs, orphans of a crashed manifest write).
    let reachable: Vec<Digest> = entries.iter().take(5).map(|(d, _)| *d).collect();
    let bytes_before = store
        .on_disk_bytes()
        .expect("on-disk bytes before compaction");
    let segments_before = store.segment_paths().len();
    let report = store.compact(&reachable).expect("compaction succeeds");
    assert_eq!(
        report.entries_kept, 5,
        "only the reachable entries are rewritten"
    );
    assert!(
        report.bytes_after < report.bytes_before,
        "compaction reclaims bytes ({} -> {})",
        report.bytes_before,
        report.bytes_after
    );
    assert!(
        store
            .on_disk_bytes()
            .expect("on-disk bytes after compaction")
            < bytes_before,
        "the on-disk pack actually shrank"
    );
    assert!(
        store.segment_paths().len() <= segments_before,
        "compaction never grows the segment count"
    );

    // Digest-verified compaction: the reachable entries read back
    // identical; the unreachable ones are Misses.
    for (i, (digest, bytes)) in entries.iter().enumerate() {
        if i < 5 {
            assert!(
                matches!(store.get(digest).expect("get kept"), Get::Hit(ref got) if got == bytes),
                "entry {i} survives compaction byte-for-byte"
            );
        } else {
            assert!(
                matches!(store.get(digest).expect("get swept"), Get::Miss),
                "unreferenced entry {i} is reclaimed — a Miss after compaction"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-63 A3 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "Large-blob chunking round-trips and reduces stored bytes for two
/// > similar binaries (fixture)."
///
/// The two fixture binaries (`fixtures/chunks/binary-a.bin`,
/// `binary-b.bin` — B is A with 96 bytes patched) are chunked into the
/// chunk store: each blob round-trips byte-for-byte through its chunk
/// manifest, and storing the similar second binary costs only its novel
/// chunks (the shared chunks are already in the pack) — a fraction of the
/// binary's own size.
#[test]
fn a3_large_blob_chunking_round_trips_and_reduces_stored_bytes_for_two_similar_binaries() {
    let a = std::fs::read(fixture_path("binary-a.bin")).expect("fixture binary-a.bin");
    let b = std::fs::read(fixture_path("binary-b.bin")).expect("fixture binary-b.bin");
    assert_eq!(
        a.len(),
        b.len(),
        "the fixtures are the same size by construction"
    );
    assert_ne!(a, b, "the fixtures differ (B is A with a small patch)");

    let dir = cache_dir("a3-chunks");
    let mut chunks = hbr_cas::ChunkStore::open(&dir).expect("open chunk store");

    // Round-trip: A chunks into the pack, its manifest lands, and the
    // reassembly reads back exactly A.
    let digest_a = chunks.put_blob(&a).expect("chunk A");
    assert_eq!(digest_a, Digest::of_bytes(&a), "A is keyed by its digest");
    assert_eq!(
        chunks.reassemble(&digest_a).expect("reassemble A"),
        Some(a.clone()),
        "A round-trips byte-for-byte through its chunk manifest"
    );

    // The similar binary: store B after A and measure the ADDITIONAL
    // stored bytes (pack segments + chunk manifests).
    let before = chunks.stored_bytes().expect("stored bytes before B");
    let digest_b = chunks.put_blob(&b).expect("chunk B");
    assert_eq!(digest_b, Digest::of_bytes(&b), "B is keyed by its digest");
    assert_eq!(
        chunks.reassemble(&digest_b).expect("reassemble B"),
        Some(b.clone()),
        "B round-trips byte-for-byte through its chunk manifest"
    );
    let additional = chunks.stored_bytes().expect("stored bytes after B") - before;
    assert!(
        additional * 2 < u64::try_from(b.len()).unwrap_or(0),
        "storing the similar binary costs less than half its size: {additional} \
         additional bytes for {} bytes of B — the shared chunks are deduplicated",
        b.len()
    );

    // The shared chunks are literally shared: B's manifest reuses more
    // than half of A's chunk digests.
    let manifest_a = chunks
        .manifest(&digest_a)
        .expect("manifest A")
        .expect("A has a manifest");
    let manifest_b = chunks
        .manifest(&digest_b)
        .expect("manifest B")
        .expect("B has a manifest");
    let a_set: std::collections::BTreeSet<&str> = manifest_a
        .chunks
        .iter()
        .map(|chunk| chunk.digest.as_str())
        .collect();
    let shared = manifest_b
        .chunks
        .iter()
        .filter(|chunk| a_set.contains(chunk.digest.as_str()))
        .count();
    assert!(
        shared * 2 > manifest_b.chunks.len(),
        "most of B's chunks are shared with A: {shared} of {}",
        manifest_b.chunks.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch cache dir for the e2e tests (fresh per test, rooted under the
/// temp dir — never a wall-clock or hostname, C.3).
fn cache_dir(label: &str) -> PathBuf {
    let name = format!("hbr-cas-hm63-{label}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Decodes 64 lowercase hex characters into a [`Digest`] (mirrors the
/// migration's identity decoding so the test can expect the action-key
/// family under its key digest).
fn digest_from_hex(hex: &str) -> Digest {
    assert_eq!(hex.len(), 64, "a key digest hex is 64 characters");
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        let high = u8::from_str_radix(&hex[(2 * i)..=(2 * i)], 16).expect("hex high nibble");
        let low = u8::from_str_radix(&hex[(2 * i + 1)..=(2 * i + 1)], 16).expect("hex low nibble");
        *byte = (high << 4) | low;
    }
    Digest::from_raw(bytes)
}

/// The checked-in fixture pair under `fixtures/chunks/`.
fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/chunks")
        .join(name)
}

/// A deterministic test payload (never the wall clock, C.3): a xorshift
/// stream seeded by `seed`, `len` bytes.
fn loose_payload(seed: u32, len: usize) -> Vec<u8> {
    let mut state = u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push(u8::try_from(state >> 56).unwrap_or(0));
    }
    out
}

/// The record prefix a crashed writer leaves: flags + digest + declared
/// length, with only `partial` of the declared payload and no CRC tail.
/// Mirrors `pack.rs`'s framing so the fault injection is faithful.
fn torn_record_prefix(digest: &Digest, declared_len: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(37);
    out.push(0u8); // flags: raw payload
    out.extend_from_slice(digest.as_bytes());
    out.extend_from_slice(&declared_len.to_be_bytes());
    out
}

/// A complete record in the pack framing (flags + digest + length +
/// payload), as the store writes it. The CRC tail is irrelevant here: the
/// record lands in a segment the manifest does not name, so it is removed
/// on open regardless of its contents — the shape is what makes the fault
/// injection faithful (a complete segment, not torn bytes). Mirrors
/// `pack.rs`'s framing.
fn full_record(digest: &Digest, payload: &[u8]) -> Vec<u8> {
    let mut out = torn_record_prefix(digest, u32::try_from(payload.len()).unwrap_or(u32::MAX));
    out.extend_from_slice(payload);
    out
}

/// Reads `digest` through a freshly opened pack over `dir`.
fn pack_get_hit(dir: &std::path::Path, digest: &Digest) -> Get {
    PackStore::open(dir)
        .expect("reopen pack")
        .get(digest)
        .expect("pack get")
}

/// `pack_get_hit` for a digest expected to be absent.
fn pack_get_miss(dir: &std::path::Path, digest: &Digest) -> Get {
    pack_get_hit(dir, digest)
}
