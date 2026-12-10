//! The blob store (docs/ARCHITECTURE.md A.6): blobs at
//! `<cache>/cas/v1/<hash[0..2]>/<hash>` plus observational `<hash>.meta`
//! sidecars, reflink-preferred clone-out, verify-with-quarantine, stats and
//! mark-sweep GC under an advisory lock.
//!
//! Two blob families share the one layout: action-key blobs (an action's
//! output, addressed by its [`ActionKey`] digest — HM-13's short-circuit
//! seam) and content blobs (addressed by the content's own BLAKE3 digest,
//! the replay target of an [`crate::OutputManifest`]). Both are written by
//! unique-temp + atomic rename, so concurrent puts of the same bytes leave
//! exactly one valid blob (HM-10 A3).

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hbr_fs::{CopyMechanism, Digest, FileCopy, walk_sorted, write_atomic};
use serde::{Deserialize, Serialize};

use crate::error::{CasError, CasResult, io_gc, io_meta, io_of_fs, io_read, io_write};
use crate::key::ActionKey;

/// The outcome of a [`CasStore::get`] or [`CasStore::get_content`]: either
/// the stored bytes or a miss. A missing key returns [`Get::Miss`] — never
/// a panic (HM-10 A1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Get {
    /// The bytes stored under the key.
    Hit(Vec<u8>),
    /// No blob is stored under the key.
    Miss,
}

/// Observational metadata written alongside every blob. It documents the
/// producer domain, the observed action cost and the creation time; none of
/// it is keyed or feeds behavior (A.6: "metadata is observational, never
/// keyed").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasMeta {
    /// Producer domain name (`scan`, `swiftc`, `link`, ...).
    pub domain: String,
    /// Observed cost of the producing action, in milliseconds.
    pub cost_ms: u64,
    /// Wall-clock creation timestamp (unix seconds) — observational only,
    /// never keyed (A.6: no wall-clock in keyed artifacts).
    pub created_at: u64,
}

/// The aggregate result of one mark-sweep run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Unreachable blobs removed.
    pub removed_blobs: usize,
    /// Unreachable meta sidecars removed.
    pub removed_meta: usize,
    /// Blobs kept (reachable).
    pub kept_blobs: usize,
}

/// The result of one verify pass (HM-10: "`--verify-cas` sampling re-executes
/// cache hits and compares digests; mismatch quarantines the blob and is a
/// hard error").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyReport {
    /// Blobs whose bytes hash to their name: intact.
    pub verified: usize,
    /// The digests of blobs that failed verification and were quarantined
    /// (moved under `<root>/quarantine/`), in sorted order.
    pub quarantined: Vec<String>,
}

/// Store-level totals for the stats API (HM-10 scope: "Library API for
/// cache stats, gc, verify").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CasStats {
    /// The number of blob files in the store (action-key and content
    /// blobs; quarantined copies excluded).
    pub blobs: usize,
    /// Their total size in bytes.
    pub bytes: u64,
}

/// The content-addressed store rooted at `<cache>/cas/v1` (A.6).
#[derive(Debug, Clone)]
pub struct CasStore {
    root: PathBuf,
}

impl CasStore {
    /// Opens (and creates) the store under `<cache>/cas/v1`.
    ///
    /// # Errors
    ///
    /// [`CasError::Write`] (`HBR-0103`) when the layout cannot be created.
    pub fn open(cache_dir: &Path) -> CasResult<Self> {
        let root = cache_dir.join("cas").join("v1");
        std::fs::create_dir_all(&root).map_err(|e| io_write(&root, e))?;
        Ok(CasStore { root })
    }

    /// The store root (`<cache>/cas/v1`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn bucket_dir(&self, key: &ActionKey) -> PathBuf {
        self.root.join(&key.digest_hex()[0..2])
    }

    fn blob_path(&self, key: &ActionKey) -> PathBuf {
        self.bucket_dir(key).join(key.digest_hex())
    }

    fn meta_path(&self, key: &ActionKey) -> PathBuf {
        self.bucket_dir(key)
            .join(format!("{}.meta", key.digest_hex()))
    }

    /// Stores `bytes` under `key` via atomic temp+rename, plus the
    /// observational meta sidecar. Putting identical bytes again is
    /// idempotent; putting different bytes under an existing key violates
    /// the content-addressing invariant and fails hard.
    ///
    /// # Errors
    ///
    /// [`CasError::ContentMismatch`] (`HBR-0105`) when the key already holds
    /// different bytes; [`CasError::Write`] (`HBR-0103`) on IO failure.
    ///
    /// # Panics
    ///
    /// Panics only if `serde_json` fails to serialize the plain-string meta
    /// struct, which cannot happen in practice; serialization here has no
    /// fallible inputs.
    pub fn put(&self, key: &ActionKey, bytes: &[u8], cost_ms: u64) -> CasResult<()> {
        let blob = self.blob_path(key);
        if let Some(existing) = read_blob_opt(&blob)? {
            if existing != bytes {
                return Err(CasError::ContentMismatch {
                    key: key.to_string(),
                });
            }
        } else {
            std::fs::create_dir_all(self.bucket_dir(key)).map_err(|e| io_write(&blob, e))?;
            write_atomic(&blob, bytes).map_err(|e| io_write(&blob, io_of_fs(e)))?;
        }

        let meta = CasMeta {
            domain: key.domain().to_string(),
            cost_ms,
            created_at: unix_secs(),
        };
        let meta_path = self.meta_path(key);
        let meta_bytes = serde_json::to_vec_pretty(&meta)
            .expect("a plain-string metadata struct cannot fail to serialize");
        write_atomic(&meta_path, &meta_bytes).map_err(|e| io_meta(&meta_path, io_of_fs(e)))?;
        Ok(())
    }

    /// Reads the bytes stored under `key`. A missing blob is [`Get::Miss`],
    /// never a panic and never an error (HM-03 A3).
    ///
    /// # Errors
    ///
    /// [`CasError::Read`] (`HBR-0104`) for IO failures other than a missing
    /// blob (permissions, corruption).
    pub fn get(&self, key: &ActionKey) -> CasResult<Get> {
        match read_blob_opt(&self.blob_path(key))? {
            Some(bytes) => Ok(Get::Hit(bytes)),
            None => Ok(Get::Miss),
        }
    }

    /// `true` when a blob exists under `key`.
    #[must_use]
    pub fn contains(&self, key: &ActionKey) -> bool {
        self.blob_path(key).is_file()
    }

    /// The observational meta sidecar of `key`.
    ///
    /// # Errors
    ///
    /// [`CasError::Meta`] (`HBR-0106`) when the sidecar is missing,
    /// unreadable or invalid JSON.
    pub fn meta(&self, key: &ActionKey) -> CasResult<CasMeta> {
        let path = self.meta_path(key);
        let text = std::fs::read_to_string(&path).map_err(|e| io_meta(&path, e))?;
        serde_json::from_str(&text).map_err(|e| io_meta(&path, io::Error::other(e)))
    }

    /// Materializes the blob under `key` at `dst`, preferring a reflink and
    /// falling back to `std::fs::copy` (A.6). The [`FileCopy`] is injectable
    /// so tests can fake the reflink probe (HM-02 A3 pattern).
    ///
    /// # Errors
    ///
    /// [`CasError::Read`] (`HBR-0104`) when no blob exists under `key`;
    /// [`CasError::CloneOut`] (`HBR-0108`) when the copy itself fails.
    pub fn clone_out(
        &self,
        key: &ActionKey,
        dst: &Path,
        file_copy: &FileCopy,
    ) -> CasResult<CopyMechanism> {
        let blob = self.blob_path(key);
        if !blob.is_file() {
            return Err(io_read(
                &blob,
                io::Error::other("no blob stored under this key"),
            ));
        }
        file_copy
            .copy_file(&blob, dst)
            .map_err(|source| CasError::CloneOut {
                key: key.to_string(),
                dst: dst.to_path_buf(),
                source,
            })
    }

    /// Mark-sweep garbage collection over action-key blobs: keeps every
    /// blob whose key appears in `reachable`, removes every other blob and
    /// its meta sidecar. Store iteration is sorted (A.6) so sweep decisions
    /// are deterministic. The sweep holds the store's advisory lock (HM-10
    /// scope: "`File::lock` advisory lock for GC"), so concurrent sweeps
    /// serialize; quarantined copies under `<root>/quarantine/` are
    /// unreachable garbage and are swept like any other unmarked blob.
    ///
    /// # Errors
    ///
    /// [`CasError::Gc`] (`HBR-0107`) when the walk or a removal fails.
    pub fn mark_sweep<'a>(
        &self,
        reachable: impl IntoIterator<Item = &'a ActionKey>,
    ) -> CasResult<SweepReport> {
        let mut marks = BTreeSet::new();
        for key in reachable {
            marks.insert(key.digest_hex().to_owned());
        }
        self.sweep_hex(&marks)
    }

    /// Mark-sweep garbage collection over content blobs: the same sweep as
    /// [`CasStore::mark_sweep`], marking by content [`Digest`]. The sweep
    /// removes EVERY blob outside its marks — including the other family's
    /// reachable blobs, since a content blob and an action blob are
    /// indistinguishable by name; to keep both families alive use
    /// [`CasStore::mark_sweep_all`].
    ///
    /// # Errors
    ///
    /// [`CasError::Gc`] (`HBR-0107`) when the walk or a removal fails.
    pub fn mark_sweep_content<'a>(
        &self,
        reachable: impl IntoIterator<Item = &'a Digest>,
    ) -> CasResult<SweepReport> {
        let mut marks = BTreeSet::new();
        for digest in reachable {
            marks.insert(digest.to_hex());
        }
        self.sweep_hex(&marks)
    }

    /// Mark-sweep garbage collection over BOTH blob families in one pass:
    /// the union of the action-key marks and the content marks is the keep
    /// set, so neither family sweeps the other away. This is the
    /// composition the per-family sweeps ([`CasStore::mark_sweep`] and
    /// [`CasStore::mark_sweep_content`]) cannot express — each of those
    /// removes EVERY blob outside its own marks, including the other
    /// family's reachable blobs, because the two families are
    /// indistinguishable by blob name (both are 64-hex digests under the
    /// same layout).
    ///
    /// Store iteration is sorted (A.6) so sweep decisions are
    /// deterministic; the advisory GC lock serializes concurrent sweeps.
    ///
    /// # Errors
    ///
    /// [`CasError::Gc`] (`HBR-0107`) when the walk or a removal fails.
    pub fn mark_sweep_all<'a>(
        &self,
        action_marks: impl IntoIterator<Item = &'a ActionKey>,
        content_marks: impl IntoIterator<Item = &'a Digest>,
    ) -> CasResult<SweepReport> {
        let mut marks = BTreeSet::new();
        for key in action_marks {
            marks.insert(key.digest_hex().to_owned());
        }
        for digest in content_marks {
            marks.insert(digest.to_hex());
        }
        self.sweep_hex(&marks)
    }

    /// Stores content-addressed bytes: the blob name is the BLAKE3 digest
    /// of `bytes` itself, written via unique-temp + atomic rename — so two
    /// processes putting the same bytes concurrently leave exactly one
    /// valid blob (HM-10 A3). Putting the same content again is idempotent.
    ///
    /// # Errors
    ///
    /// [`CasError::Write`] (`HBR-0103`) on IO failure.
    pub fn put_content(&self, bytes: &[u8]) -> CasResult<Digest> {
        let digest = Digest::of_bytes(bytes);
        let hex = digest.to_hex();
        let blob = self.content_path(&digest);
        if blob.is_file() {
            return Ok(digest); // the name proves the bytes: idempotent re-put
        }
        let bucket = self.root.join(&hex[0..2]);
        std::fs::create_dir_all(&bucket).map_err(|e| io_write(&bucket, e))?;
        write_atomic(&blob, bytes).map_err(|e| io_write(&blob, io_of_fs(e)))?;
        Ok(digest)
    }

    /// Reads the content blob for `digest`. A missing blob is
    /// [`Get::Miss`], never a panic (the HM-10 A1 convention, content
    /// family).
    ///
    /// # Errors
    ///
    /// [`CasError::Read`] (`HBR-0104`) for IO failures other than a missing
    /// blob.
    pub fn get_content(&self, digest: &Digest) -> CasResult<Get> {
        match read_blob_opt(&self.content_path(digest))? {
            Some(bytes) => Ok(Get::Hit(bytes)),
            None => Ok(Get::Miss),
        }
    }

    /// Verifies that each named content blob still hashes to its name
    /// (HM-10: "`--verify-cas` sampling re-executes cache hits and compares
    /// digests; mismatch quarantines the blob and is a hard error"). A
    /// corrupted blob is moved under `<root>/quarantine/<hex>` for
    /// inspection, so the next get is a Miss (HM-10 A4); the CLI surfaces
    /// the quarantine as the hard `HBR-0109` error.
    ///
    /// # Errors
    ///
    /// [`CasError::Read`] (`HBR-0104`) when a blob cannot be read;
    /// [`CasError::Write`] (`HBR-0103`) when the quarantine move fails.
    pub fn verify<'a>(
        &self,
        digests: impl IntoIterator<Item = &'a Digest>,
    ) -> CasResult<VerifyReport> {
        let mut report = VerifyReport::default();
        for digest in digests {
            let path = self.content_path(digest);
            let Some(bytes) = read_blob_opt(&path)? else {
                continue; // nothing stored under the name: nothing to verify
            };
            if Digest::of_bytes(&bytes).as_bytes() == digest.as_bytes() {
                report.verified += 1;
            } else {
                self.quarantine_content(digest)?;
                report.quarantined.push(digest.to_hex());
            }
        }
        report.quarantined.sort();
        Ok(report)
    }

    /// Moves a content blob out of the addressed layout into the quarantine
    /// directory (same volume, so the rename is atomic). The next
    /// [`CasStore::get_content`] is a Miss.
    ///
    /// # Errors
    ///
    /// [`CasError::Write`] (`HBR-0103`) when the quarantine directory or
    /// the move itself fails.
    pub fn quarantine_content(&self, digest: &Digest) -> CasResult<()> {
        let blob = self.content_path(digest);
        let dir = self.root.join("quarantine");
        std::fs::create_dir_all(&dir).map_err(|e| io_write(&dir, e))?;
        let dst = dir.join(digest.to_hex());
        std::fs::rename(&blob, &dst).map_err(|e| io_write(&blob, e))?;
        Ok(())
    }

    /// Store totals (HM-10 scope: "Library API for cache stats, gc,
    /// verify"): the blob count and their total size in bytes, from a
    /// sorted walk that skips meta sidecars.
    ///
    /// # Errors
    ///
    /// [`CasError::Gc`] (`HBR-0107`) when the walk or a stat fails.
    pub fn stats(&self) -> CasResult<CasStats> {
        let mut stats = CasStats::default();
        for token in walk_sorted(&self.root).map_err(|e| io_gc(&self.root, io_of_fs(e)))? {
            let Some((_, file)) = token.as_str().split_once('/') else {
                continue;
            };
            if file.strip_suffix(".meta").is_some() {
                continue;
            }
            let path = self.root.join(token.as_path());
            let metadata = std::fs::metadata(&path).map_err(|e| io_gc(&path, e))?;
            stats.blobs += 1;
            stats.bytes += metadata.len();
        }
        Ok(stats)
    }

    /// The content blob path for a digest: `<root>/<hex[0..2]>/<hex>`.
    fn content_path(&self, digest: &Digest) -> PathBuf {
        let hex = digest.to_hex();
        self.root.join(&hex[0..2]).join(&hex)
    }

    /// The locked sweep core: holds the advisory GC lock for the whole
    /// walk, then removes every blob (and meta sidecar) whose hex name is
    /// not in `marks`. Blob files put concurrently land under new names the
    /// walk has not seen, so they are never swept.
    ///
    /// # Errors
    ///
    /// [`CasError::Gc`] (`HBR-0107`) when the lock, walk or a removal
    /// fails.
    fn sweep_hex(&self, marks: &BTreeSet<String>) -> CasResult<SweepReport> {
        let _lock = GcLock::acquire(&self.root)?;

        let mut report = SweepReport::default();
        for token in walk_sorted(&self.root).map_err(|e| io_gc(&self.root, io_of_fs(e)))? {
            // Tokens below the root are "<2-hex bucket>/<digest>[.meta]";
            // root-level files (the lock itself) carry no '/' and are
            // skipped, as do bucket directories.
            let Some((_, file)) = token.as_str().split_once('/') else {
                continue;
            };
            // Transient put files (`<digest>.hbr-tmp-<pid>-<n>`) are
            // in-flight writes: the putting process renames or removes
            // them atomically, so a sweep that meets one leaves it alone
            // instead of racing the rename (the concurrent-put GC test).
            if file.contains(".hbr-tmp-") {
                continue;
            }
            let path = self.root.join(token.as_path());
            match file.strip_suffix(".meta") {
                Some(digest) => {
                    if !marks.contains(digest) {
                        std::fs::remove_file(&path).map_err(|e| io_gc(&path, e))?;
                        report.removed_meta += 1;
                    }
                }
                None => {
                    if marks.contains(file) {
                        report.kept_blobs += 1;
                    } else {
                        std::fs::remove_file(&path).map_err(|e| io_gc(&path, e))?;
                        report.removed_blobs += 1;
                    }
                }
            }
        }
        Ok(report)
    }
}

/// The advisory GC lock (`<root>/.gc.lock`, `File::lock`), held for the
/// duration of one sweep: concurrent sweeps serialize instead of racing
/// each other's removals (HM-10 scope). Released on drop.
struct GcLock {
    _file: std::fs::File,
}

impl GcLock {
    /// Opens (and creates) the lock file and takes its blocking lock.
    ///
    /// # Errors
    ///
    /// [`CasError::Gc`] (`HBR-0107`) when the file cannot be opened or the
    /// lock cannot be taken.
    fn acquire(root: &Path) -> CasResult<Self> {
        let path = root.join(".gc.lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| io_gc(&path, e))?;
        file.lock().map_err(|e| io_gc(&path, e))?;
        Ok(GcLock { _file: file })
    }
}

fn read_blob_opt(path: &Path) -> CasResult<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_read(path, e)),
    }
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_secs_is_monotonic_enough_for_observability() {
        let a = unix_secs();
        let b = unix_secs();
        assert!(b >= a, "clock does not go backwards");
    }
}
