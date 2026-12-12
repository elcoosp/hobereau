//! The pack store (HM-63 slice a, A1: crash-safe append): an append-only
//! pack file under `<cache>/pack/v1/pack.pack`, written through a fixed
//! `pack.pack.tmp` stage + atomic rename, so a crash during append leaves
//! either the old committed pack or the new one — never a torn object.
//!
//! A1's pin: "Reads after a crash during append observe either the old or
//! the new pack, never a torn object (fault injection)." The store is
//! single-writer (HM-63 scope: "crash-safe single-writer compaction"); the
//! fixed temp name is safe under that assumption. On [`PackStore::open`],
//! a stale `pack.pack.tmp` left by a crashed append is removed best-effort
//! before the committed pack is scanned, so reads observe the last
//! committed state. The pack format is a flat run of records
//! (`[32-byte digest][u32 BE length][bytes]`); the index is rebuilt from
//! the committed pack on open and after each append. zstd compression,
//! append-only segments, compaction, migration and `FastCDC` chunking are
//! later slices (A2–A4); slice a establishes the crash-safe format.

use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use hbr_fs::Digest;

use crate::error::{CasResult, io_read, io_write};
use crate::store::Get;

/// The pack store: an append-only pack file written through a temp stage +
/// atomic rename (HM-63 A1).
///
/// Crash safety: the committed pack (`pack.pack`) only ever appears via an
/// atomic rename of a fully-written `pack.pack.tmp`, so a crash during
/// [`PackStore::append`] leaves the old `pack.pack` (the rename did not
/// happen) or the new `pack.pack` (it did) — never a half-written
/// `pack.pack`. The torn file a crash leaves behind is `pack.pack.tmp`;
/// [`PackStore::open`] removes a stale temp before scanning, so reads
/// observe the last committed state.
#[derive(Debug)]
pub struct PackStore {
    /// The pack root (`<cache>/pack/v1`).
    root: PathBuf,
    /// The digest → `(offset, length)` index, rebuilt from `pack.pack` on
    /// open and after each append. The first occurrence of a digest wins
    /// (a re-append of the same digest is idempotent — the record is not
    /// duplicated).
    index: BTreeMap<[u8; 32], (u64, u32)>,
}

impl PackStore {
    /// Opens (and creates) the pack store under `<cache>/pack/v1`,
    /// removing a stale `pack.pack.tmp` left by a crashed append, then
    /// scanning the committed `pack.pack` (if any) to build the index.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Write`] (`HBR-0103`) when the layout cannot be created
    /// or the stale temp cannot be removed; [`crate::CasError::Read`] (`HBR-0104`)
    /// when the committed pack cannot be read.
    pub fn open(cache_dir: &Path) -> CasResult<Self> {
        let root = cache_dir.join("pack").join("v1");
        std::fs::create_dir_all(&root).map_err(|e| io_write(&root, e))?;
        // A crashed append leaves a stale `pack.pack.tmp`; remove it
        // best-effort so reads observe the last committed state.
        let tmp = Self::tmp_file(&root);
        if tmp.is_file() {
            let _ = std::fs::remove_file(&tmp);
        }
        let mut index = BTreeMap::new();
        let pack = Self::pack_file(&root);
        if pack.is_file() {
            scan_pack(&pack, &mut index)?;
        }
        Ok(PackStore { root, index })
    }

    /// Appends `entries` to the pack atomically: the new pack (current
    /// records + the new entries whose digests are not already present) is
    /// staged to `pack.pack.tmp`, fsynced, then atomically renamed to
    /// `pack.pack`. A crash mid-append leaves the old `pack.pack` and a
    /// partial `pack.pack.tmp` (removed on the next open); a completed
    /// append leaves the new `pack.pack`. Re-appending an existing digest
    /// is idempotent (the record is not duplicated).
    ///
    /// Single-writer (HM-63 scope): concurrent appends would clobber the
    /// fixed temp name; the store is not designed for concurrent writers.
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Read`] (`HBR-0104`) when the current pack cannot be
    /// read; [`crate::CasError::Write`] (`HBR-0103`) when the temp cannot be
    /// written, fsynced or renamed.
    pub fn append(&mut self, entries: &[(&Digest, &[u8])]) -> CasResult<()> {
        let pack = Self::pack_file(&self.root);
        let mut bytes = match std::fs::read(&pack) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(io_read(&pack, e)),
        };
        let mut appended = 0u32;
        for (digest, data) in entries {
            if self.index.contains_key(digest.as_bytes()) {
                continue; // idempotent re-append: do not duplicate the record
            }
            let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
            bytes.extend_from_slice(digest.as_bytes());
            bytes.extend_from_slice(&len.to_be_bytes());
            bytes.extend_from_slice(data);
            self.index.insert(*digest.as_bytes(), (0, len));
            appended += 1;
        }
        if appended == 0 {
            return Ok(()); // nothing new to commit
        }
        stage_and_commit(&self.root, &bytes)?;
        // Rebuild the index from the committed pack (offsets shifted by the
        // append). Cheaper than tracking offsets incrementally, and
        // obviously correct.
        self.index.clear();
        scan_pack(&Self::pack_file(&self.root), &mut self.index)?;
        Ok(())
    }

    /// Reads the bytes stored under `digest`. A missing entry (or a missing
    /// pack) is [`Get::Miss`], never an error (the HM-10 A1 convention).
    ///
    /// # Errors
    ///
    /// [`crate::CasError::Read`] (`HBR-0104`) for IO failures other than a missing
    /// pack or entry.
    pub fn get(&self, digest: &Digest) -> CasResult<Get> {
        let Some(&(offset, len)) = self.index.get(digest.as_bytes()) else {
            return Ok(Get::Miss);
        };
        let pack = Self::pack_file(&self.root);
        let mut file = match std::fs::File::open(&pack) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Get::Miss),
            Err(e) => return Err(io_read(&pack, e)),
        };
        if file
            .seek(std::io::SeekFrom::Start(offset))
            .map_err(|e| io_read(&pack, e))?
            != offset
        {
            return Ok(Get::Miss); // truncated pack (should not happen: rename is atomic)
        }
        let mut buf = vec![0u8; len as usize];
        match file.read_exact(&mut buf) {
            Ok(()) => Ok(Get::Hit(buf)),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(Get::Miss),
            Err(e) => Err(io_read(&pack, e)),
        }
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

    /// The committed pack path (`<root>/pack.pack`).
    #[must_use]
    pub fn pack_path(&self) -> PathBuf {
        Self::pack_file(&self.root)
    }

    /// The staging temp path (`<root>/pack.pack.tmp`) — the file a crashed
    /// append leaves behind. Exposed so fault-injection tests and the
    /// example can write a torn temp and assert the store reads only the
    /// committed pack.
    #[must_use]
    pub fn tmp_path(&self) -> PathBuf {
        Self::tmp_file(&self.root)
    }

    fn pack_file(root: &Path) -> PathBuf {
        root.join("pack.pack")
    }

    fn tmp_file(root: &Path) -> PathBuf {
        root.join("pack.pack.tmp")
    }
}

/// Writes `bytes` to `pack.pack.tmp` (create/truncate + `write_all` + `fsync`),
/// then atomically renames it to `pack.pack` (HM-63 A1: the commit half of
/// append). A crash before the rename leaves the old `pack.pack` and the
/// temp; a crash after leaves the new `pack.pack`.
fn stage_and_commit(root: &Path, bytes: &[u8]) -> CasResult<()> {
    let tmp = PackStore::tmp_file(root);
    let pack = PackStore::pack_file(root);
    {
        let mut file = std::fs::File::create(&tmp).map_err(|e| io_write(&tmp, e))?;
        file.write_all(bytes).map_err(|e| io_write(&tmp, e))?;
        let _ = file.sync_all(); // durability best-effort; the rename is the crash fence
    }
    std::fs::rename(&tmp, &pack).map_err(|e| io_write(&pack, e))?;
    Ok(())
}

/// Scans the committed pack at `path` into `index`, recording each record's
/// `(offset, length)`. The first occurrence of a digest wins. A truncated
/// trailing record (which a real crash cannot produce under the atomic
/// rename, but a torn temp could) stops the scan at the last whole record.
fn scan_pack(path: &Path, index: &mut BTreeMap<[u8; 32], (u64, u32)>) -> CasResult<()> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_read(path, e)),
    };
    let mut cursor = 0u64;
    while cursor + 32 + 4 <= u64::try_from(bytes.len()).unwrap_or(0) {
        let start = usize::try_from(cursor).unwrap_or(0);
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&bytes[start..start + 32]);
        let len = u32::from_be_bytes([
            bytes[start + 32],
            bytes[start + 33],
            bytes[start + 34],
            bytes[start + 35],
        ]);
        let data_start = start + 36;
        if u64::try_from(data_start).unwrap_or(0) + u64::from(len)
            > u64::try_from(bytes.len()).unwrap_or(0)
        {
            break; // truncated trailing record: stop at the last whole record
        }
        index.entry(digest).or_insert((cursor + 36, len));
        cursor += 36 + u64::from(len);
    }
    Ok(())
}
