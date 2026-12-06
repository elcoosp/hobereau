//! The blob store (docs/ARCHITECTURE.md §5.2): blobs at
//! `<cache>/cas/v1/<hash[0..2]>/<hash>` plus observational `<hash>.meta`
//! sidecars, reflink-preferred clone-out, and mark-sweep GC.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hbr_fs::{CopyMechanism, FileCopy, walk_sorted, write_atomic};
use serde::{Deserialize, Serialize};

use crate::error::{CasError, CasResult, io_gc, io_meta, io_of_fs, io_read, io_write};
use crate::key::ActionKey;

/// The outcome of a [`CasStore::get`]: either the stored bytes or a miss.
/// A missing key returns [`Get::Miss`] — never a panic (HM-03 A3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Get {
    /// The bytes stored under the key.
    Hit(Vec<u8>),
    /// No blob is stored under the key.
    Miss,
}

/// Observational metadata written alongside every blob. It documents the
/// producer domain, the observed action cost and the creation time; none of
/// it is keyed or feeds behavior (§5.2: "metadata is observational, never
/// keyed").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasMeta {
    /// Producer domain name (`scan`, `swiftc`, `link`, ...).
    pub domain: String,
    /// Observed cost of the producing action, in milliseconds.
    pub cost_ms: u64,
    /// Wall-clock creation timestamp (unix seconds) — observational only,
    /// never keyed (§6: no wall-clock in keyed artifacts).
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

/// The content-addressed store rooted at `<cache>/cas/v1` (§5.2).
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
    /// falling back to `std::fs::copy` (§5.2). The [`FileCopy`] is injectable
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

    /// Mark-sweep garbage collection: keeps every blob whose key appears in
    /// `reachable`, removes every other blob and its meta sidecar. Store
    /// iteration is sorted (§5.1) so sweep decisions are deterministic.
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

        let mut report = SweepReport::default();
        for token in walk_sorted(&self.root).map_err(|e| io_gc(&self.root, io_of_fs(e)))? {
            // Tokens below the root are "<2-hex bucket>/<digest>[.meta]";
            // bucket directories themselves carry no '/' and are skipped.
            let Some((_, file)) = token.as_str().split_once('/') else {
                continue;
            };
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
