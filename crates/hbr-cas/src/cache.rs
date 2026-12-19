//! The action cache (docs/ARCHITECTURE.md A.6, HM-10): an
//! [`ActionKey`](crate::ActionKey) maps to an [`OutputManifest`] — the
//! sorted `(relpath, Digest, mode)` list of one action's outputs — stored
//! as append-only versioned JSON at `<cache>/ac/v1/<hash[0..2]>/<hash>`.
//! [`OutputManifest::replay`] materializes the manifest through the store's
//! content blobs and proves the materialized tree by re-hashing what landed
//! on disk (HM-10 A5).
//!
//! Manifests are observational cache entries: a missing manifest is a
//! `None`, never an error (the HM-10 A1 convention), and a corrupt manifest
//! is the typed `HBR-0110`. The schema is versioned; readers reject
//! versions they do not know and tolerate unknown fields (forward
//! compatibility).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use hbr_fs::{Digest, PathToken, write_atomic};

use crate::error::{CasError, CasResult, io_read, io_write};
use crate::key::ActionKey;
use crate::store::{CasStore, Get};

/// The manifest schema version (append-only: fields are added, never
/// renumbered; a version bump is a new reader contract).
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// One materialized output file: a validated repo-relative path, its
/// content digest and its unix mode. Paths are validated against the
/// hermetic token rules (no absolute paths, no `..`) at manifest put and
/// replay time, so a manifest can never materialize outside its
/// destination root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// The repo-relative path the file lands at under the replay root.
    pub path: String,
    /// The content digest of the file bytes (a CAS content blob name).
    pub digest: Digest,
    /// The unix permission bits (only the `0o777` mask is applied).
    pub mode: u32,
}

/// The sorted manifest of one action's outputs (HM-10 scope:
/// "`ActionCache`: `ActionKey` to `OutputManifest` (relpath, digest, mode)").
/// The owning action key is the manifest's address, not a field: the cache
/// layout stores one manifest per key, so the two cannot drift apart.
///
/// # Errors
///
/// [`CasError::ManifestInvalid`] (`HBR-0110`) when a put or replay meets an
/// unsupported schema version or a path that escapes the replay root.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputManifest {
    /// The schema version this manifest was written under.
    pub schema_version: u32,
    /// The outputs, sorted by path.
    pub entries: Vec<ManifestEntry>,
}

impl OutputManifest {
    /// An empty manifest under the current schema version.
    #[must_use]
    pub fn new() -> Self {
        OutputManifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            entries: Vec::new(),
        }
    }

    /// Inserts one entry, keeping the list sorted by path (later adds at
    /// the same path replace the earlier one deterministically).
    pub fn push(&mut self, entry: ManifestEntry) {
        match self
            .entries
            .binary_search_by(|probe| probe.path.cmp(&entry.path))
        {
            Ok(index) => self.entries[index] = entry,
            Err(index) => self.entries.insert(index, entry),
        }
    }

    /// The entries, sorted by path.
    #[must_use]
    pub fn entries(&self) -> &[ManifestEntry] {
        &self.entries
    }

    /// The schema version.
    #[must_use]
    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    /// Validates the manifest against the reader contract: a known schema
    /// version and every path a hermetic relative path (HM-10 A5's
    /// precondition — a manifest can never materialize outside its root).
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) on an unsupported version
    /// or an escaping path; the detail names the entry.
    pub fn validate(&self) -> CasResult<()> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(CasError::ManifestInvalid {
                path: PathBuf::from("<manifest>"),
                detail: format!(
                    "unsupported schema version {} (this reader knows {MANIFEST_SCHEMA_VERSION})",
                    self.schema_version
                ),
            });
        }
        for entry in &self.entries {
            let valid = PathToken::new(&entry.path).is_ok();
            if !valid {
                return Err(CasError::ManifestInvalid {
                    path: PathBuf::from(&entry.path),
                    detail: "entry path is not a hermetic relative path (absolute or \
                             parent-dir components are refused)"
                        .to_owned(),
                });
            }
        }
        Ok(())
    }

    /// The canonical tree digest of the manifest: BLAKE3 keyed derivation
    /// over the sorted entries — `u32 LE path length | path | 32 digest
    /// bytes | u32 LE mode` per entry — under the `hbr:cas:manifest:v1`
    /// domain (C.3: digests are domain-separated, so a manifest digest
    /// never collides with a plain content digest).
    #[must_use]
    pub fn tree_digest(&self) -> Digest {
        let mut preimage = Vec::new();
        for entry in &self.entries {
            preimage.extend_from_slice(&u32_of(entry.path.len()).to_le_bytes());
            preimage.extend_from_slice(entry.path.as_bytes());
            preimage.extend_from_slice(entry.digest.as_bytes());
            preimage.extend_from_slice(&entry.mode.to_le_bytes());
        }
        Digest::domain("hbr:cas:manifest:v1", &preimage)
    }

    /// Materializes the manifest under `dst` (HM-10 A5): every entry's
    /// content blob is fetched from `store`, hash-verified against the
    /// entry, written to `dst/<relpath>` with its mode — all fetches happen
    /// before any write, so a missing blob leaves no partial tree. Returns
    /// the digest of what actually landed, re-hashed from disk.
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) when the manifest is
    /// invalid; [`CasError::Replay`] (`HBR-0111`) when a content blob is
    /// missing; [`CasError::VerifyMismatch`] (`HBR-0109`) when a stored
    /// blob is corrupt (it is quarantined first, per HM-10 A4);
    /// [`CasError::Write`] (`HBR-0103`) on IO failure.
    pub fn replay(&self, store: &CasStore, dst: &Path) -> CasResult<Digest> {
        self.validate()?;
        // Fetch and hash-verify everything before writing anything: no
        // partial tree can be left behind.
        let mut fetched = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            match store.get_content(&entry.digest)? {
                Get::Hit(bytes) => {
                    if Digest::of_bytes(&bytes).as_bytes() != entry.digest.as_bytes() {
                        store.quarantine_content(&entry.digest)?;
                        return Err(CasError::VerifyMismatch {
                            digest: entry.digest.to_hex(),
                        });
                    }
                    fetched.push(bytes);
                }
                Get::Miss => {
                    return Err(CasError::Replay {
                        path: entry.path.clone(),
                        detail: "the entry's content blob is missing from the store".to_owned(),
                    });
                }
            }
        }
        // Write every entry with its mode, then prove the materialization
        // by re-hashing the bytes that actually landed on disk.
        for (entry, bytes) in self.entries.iter().zip(&fetched) {
            let target = dst.join(&entry.path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| io_write(parent, io::Error::other(e)))?;
            }
            write_atomic(&target, bytes)
                .map_err(|e| io_write(&target, crate::error::io_of_fs(e)))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(
                    &target,
                    std::fs::Permissions::from_mode(entry.mode & 0o777),
                )
                .map_err(|e| io_write(&target, io::Error::other(e)))?;
            }
        }
        let mut landed = OutputManifest::new();
        for entry in &self.entries {
            let target = dst.join(&entry.path);
            let on_disk = std::fs::read(&target).map_err(|e| CasError::Replay {
                path: entry.path.clone(),
                detail: format!("the written file cannot be read back: {e}"),
            })?;
            landed.push(ManifestEntry {
                path: entry.path.clone(),
                digest: Digest::of_bytes(&on_disk),
                mode: entry.mode,
            });
        }
        Ok(landed.tree_digest())
    }
}

/// The action cache rooted at `<cache>/ac/v1` (HM-10 scope):
/// [`ActionKey`](crate::ActionKey) to [`OutputManifest`], atomic puts and
/// tolerant reads.
#[derive(Debug, Clone)]
pub struct ActionCache {
    root: PathBuf,
}

impl ActionCache {
    /// Opens (and creates) the action cache under `<cache>/ac/v1`.
    ///
    /// # Errors
    ///
    /// [`CasError::Write`] (`HBR-0103`) when the layout cannot be created.
    pub fn open(cache_dir: &Path) -> CasResult<Self> {
        let root = cache_dir.join("ac").join("v1");
        std::fs::create_dir_all(&root).map_err(|e| io_write(&root, e))?;
        Ok(ActionCache { root })
    }

    /// The cache root (`<cache>/ac/v1`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn manifest_path(&self, key: &ActionKey) -> PathBuf {
        let hex = key.digest_hex();
        self.root.join(&hex[0..2]).join(hex)
    }

    /// Stores `manifest` under `key` via atomic temp+rename. The manifest
    /// is validated first: an invalid manifest is never stored.
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) when the manifest is
    /// invalid; [`CasError::Write`] (`HBR-0103`) on IO failure.
    ///
    /// # Panics
    ///
    /// Panics only if `serde_json` fails to serialize the manifest — which
    /// cannot happen: it is plain strings, numbers and hex digests.
    pub fn put(&self, key: &ActionKey, manifest: &OutputManifest) -> CasResult<()> {
        manifest.validate()?;
        let path = self.manifest_path(key);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_write(parent, e))?;
        }
        let bytes = serde_json::to_vec_pretty(manifest)
            .expect("a manifest of strings and hex digests cannot fail to serialize");
        write_atomic(&path, &bytes).map_err(|e| io_write(&path, crate::error::io_of_fs(e)))
    }

    /// Reads the manifest stored under `key`. A missing manifest is
    /// [`Option::None`] — a value, never a panic (the HM-10 A1 convention).
    ///
    /// # Errors
    ///
    /// [`CasError::ManifestInvalid`] (`HBR-0110`) when the manifest exists
    /// but is not valid JSON or carries an unsupported schema version;
    /// [`CasError::Read`] (`HBR-0104`) for other IO failures.
    pub fn get(&self, key: &ActionKey) -> CasResult<Option<OutputManifest>> {
        let path = self.manifest_path(key);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_read(&path, e)),
        };
        let manifest: OutputManifest =
            serde_json::from_slice(&bytes).map_err(|e| CasError::ManifestInvalid {
                path: path.clone(),
                detail: e.to_string(),
            })?;
        manifest.validate()?;
        Ok(Some(manifest))
    }
}

/// Narrows a path length to `u32`.
///
/// # Panics
///
/// Panics only when a path exceeds `u32::MAX` bytes, which no filesystem
/// path reaches.
fn u32_of(len: usize) -> u32 {
    u32::try_from(len).expect("path length fits u32")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_keeps_entries_sorted_and_replaces_at_equal_paths() {
        let mut manifest = OutputManifest::new();
        manifest.push(ManifestEntry {
            path: "b.txt".to_owned(),
            digest: Digest::of_bytes(b"b"),
            mode: 0o644,
        });
        manifest.push(ManifestEntry {
            path: "a.txt".to_owned(),
            digest: Digest::of_bytes(b"a"),
            mode: 0o644,
        });
        manifest.push(ManifestEntry {
            path: "a.txt".to_owned(),
            digest: Digest::of_bytes(b"a2"),
            mode: 0o644,
        });
        let paths: Vec<&str> = manifest.entries().iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "b.txt"], "entries stay sorted by path");
        assert_eq!(manifest.entries()[0].digest, Digest::of_bytes(b"a2"));
    }

    #[test]
    fn tree_digest_separates_domains_and_tracks_every_entry() {
        let mut manifest = OutputManifest::new();
        manifest.push(ManifestEntry {
            path: "a.txt".to_owned(),
            digest: Digest::of_bytes(b"a"),
            mode: 0o644,
        });
        let base = manifest.tree_digest();

        manifest.entries[0].mode = 0o755;
        assert_ne!(
            manifest.tree_digest(),
            base,
            "the mode is part of the tree digest"
        );
        manifest.entries[0].mode = 0o644;
        manifest.push(ManifestEntry {
            path: "b.txt".to_owned(),
            digest: Digest::of_bytes(b"b"),
            mode: 0o644,
        });
        assert_ne!(
            manifest.tree_digest(),
            base,
            "a new entry changes the tree digest"
        );
    }

    #[test]
    fn validate_refuses_escaping_paths_and_unknown_versions() {
        let mut manifest = OutputManifest::new();
        manifest.push(ManifestEntry {
            path: "../escape".to_owned(),
            digest: Digest::of_bytes(b"x"),
            mode: 0o644,
        });
        let error = manifest
            .validate()
            .expect_err("an escaping path is refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0110");

        let mut future = OutputManifest::new();
        future.schema_version = 99;
        let error = future.validate().expect_err("unknown versions are refused");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0110");
    }
}
