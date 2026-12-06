//! Toolchain and SDK fingerprints (docs/ARCHITECTURE.md §12 HM-06, §5.2
//! key preimage): BLAKE3 digests over the sorted file tree, so an identical
//! layout fingerprints identically and any tool/SDK byte change changes the
//! digest (A2). Fingerprints feed the [`ActionKey`](hbr_cas) preimage from
//! HM-09 onward; they never include mtimes or paths outside the tree.

use std::path::Path;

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
    let toolchain = hash_tree(&layout.toolchain_dir)?;
    let sdk = match &layout.sdk_root {
        Some(sdk_root) => Some(hash_tree(sdk_root)?),
        None => None,
    };
    Ok(Fingerprints { toolchain, sdk })
}

/// BLAKE3 over the sorted `(relative path, file digest)` pairs of `root`.
fn hash_tree(root: &Path) -> ToolchainResult<String> {
    let tokens = walk_sorted(root).map_err(|error| ToolchainError::Fingerprint {
        path: root.to_path_buf(),
        detail: format!("sorted walk failed: {error}"),
    })?;
    let mut cache = StatCache::new();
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
