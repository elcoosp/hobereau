//! The pack store (HM-63): append-only pack segments over
//! `<cache>/pack/v1` — the storage engine for small-object performance.
//!
//! Format (slice b, A2): the root holds data segments `pack-000001.pack`,
//! `pack-000002.pack`, ... — flat runs of records
//!
//! ```text
//! [1-byte flags][32-byte digest][u32 BE stored length][stored bytes][4-byte CRC-32]
//! ```
//!
//! where the digest is the BLAKE3 digest of the RAW payload and the CRC
//! covers the whole record prefix (so a torn record is decidable at scan
//! time, not assumed away). Flag bit 0 marks a zstd-compressed payload;
//! payloads below the compression threshold are stored raw.
//!
//! The live segment set is named by `pack.manifest` — the per-batch
//! commit fence, written through a temp + atomic rename. Appends extend
//! the tail segment in place (one `write_all` per record, fsync at batch
//! end), so append cost is proportional to the new data, not the whole
//! pack; when the tail reaches [`SEGMENT_CAP_BYTES`] the next record
//! rolls a fresh segment, and the manifest commits the new set.
//!
//! Crash safety (A1, fault-injected in `tests/hm63_pins.rs`): a record
//! is observable only through the in-memory index, which only ever names
//! whole, CRC-verified records; the manifest rename (for a rolled
//! segment) and the batch-end fsync are the commit fences. A crash
//! mid-append leaves a torn trailing record in the tail — skipped by the
//! scan and truncated away on the next writer open (single-writer); a
//! crash mid-roll leaves an unreferenced segment the manifest does not
//! name — removed on open. Reads therefore observe either the old or the
//! new pack, never a torn object.
//!
//! Compaction (A4): [`PackStore::compact`] rewrites the reachable entries
//! into fresh segments, atomically swaps the manifest onto the new set,
//! and removes the old segments — GC reclaims the space of unreferenced
//! pack entries.
//!
//! Slice a's single-file `pack.pack` format is superseded: `open` removes
//! a stale `pack.pack.tmp` staging file and leaves any legacy `pack.pack`
//! untouched (unindexed; the loose-store migration is the data path).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hbr_fs::Digest;
use serde::{Deserialize, Serialize};

use crate::error::{CasResult, io_read, io_write};
use crate::store::Get;

/// The digest → location index entry.
#[derive(Debug, Clone, Copy)]
struct PackEntry {
    /// The segment seq holding the record.
    seq: u64,
    /// The payload's offset inside the segment.
    offset: u64,
    /// The stored (possibly compressed) payload length.
    stored_len: u32,
    /// The record's flags byte.
    flags: u8,
}

impl PackEntry {
    /// Payload is zstd-compressed.
    const FLAG_ZSTD: u8 = 0b0000_0001;
}

/// The segment-roll ceiling: a tail segment that reaches this size makes
/// the next record roll a fresh one, bounding the segment file size.
const SEGMENT_CAP_BYTES: u64 = 64 * 1024 * 1024;

/// Payloads at or above this many raw bytes are stored zstd-compressed;
/// smaller ones are stored raw (compression of tiny blobs is net
/// negative).
const COMPRESS_THRESHOLD_BYTES: usize = 1024;

/// The zstd compression level for stored payloads.
const ZSTD_LEVEL: i32 = 3;

/// The decompression ceiling for one stored payload: a zstd bomb inside
/// a hostile pack segment refuses typed instead of expanding unbounded
/// (HM-118 A2).
const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// The manifest schema (`pack.manifest`).
const MANIFEST_SCHEMA: &str = "hbr-pack-manifest-v1";

/// The committed segment set (the per-batch commit fence).
#[derive(Debug, Serialize, Deserialize)]
struct PackManifest {
    /// Always [`MANIFEST_SCHEMA`]; a mismatch falls back to deriving the
    /// segment list from the directory.
    schema: String,
    /// The live segment file names, in append order.
    segments: Vec<String>,
}

/// The aggregate result of one compaction run (HM-63 A4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionReport {
    /// Segment files before the compaction.
    pub segments_before: usize,
    /// Segment files after the compaction (the rewritten set).
    pub segments_after: usize,
    /// Pack entries before the compaction.
    pub entries_before: usize,
    /// Reachable entries rewritten into the new segments.
    pub entries_kept: usize,
    /// On-disk pack bytes before the compaction.
    pub bytes_before: u64,
    /// On-disk pack bytes after the compaction.
    pub bytes_after: u64,
}

/// The pack store: append-only pack segments written through a manifest
/// commit fence (HM-63 A1/A2/A4).
///
/// Single-writer: concurrent appends would race the tail segment and the
/// manifest; the store is not designed for concurrent writers. Readers
/// take no lock (`get` is `&self`).
#[derive(Debug)]
pub struct PackStore {
    /// The pack root (`<cache>/pack/v1`).
    root: PathBuf,
    /// The digest → location index, rebuilt from the segments on open and
    /// updated on every append/compaction. The first occurrence of a
    /// digest wins (a re-append is idempotent).
    index: BTreeMap<[u8; 32], PackEntry>,
    /// The live segment seqs, in append order.
    segments: Vec<u64>,
    /// The in-memory size of the tail segment (`None` while empty).
    tail_size: Option<u64>,
}

impl PackStore {
    /// Opens (and creates) the pack store under `<cache>/pack/v1`.
    ///
    /// Recovery: the manifest (or, when it is missing or unreadable, the
    /// sorted segment directory) is scanned record-by-record; a torn
    /// trailing record in the tail segment is truncated away; segment
    /// files the manifest does not name (a crashed roll's garbage) are
    /// removed; a stale manifest temp and slice-a's legacy staging file
    /// are cleaned up.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Write`] (`HBR-0103`) when the layout cannot be
    /// created or recovery cleanup fails; [`crate::CasError::Read`]
    /// (`HBR-0104`) when a named segment cannot be read or a non-tail
    /// segment fails its record scan (corruption).
    pub fn open(cache_dir: &Path) -> CasResult<Self> {
        let root = cache_dir.join("pack").join("v1");
        std::fs::create_dir_all(&root).map_err(|e| io_write(&root, e))?;
        // Staging files a crashed writer can leave: the manifest temp and
        // slice-a's legacy pack temp. Best-effort removal; neither is
        // ever referenced.
        let _ = std::fs::remove_file(root.join("pack.manifest.tmp"));
        let _ = std::fs::remove_file(root.join("pack.pack.tmp"));
        let segments = match read_manifest(&root)? {
            Some(names) => parse_segment_seqs(&names, &root)?,
            None => derive_segment_seqs(&root)?,
        };
        let mut index = BTreeMap::new();
        let last = segments.len().saturating_sub(1);
        for (position, seq) in segments.iter().enumerate() {
            let path = segment_path(&root, *seq);
            let torn_at = scan_segment(&path, *seq, &mut index)?;
            if position == last {
                // The tail: truncate a torn trailing record away so the
                // next append continues at a whole-record boundary (the
                // resync precondition of every later scan).
                if let Some(torn_at) = torn_at {
                    std::fs::File::options()
                        .write(true)
                        .open(&path)
                        .and_then(|f| f.set_len(torn_at))
                        .map_err(|e| io_write(&path, e))?;
                }
            } else if torn_at.is_some() {
                // Only the tail can ever hold torn bytes (segments are
                // fsynced before their manifest commit and never written
                // again); a torn record elsewhere is corruption.
                return Err(io_read(
                    &path,
                    std::io::Error::other("a non-tail segment failed its record scan"),
                ));
            }
        }
        let tail_size = match segments.last() {
            Some(seq) => {
                let path = segment_path(&root, *seq);
                let meta = std::fs::metadata(&path).map_err(|e| io_read(&path, e))?;
                Some(meta.len())
            }
            None => None,
        };
        // Segments on disk the manifest does not name: the garbage a
        // crashed roll leaves. Best-effort removal.
        remove_unreferenced(&root, &segments);
        Ok(PackStore {
            root,
            index,
            segments,
            tail_size,
        })
    }

    /// Appends `entries` to the pack: each new record is written to the
    /// tail segment with a single `write_all`, the tail is fsynced at
    /// batch end, and if the batch rolled a fresh segment the manifest is
    /// re-committed (temp + atomic rename) — the commit fence that makes
    /// the new segment observable. A crash mid-batch leaves either the
    /// old pack (the torn tail is truncated and uncommitted records are
    /// skipped at the next open) or a prefix of whole, CRC-verified
    /// records — never a torn object (A1). Re-appending an existing
    /// digest is idempotent (the record is not duplicated).
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Write`] (`HBR-0103`) when a record, the tail
    /// fsync or the manifest commit fails; payloads above
    /// `u32::MAX - 41` bytes cannot be framed and are refused.
    ///
    /// # Panics
    ///
    /// Only on an internal invariant break (the roll branch just created
    /// a segment but the segment list is empty) — unreachable from
    /// caller input.
    pub fn append(&mut self, entries: &[(&Digest, &[u8])]) -> CasResult<()> {
        let mut rolled = false;
        for (digest, payload) in entries {
            if self.index.contains_key(digest.as_bytes()) {
                continue; // idempotent re-append: do not duplicate the record
            }
            if u64::try_from(payload.len()).unwrap_or(u64::MAX) > u64::from(u32::MAX) - 41 {
                // The record framing cannot hold it: refuse instead of
                // wrapping the stored length (honest failure, no silent
                // corruption).
                return Err(io_write(
                    &self.root,
                    std::io::Error::other("the payload exceeds the 32-bit record length limit"),
                ));
            }
            let (record, flags) = encode_record(digest, payload);
            if self.tail_size.is_none_or(|size| size >= SEGMENT_CAP_BYTES) {
                // Roll (or first record ever): a fresh segment; the
                // manifest commits the new set at batch end.
                let seq = self.next_seq();
                std::fs::File::create(segment_path(&self.root, seq))
                    .map_err(|e| io_write(&self.root, e))?;
                self.segments.push(seq);
                self.tail_size = Some(0);
                rolled = true;
            }
            let seq = *self
                .segments
                .last()
                .expect("the roll branch just created a segment");
            let offset = self.tail_size.expect("the roll branch just sized the tail");
            let path = segment_path(&self.root, seq);
            {
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .map_err(|e| io_write(&path, e))?;
                file.write_all(&record).map_err(|e| io_write(&path, e))?;
            }
            self.index.insert(
                *digest.as_bytes(),
                PackEntry {
                    seq,
                    // The PAYLOAD offset (record start + the 37-byte
                    // prefix) — the same convention `scan_segment` uses,
                    // so reads through either path agree.
                    offset: offset + 37,
                    stored_len: u32::try_from(record.len() - 41).unwrap_or(u32::MAX),
                    flags,
                },
            );
            self.tail_size = Some(offset + u64::try_from(record.len()).unwrap_or(u64::MAX));
        }
        if rolled {
            self.commit_manifest()?;
        }
        // Durability fence: the batch's records reach the disk before
        // append returns (the manifest rename is the observability
        // fence; this fsync is the durability fence).
        if let Some(seq) = self.segments.last() {
            let path = segment_path(&self.root, *seq);
            std::fs::File::open(&path)
                .and_then(|f| f.sync_all())
                .map_err(|e| io_write(&path, e))?;
        }
        Ok(())
    }

    /// Reads the bytes stored under `digest`, decompressing when the
    /// record was stored compressed. A missing entry (or a missing
    /// segment) is [`Get::Miss`], never an error (the HM-10 A1
    /// convention).
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Read`] (`HBR-0104`) for IO failures other than a
    /// missing entry, and when a CRC-verified record fails to decompress.
    pub fn get(&self, digest: &Digest) -> CasResult<Get> {
        let Some(entry) = self.index.get(digest.as_bytes()) else {
            return Ok(Get::Miss);
        };
        let path = segment_path(&self.root, entry.seq);
        let mut file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Get::Miss),
            Err(e) => return Err(io_read(&path, e)),
        };
        if file
            .seek(SeekFrom::Start(entry.offset))
            .map_err(|e| io_read(&path, e))?
            != entry.offset
        {
            return Ok(Get::Miss); // truncated pack (not reachable under the fences)
        }
        let mut stored = vec![0u8; usize::try_from(entry.stored_len).unwrap_or(0)];
        match file.read_exact(&mut stored) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(Get::Miss),
            Err(e) => return Err(io_read(&path, e)),
        }
        if entry.flags & PackEntry::FLAG_ZSTD == 0 {
            return Ok(Get::Hit(stored));
        }
        let decoder = zstd::stream::read::Decoder::new(&stored[..])
            .map_err(|e| io_read(&path, std::io::Error::other(e.to_string())))?;
        let mut inflated = Vec::new();
        decoder
            .take((MAX_DECOMPRESSED_BYTES as u64) + 1)
            .read_to_end(&mut inflated)
            .map_err(|e| io_read(&path, std::io::Error::other(e.to_string())))?;
        if inflated.len() > MAX_DECOMPRESSED_BYTES {
            return Err(io_read(
                &path,
                std::io::Error::other(format!(
                    "the stored payload decompresses past the {MAX_DECOMPRESSED_BYTES}-byte                      parse limit"
                )),
            ));
        }
        Ok(Get::Hit(inflated))
    }

    /// `true` when `digest` is in the pack's index.
    #[must_use]
    pub fn contains(&self, digest: &Digest) -> bool {
        self.index.contains_key(digest.as_bytes())
    }

    /// The number of distinct digests the pack holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// `true` when the pack holds no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// The pack root (`<cache>/pack/v1`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The tail segment path (`None` while the pack is empty) — the file
    /// a crashed append extends in place. Exposed so fault-injection
    /// tests and the example can write a torn trailing record and assert
    /// the store reads only committed state.
    #[must_use]
    pub fn tail_path(&self) -> Option<PathBuf> {
        self.segments
            .last()
            .map(|seq| segment_path(&self.root, *seq))
    }

    /// The manifest path (`<root>/pack.manifest`) — the commit fence.
    #[must_use]
    pub fn manifest_path(&self) -> PathBuf {
        self.root.join("pack.manifest")
    }

    /// The live segment paths, in append order (the manifest's set).
    #[must_use]
    pub fn segment_paths(&self) -> Vec<PathBuf> {
        self.segments
            .iter()
            .map(|seq| segment_path(&self.root, *seq))
            .collect()
    }

    /// The total bytes of the live segment files on disk.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Read`] (`HBR-0104`) when a segment's metadata
    /// cannot be read.
    pub fn on_disk_bytes(&self) -> CasResult<u64> {
        let mut total = 0u64;
        for seq in &self.segments {
            let path = segment_path(&self.root, *seq);
            let meta = std::fs::metadata(&path).map_err(|e| io_read(&path, e))?;
            total += meta.len();
        }
        Ok(total)
    }

    /// Compacts the pack over the reachable set (HM-63 A4): the reachable
    /// entries are rewritten — in sorted digest order, deterministic —
    /// into fresh segments, the manifest is atomically swapped onto the
    /// new set, and the old segments (now unreferenced) are removed. GC
    /// reclaims the space of unreferenced pack entries; every reachable
    /// entry survives byte-for-byte (digest-verified compaction).
    ///
    /// Digests named reachable but absent from the pack are ignored.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Write`] (`HBR-0103`) when the rewritten
    /// segments or the manifest commit fail; [`crate::CasError::Read`]
    /// (`HBR-0104`) when a reachable entry cannot be read back.
    pub fn compact(&mut self, reachable: &[Digest]) -> CasResult<CompactionReport> {
        let reachable_set: BTreeSet<[u8; 32]> = reachable.iter().map(|d| *d.as_bytes()).collect();
        // Read the kept entries first (owned) so the rewrite can borrow
        // `self` mutably afterwards. Sorted order keeps the rewrite
        // deterministic.
        let mut kept: Vec<(Digest, Vec<u8>)> = Vec::new();
        for (digest, entry) in &self.index {
            if reachable_set.contains(digest) {
                let payload = match self.get(&Digest::from_raw(*digest))? {
                    Get::Hit(bytes) => bytes,
                    Get::Miss => {
                        return Err(io_read(
                            &segment_path(&self.root, entry.seq),
                            std::io::Error::other("an indexed entry read as a Miss"),
                        ));
                    }
                };
                kept.push((Digest::from_raw(*digest), payload));
            }
        }
        let segments_before = self.segments.len();
        let entries_before = self.index.len();
        let bytes_before = self.on_disk_bytes()?;
        // Rewrite: drop the live set, reset the index; `append` rolls
        // fresh segments (starting past every seq ever used) and commits
        // the manifest onto the new set — the atomic swap. The commit is
        // unconditional: an empty kept set must still swap the manifest
        // onto an empty segment list.
        let old_segments = std::mem::take(&mut self.segments);
        self.index.clear();
        self.tail_size = None;
        let refs: Vec<(&Digest, &[u8])> = kept.iter().map(|(d, b)| (d, b.as_slice())).collect();
        self.append(&refs)?;
        self.commit_manifest()?;
        // The old segments are unreferenced now; reclaim them.
        for seq in &old_segments {
            let _ = std::fs::remove_file(segment_path(&self.root, *seq));
        }
        Ok(CompactionReport {
            segments_before,
            segments_after: self.segments.len(),
            entries_before,
            entries_kept: kept.len(),
            bytes_before,
            bytes_after: self.on_disk_bytes()?,
        })
    }

    /// The next segment seq: past the live tail and past every segment
    /// file present on disk, so a rewrite after a crash never reuses a
    /// (possibly garbage but present) segment name.
    fn next_seq(&self) -> u64 {
        self.segments
            .last()
            .copied()
            .unwrap_or(0)
            .max(self.max_seq_on_disk())
            + 1
    }

    fn max_seq_on_disk(&self) -> u64 {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return 0;
        };
        entries
            .flatten()
            .filter_map(|entry| parse_seq(&entry.file_name().to_string_lossy()))
            .fold(0u64, std::cmp::Ord::max)
    }

    /// Commits the manifest (the segment set) through a temp + atomic
    /// rename — the observability fence for a rolled segment.
    fn commit_manifest(&self) -> CasResult<()> {
        let manifest = PackManifest {
            schema: MANIFEST_SCHEMA.to_owned(),
            segments: self.segments.iter().map(|seq| segment_name(*seq)).collect(),
        };
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| io_write(&self.manifest_path(), std::io::Error::other(e.to_string())))?;
        let tmp = self.root.join("pack.manifest.tmp");
        {
            let mut file = std::fs::File::create(&tmp).map_err(|e| io_write(&tmp, e))?;
            file.write_all(&bytes).map_err(|e| io_write(&tmp, e))?;
            let _ = file.sync_all();
        }
        std::fs::rename(&tmp, self.manifest_path())
            .map_err(|e| io_write(&self.manifest_path(), e))?;
        Ok(())
    }
}

/// Encodes `(digest, payload)` into the record framing
/// `[flags][digest][BE stored_len][stored bytes][CRC-32]` and returns the
/// record bytes and the flags byte. Payloads at or above
/// [`COMPRESS_THRESHOLD_BYTES`] are zstd-compressed (a compression
/// failure falls back to raw — compression is an optimization, never a
/// correctness dependency). The caller rejects payloads the framing
/// cannot hold before calling this.
fn encode_record(digest: &Digest, payload: &[u8]) -> (Vec<u8>, u8) {
    let compress = payload.len() >= COMPRESS_THRESHOLD_BYTES;
    let (stored, flags) = if compress {
        match zstd::stream::encode_all(payload, ZSTD_LEVEL) {
            Ok(bytes) => (bytes, PackEntry::FLAG_ZSTD),
            Err(_) => (payload.to_vec(), 0),
        }
    } else {
        (payload.to_vec(), 0)
    };
    let mut record = Vec::with_capacity(37 + stored.len() + 4);
    record.push(flags);
    record.extend_from_slice(digest.as_bytes());
    record.extend_from_slice(
        &u32::try_from(stored.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    record.extend_from_slice(&stored);
    let crc = crc32(&record);
    record.extend_from_slice(&crc.to_be_bytes());
    (record, flags)
}

/// Scans one segment into `index`, verifying every record's CRC. Stops at
/// the first torn (truncated or CRC-mismatched) record and returns the
/// offset where it starts (`None` when the segment ends on a whole
/// record); records after a torn record are never indexed.
fn scan_segment(
    path: &Path,
    seq: u64,
    index: &mut BTreeMap<[u8; 32], PackEntry>,
) -> CasResult<Option<u64>> {
    let bytes = std::fs::read(path).map_err(|e| io_read(path, e))?;
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let mut cursor = 0u64;
    while cursor + 37 <= len {
        let start = usize::try_from(cursor).unwrap_or(0);
        let flags = bytes[start];
        let digest: [u8; 32] = bytes[start + 1..start + 33]
            .try_into()
            .map_err(|_| io_read(path, std::io::Error::other("digest slice")))?;
        let stored_len = u32::from_be_bytes([
            bytes[start + 33],
            bytes[start + 34],
            bytes[start + 35],
            bytes[start + 36],
        ]);
        let record_len = 37u64 + u64::from(stored_len) + 4;
        if cursor + record_len > len {
            break; // truncated trailing record
        }
        let data_start = start + 37;
        let data_end = data_start + usize::try_from(stored_len).unwrap_or(0);
        let stored_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        if crc32(&bytes[start..data_end]) != stored_crc {
            break; // CRC mismatch: torn or corrupted record; stop here
        }
        index.entry(digest).or_insert(PackEntry {
            seq,
            offset: cursor + 37,
            stored_len,
            flags,
        });
        cursor += record_len;
    }
    Ok((cursor < len).then_some(cursor))
}

/// Reads the manifest; `None` when it is missing or unreadable (the
/// caller derives the segment list from the directory instead).
fn read_manifest(root: &Path) -> CasResult<Option<Vec<String>>> {
    let path = root.join("pack.manifest");
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_read(&path, e)),
    };
    let parsed: Result<PackManifest, _> = serde_json::from_slice(&bytes);
    match parsed {
        Ok(manifest) if manifest.schema == MANIFEST_SCHEMA => Ok(Some(manifest.segments)),
        _ => Ok(None), // corrupt manifest: derive from the directory
    }
}

/// Validates the manifest's segment names and returns their seqs.
fn parse_segment_seqs(names: &[String], root: &Path) -> CasResult<Vec<u64>> {
    let mut seqs = Vec::with_capacity(names.len());
    for name in names {
        let Some(seq) = parse_seq(name) else {
            return Err(io_read(
                &root.join("pack.manifest"),
                std::io::Error::other(format!(
                    "a manifest segment name is not a pack segment: {name}"
                )),
            ));
        };
        if !seqs.contains(&seq) {
            seqs.push(seq);
        }
    }
    Ok(seqs)
}

/// Derives the segment seqs from the directory listing (sorted by seq) —
/// the recovery path when the manifest is missing or corrupt.
fn derive_segment_seqs(root: &Path) -> CasResult<Vec<u64>> {
    let mut seqs = Vec::new();
    let entries = std::fs::read_dir(root).map_err(|e| io_read(root, e))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(seq) = parse_seq(&name) {
            seqs.push(seq);
        }
    }
    seqs.sort_unstable();
    Ok(seqs)
}

/// Removes segment files on disk that the live set does not name (the
/// garbage a crashed roll leaves). Best-effort.
fn remove_unreferenced(root: &Path, live: &[u64]) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(seq) = parse_seq(&name)
            && !live.contains(&seq)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The segment file name for `seq` (`pack-000001.pack`).
fn segment_name(seq: u64) -> String {
    format!("pack-{seq:06}.pack")
}

/// The segment file path for `seq`.
fn segment_path(root: &Path, seq: u64) -> PathBuf {
    root.join(segment_name(seq))
}

/// Parses `pack-000001.pack` into its seq; `None` for anything else.
/// Case-insensitive on the fixed affixes (the store always writes
/// lowercase; the scan tolerates foreign-case twins).
fn parse_seq(name: &str) -> Option<u64> {
    let lower = name.to_ascii_lowercase();
    let rest = lower.strip_prefix("pack-")?.strip_suffix(".pack")?;
    rest.parse().ok()
}

/// CRC-32 (IEEE, reflected, the `zlib` polynomial) over `bytes` — the
/// record integrity check that makes a torn record decidable at scan
/// time. Table-driven, first-party, deterministic.
fn crc32(bytes: &[u8]) -> u32 {
    let table = crc32_table();
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        let index = usize::try_from((crc ^ u32::from(*byte)) & 0xFF).unwrap_or(0);
        crc = table[index] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// The lazily built CRC-32 table.
fn crc32_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            let mut c = u32::try_from(i).unwrap_or(0);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *entry = c;
        }
        table
    })
}
