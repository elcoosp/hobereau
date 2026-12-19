//! The content-defined chunker (HM-63 A3): Gear-hash chunking with
//! FastCDC-style normalized bounds, so large blobs are split at
//! content-defined boundaries and similar binaries share chunks.
//!
//! The hash is Gear's: `h = (h << 1) + table[byte]` per byte, wrapping;
//! a cut is taken when `(h & mask) == 0`. Because the mask selects the
//! low `bits` bits, the cut decision at position `i` depends only on the
//! last `bits` bytes — a rolling window — so boundaries are
//! content-defined, not offset-defined: after a small edit, chunking
//! re-converges within one chunk and the rest of the input chunks
//! identically (the dedup property A3's pin rides on).
//!
//! The Gear table is derived deterministically by carry-less
//! multiplication of each byte value with the `FastCDC` polynomial
//! `0x3DA3358B4DC173`; any fixed deterministic table preserves the
//! rolling-window property, and deriving it avoids hand-transcribing
//! 256 magic constants.
//!
//! Normalization (two regions, FastCDC-style): the scan starts after
//! `min` bytes; before `avg` the average-case mask (`bits` low bits)
//! applies, at and beyond `avg` a looser mask (`bits - 2` low bits, a
//! 4× higher cut probability) so the expected chunk stays near `avg` and
//! never exceeds `max` (a hard cut at `max`). A short trailing remainder
//! (below `min`) is merged into the previous chunk.

use std::sync::OnceLock;

/// The Gear polynomial the table is derived from (the `FastCDC` paper's
/// 64-bit polynomial).
const GEAR_POLYNOMIAL: u64 = 0x003D_A335_8B4D_C173;

/// The smallest configurable chunk minimum (64 bytes — the masks are
/// derived from `avg`, and region logic needs headroom below it).
const MIN_SUPPORTED_MIN: usize = 64;

/// The content-defined chunker: chunk boundaries in `[min, max]`, tuned
/// for an average chunk of `avg` bytes. All three bounds must be powers
/// of two with `min <= avg <= max` (the masks are derived from `avg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastCDC {
    /// The minimum chunk size.
    min: usize,
    /// The target average chunk size.
    avg: usize,
    /// The maximum chunk size.
    max: usize,
}

impl FastCDC {
    /// Validates and builds a chunker; `None` when the bounds are not
    /// powers of two or violate `min <= avg <= max`, or `min` is below
    /// 64 bytes.
    #[must_use]
    pub fn new(min: usize, avg: usize, max: usize) -> Option<Self> {
        let pow2 = |n: usize| n.is_power_of_two();
        if !pow2(min) || !pow2(avg) || !pow2(max) {
            return None;
        }
        if min < MIN_SUPPORTED_MIN || min > avg || avg > max {
            return None;
        }
        Some(FastCDC { min, avg, max })
    }

    /// The minimum chunk size.
    #[must_use]
    pub const fn min(&self) -> usize {
        self.min
    }

    /// The target average chunk size.
    #[must_use]
    pub const fn avg(&self) -> usize {
        self.avg
    }

    /// The maximum chunk size.
    #[must_use]
    pub const fn max(&self) -> usize {
        self.max
    }

    /// Chunks `data` into byte ranges covering it exactly, in order. The
    /// same bytes always chunk to the same ranges (deterministic).
    #[must_use]
    pub fn chunk_ranges(&self, data: &[u8]) -> Vec<std::ops::Range<usize>> {
        let table = gear_table();
        let bits = usize::try_from(self.avg.trailing_zeros()).unwrap_or(0);
        let mask_avg = (1u64 << bits) - 1;
        let mask_loose = (1u64 << (bits - 2)) - 1;
        let mut cuts = Vec::new();
        if data.len() <= self.min {
            if !data.is_empty() {
                cuts.push(0..data.len());
            }
            return cuts;
        }
        let mut start = 0usize;
        while start < data.len() {
            // The scan may cut from `min` onward; the hard cut is `max`.
            let limit = (start + self.max).min(data.len());
            let scan_from = (start + self.min).min(data.len());
            let mut cut_at = limit; // no content cut before the hard cut
            let mut h = 0u64;
            for i in scan_from..limit {
                h = h.wrapping_shl(1).wrapping_add(table[usize::from(data[i])]);
                let mask = if i + 1 - start < self.avg {
                    mask_avg
                } else {
                    mask_loose
                };
                if h & mask == 0 {
                    cut_at = i + 1;
                    break;
                }
            }
            let end = cut_at;
            // Merge a short trailing remainder into the previous chunk
            // (never emit a chunk below `min` when a previous chunk can
            // absorb it without breaking the `max` cap; otherwise the
            // final chunk may be the short one — standard CDC behavior).
            if data.len() - end < self.min && !cuts.is_empty() {
                let last = cuts.len() - 1;
                if data.len() - cuts[last].start <= self.max {
                    cuts[last].end = data.len();
                    return cuts;
                }
                // Merging would exceed the cap: keep the short tail chunk.
            }
            cuts.push(start..end);
            start = end;
        }
        cuts
    }

    /// Chunks `data` into borrowed slices (the ranges of
    /// [`FastCDC::chunk_ranges`]).
    #[must_use]
    pub fn chunk_slices<'a>(&self, data: &'a [u8]) -> Vec<&'a [u8]> {
        self.chunk_ranges(data)
            .into_iter()
            .map(|range| &data[range])
            .collect()
    }
}

/// The default bounds (2 KiB / 4 KiB / 16 KiB).
impl Default for FastCDC {
    fn default() -> Self {
        FastCDC::new(2048, 4096, 16 * 1024).expect("the defaults are valid bounds")
    }
}

/// The lazily built Gear table: `table[b]` is the carry-less product of
/// `b` with [`GEAR_POLYNOMIAL`] — deterministic, well-spread, no magic
/// constant block to transcribe.
fn gear_table() -> &'static [u64; 256] {
    static TABLE: OnceLock<[u64; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u64; 256];
        for (b, entry) in table.iter_mut().enumerate() {
            *entry = carryless_mul(u64::try_from(b).unwrap_or(0), GEAR_POLYNOMIAL);
        }
        table
    })
}

/// Carry-less (XOR, no carry) multiplication of two 64-bit words; the
/// product's overflow above bit 63 is discarded (fine for a hash table).
fn carryless_mul(a: u64, b: u64) -> u64 {
    let mut result = 0u64;
    let mut b = b;
    let mut shift = 0u32;
    while b != 0 {
        if b & 1 == 1 {
            result ^= a.wrapping_shl(shift);
        }
        b >>= 1;
        shift += 1;
    }
    result
}
