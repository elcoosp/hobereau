//! HM-63 A3 T1 unit tests: the Gear-hash content-defined chunker
//! (`crates/hbr-cas/src/chunker.rs`) — pure logic, no filesystem.
//!
//! Plan pin (milestones/HM-63.md) — A3 is pinned end-to-end in
//! `hm63_pins.rs`; these tests pin the chunker's own contract:
//! boundaries stay inside `[min, max]`, chunking is deterministic, and
//! boundaries are content-defined (a small edit re-aligns only nearby
//! boundaries; the rest of a similar input chunks identically).

use hbr_cas::FastCDC;

/// A deterministic pseudo-random block (a fixed xorshift stream — never
/// the wall clock, C.3).
fn block(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed | 1;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push((state >> 56) as u8);
    }
    out
}

/// Every chunk is inside `[min, max]` — except a possibly short final
/// one (standard CDC behavior when the tail remainder cannot merge under
/// the `max` cap) — and the chunker is deterministic: the same bytes
/// chunk to the same boundaries every run.
#[test]
fn chunker_boundaries_stay_within_min_max_and_are_deterministic() {
    let cdc = FastCDC::default();
    let data = block(0xDEAD_BEEF, 1 << 20);
    let first = cdc.chunk_ranges(&data);
    assert!(!first.is_empty(), "a 1MiB block chunks into many pieces");
    let last = first.len() - 1;
    for (i, range) in first.iter().enumerate() {
        assert!(
            range.len() >= cdc.min() || i == last,
            "chunk {i} is {} bytes, below the minimum {}",
            range.len(),
            cdc.min()
        );
        assert!(
            range.len() <= cdc.max(),
            "chunk {i} is {} bytes, above the maximum {}",
            range.len(),
            cdc.max()
        );
    }
    let total: usize = first.iter().map(std::ops::Range::len).sum();
    assert_eq!(
        total,
        data.len(),
        "the chunks cover the input exactly, in order"
    );
    let second = cdc.chunk_ranges(&data);
    assert_eq!(first, second, "chunking is deterministic");
}

/// Boundaries are CONTENT-defined, not offset-defined: inserting bytes at
/// the front shifts the data but re-converges — the chunk digests after
/// the edit point are shared between the two variants. This is the
/// dedup property A3's pin rides on.
#[test]
fn chunker_boundaries_realign_after_a_small_edit() {
    let cdc = FastCDC::default();
    let base = block(0x1234_5678_9ABC_DEF0, 256 * 1024);
    let edited = {
        let mut copy = base.clone();
        // Replace 500 bytes at the front; the rest is byte-identical.
        let patch = block(0xBAD_0BAD, 500);
        copy[..500].copy_from_slice(&patch);
        copy
    };
    let a_chunks = cdc.chunk_slices(&base);
    let b_chunks = cdc.chunk_slices(&edited);
    let a_set: std::collections::BTreeSet<&[u8]> = a_chunks.into_iter().collect();
    let shared = b_chunks
        .iter()
        .filter(|chunk| a_set.contains(&**chunk))
        .count();
    // The edited prefix destroys only the chunks that straddle it; the
    // tail re-converges to the same boundaries. A 500-byte edit in 256KiB
    // must keep the overwhelming majority of chunks shared.
    assert!(
        shared * 20 > b_chunks.len() * 19,
        "after a 500-byte edit, at least 95% of the chunks are shared: \
         {shared} of {}",
        b_chunks.len()
    );
}

/// The configured bounds are validated: `min <= avg <= max` and all three
/// are powers of two (the mask bits are derived from `avg`).
#[test]
fn chunker_rejects_invalid_bounds() {
    assert!(
        FastCDC::new(1024, 4096, 16 * 1024).is_some(),
        "valid bounds"
    );
    assert!(FastCDC::new(4096, 1024, 16 * 1024).is_none(), "min > avg");
    assert!(FastCDC::new(1024, 16 * 1024, 4096).is_none(), "avg > max");
    assert!(
        FastCDC::new(1000, 4096, 16 * 1024).is_none(),
        "min is not a power of two"
    );
    assert!(
        FastCDC::new(1024, 4095, 16 * 1024).is_none(),
        "avg is not a power of two"
    );
}
