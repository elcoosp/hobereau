//! HM-63 acceptance pins (`milestones/HM-63.md`). Each pin is quoted
//! verbatim in the test that encodes it (ARCHITECTURE testing-tier
//! convention).
//!
//! Plan pin (milestones/HM-63.md):
//!
//! - **A1** "Reads after a crash during append observe either the old or
//!   the new pack, never a torn object (fault injection)."
//!
//! The pack store (`crates/hbr-cas/src/pack.rs`) writes the new pack to a
//! fixed `pack.pack.tmp` stage and atomically renames it to `pack.pack`, so
//! a crash during append leaves the old committed `pack.pack` (the rename
//! did not happen) or the new one (it did) — never a half-written
//! `pack.pack`. The torn file a crash leaves behind is `pack.pack.tmp`;
//! `PackStore::open` removes a stale temp before scanning the committed
//! pack. The fault-injection test writes a torn `pack.pack.tmp` directly
//! (simulating a crash mid-write), reopens, and asserts reads observe the
//! old committed pack — never the torn object.

use std::path::PathBuf;

use hbr_cas::{Digest, Get, PackStore};

/// HM-63 A1 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "Reads after a crash during append observe either the old or the new
/// > pack, never a torn object (fault injection)."
///
/// The "old pack" half: append A (committed to `pack.pack`), then simulate
/// a crash mid-append of B by writing a TORN `pack.pack.tmp` directly
/// (A's record + B's header + half of B's data — a partial record no
/// committed pack could ever hold). Reopen (recovery). Reads observe the
/// old committed pack: `get(A)` is a `Hit`, `get(B)` is a `Miss`, and no
/// torn read surfaces (the stale temp is removed on open, the committed
/// pack is scanned whole).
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

    // Simulate a crash mid-append of B: write a TORN `pack.pack.tmp`
    // directly — A's whole record, then B's digest + length header, then
    // only HALF of B's data. This is the partial file a crashed writer
    // would leave behind; no committed pack could ever hold it.
    let b = Digest::of_bytes(b"B-payload-v2");
    let mut torn = record(&a, b"A-payload-v1");
    torn.extend_from_slice(b.as_bytes());
    torn.extend_from_slice(&16u32.to_be_bytes()); // B's declared length
    torn.extend_from_slice(b"B-pay"); // only 5 of the 16 declared bytes
    std::fs::write(store.tmp_path(), &torn).expect("write torn temp");

    // Recovery: reopen. The stale torn temp is removed; the committed
    // pack (A only) is scanned.
    let store = PackStore::open(&dir).expect("reopen after crash");
    assert!(
        !store.tmp_path().is_file(),
        "open removed the stale torn temp"
    );
    assert!(
        matches!(store.get(&a).expect("get A after crash"), Get::Hit(ref b) if b == b"A-payload-v1"),
        "after the crash, reads observe the OLD committed pack (A)"
    );
    assert!(
        matches!(store.get(&b).expect("get B after crash"), Get::Miss),
        "the crashed append of B never committed — B is a Miss, never a torn read"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// HM-63 A1 (quoted verbatim from `milestones/HM-63.md`):
///
/// > "Reads after a crash during append observe either the old or the new
/// > pack, never a torn object (fault injection)."
///
/// The "new pack" half: a clean append (the temp is written and renamed)
/// is observed as the new pack. Also pins the idempotent re-append (a
/// digest already in the pack is not duplicated) and that a complete but
/// uncommitted temp (a crash one instruction before the rename) is NOT
/// observed — the old pack stands until the rename.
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

    // A crash one instruction before the rename: a COMPLETE but uncommitted
    // temp (A+B+C written to pack.pack.tmp, no rename). Reopen observes the
    // old committed pack (A+B), NOT the uncommitted temp — C is a Miss.
    let c = Digest::of_bytes(b"C-payload-v3");
    let uncommitted = [
        record(&a, b"A-payload-v1"),
        record(&b, b"B-payload-v2"),
        record(&c, b"C-payload-v3"),
    ]
    .concat();
    std::fs::write(store.tmp_path(), &uncommitted).expect("write complete-but-uncommitted temp");
    let store = PackStore::open(&dir).expect("reopen");
    assert!(
        matches!(store.get(&c).expect("get C"), Get::Miss),
        "the uncommitted temp is invisible — C never renamed into the pack"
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

/// A scratch cache dir for the e2e tests (fresh per test, rooted under the
/// temp dir — never a wall-clock or hostname, C.3).
fn cache_dir(label: &str) -> PathBuf {
    let name = format!("hbr-cas-hm63-{label}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The pack record bytes for `(digest, data)`: `[32-byte digest][4-byte BE
/// length][data]` — the format `PackStore` writes (mirrors `pack.rs` so the
/// fault-injection test can stage a torn/uncommitted temp faithfully).
fn record(digest: &Digest, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(36 + data.len());
    out.extend_from_slice(digest.as_bytes());
    out.extend_from_slice(&(u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes()));
    out.extend_from_slice(data);
    out
}
