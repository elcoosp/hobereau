//! Toolchain and SDK fingerprints (HM-16, A.6 `ActionKey` preimage): BLAKE3
//! digests over the sorted file tree, so an identical layout fingerprints
//! identically and any tool/SDK byte change changes the digest (A2).
//! Fingerprints feed the `ActionKey` preimage from HM-09 onward; they never
//! include mtimes or paths outside the tree. The HM-16 [`ProbeCache`] makes
//! the warm probe a stat pass (A4: "A warm probe performs no hashing of
//! tool binaries (stat-guided)"): digests persist at
//! `<cache>/toolchain-meta` and re-hash only when the stat signature
//! `(mtime, ctime, size, inode, dev)` of a file changed.

use std::path::{Path, PathBuf};

use blake3::Hasher;
use hbr_fs::{StatCache, walk_sorted};

use crate::error::{ToolchainError, ToolchainResult};

/// The computed fingerprints (hex BLAKE3 digests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprints {
    /// Digest over the toolchain tree (tools, toolchain files), sorted.
    pub toolchain: String,
    /// Digest over the SDK tree, sorted; `None` when no SDK was probed.
    pub sdk: Option<String>,
}

/// Fingerprints the probed layout: the toolchain tree and, when present,
/// the SDK tree.
///
/// # Errors
///
/// [`ToolchainError::Fingerprint`] (`HBR-0308`) when the sorted walk or a
/// file hash fails I/O-wise.
pub fn fingerprint(layout: &crate::probe::ToolchainLayout) -> ToolchainResult<Fingerprints> {
    let cache = ProbeCache::memory();
    fingerprint_cached(layout, &cache)
}

/// The stat-guided probe cache (HM-16 scope: "stat-guided cache in
/// `<cache>/toolchain-meta`"): digests are keyed by the HM-04 stat
/// signature and persist across probes, so a warm probe re-hashes nothing.
pub struct ProbeCache {
    stat: StatCache,
    /// Where the cache persists; `None` for the ephemeral cold path.
    path: Option<PathBuf>,
}

impl ProbeCache {
    /// An in-memory cache: every file hashes once per call, nothing
    /// persists (the cold path [`fingerprint`] uses).
    #[must_use]
    pub fn memory() -> Self {
        ProbeCache {
            stat: StatCache::new(),
            path: None,
        }
    }

    /// Loads the cache from `<meta_dir>/stat.v1`. A missing or corrupt
    /// file is the cold path: an empty cache, no diagnostics (the HM-04
    /// load contract — stat-guided skipping is an optimization, never
    /// trusted).
    #[must_use]
    pub fn open(meta_dir: &Path) -> Self {
        let path = meta_dir.join("stat.v1");
        let stat = match StatCache::load(&path) {
            load if load.diagnostics.is_empty() => load.cache,
            _ => StatCache::new(),
        };
        ProbeCache {
            stat,
            path: Some(path),
        }
    }

    /// How many files this cache re-hashed so far (HM-16 A4 observability:
    /// a warm probe reports zero).
    #[must_use]
    pub fn rehashes(&self) -> usize {
        self.stat.rehashes()
    }

    /// Persists the cache for the next probe. [`ProbeCache::memory`]
    /// caches are a no-op.
    ///
    /// # Errors
    ///
    /// [`ToolchainError::Fingerprint`] when the write fails; a failed
    /// persist only costs re-hashes on the next probe, never correctness.
    pub fn persist(&self) -> ToolchainResult<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        self.stat
            .save(path)
            .map_err(|error| ToolchainError::Fingerprint {
                path: path.clone(),
                detail: format!("stat cache persist failed: {error}"),
            })
    }
}

/// Fingerprints the probed layout through a caller-owned cache: open it
/// from `<cache>/toolchain-meta`, probe, [`ProbeCache::persist`] — the
/// warm second probe then performs no hashing (HM-16 A4).
///
/// # Errors
///
/// [`ToolchainError::Fingerprint`] (`HBR-0308`) when the sorted walk or a
/// file hash fails I/O-wise.
pub fn fingerprint_cached(
    layout: &crate::probe::ToolchainLayout,
    cache: &ProbeCache,
) -> ToolchainResult<Fingerprints> {
    let toolchain = hash_tree(&layout.toolchain_dir, &cache.stat)?;
    let sdk = match &layout.sdk_root {
        Some(sdk_root) => Some(hash_tree(sdk_root, &cache.stat)?),
        None => None,
    };
    Ok(Fingerprints { toolchain, sdk })
}

/// BLAKE3 over the sorted `(relative path, file digest)` pairs of `root`,
/// hashed through `cache`.
fn hash_tree(root: &Path, cache: &StatCache) -> ToolchainResult<String> {
    let tokens = walk_sorted(root).map_err(|error| ToolchainError::Fingerprint {
        path: root.to_path_buf(),
        detail: format!("sorted walk failed: {error}"),
    })?;
    let mut hasher = Hasher::new();
    for token in &tokens {
        let path = root.join(token.as_path());
        if !path.is_file() {
            continue; // directories contribute no bytes
        }
        let digest = cache
            .digest(root, token)
            .map_err(|error| ToolchainError::Fingerprint {
                path,
                detail: format!("file digest failed: {error}"),
            })?;
        hasher.update(token.as_str().as_bytes());
        hasher.update(digest.as_bytes());
    }
    Ok(hasher.finalize().to_hex().to_string())
}
