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
use hbr_fs::{Digest, StatCache, WalkOptions, walk_sorted_with};

use crate::error::{ToolchainError, ToolchainResult};

/// The computed fingerprints (hex BLAKE3 digests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprints {
    /// Digest over the toolchain tree (tools, toolchain files), sorted.
    pub toolchain: String,
    /// Digest over the SDK tree, sorted; `None` when no SDK was probed.
    pub sdk: Option<String>,
}

/// The identity stamp of a probed layout: its paths plus the content
/// digests of the files an Xcode install or update rewrites
/// (`Info.plist`, `SDKSettings.plist`, `version.plist`) and the mtime of
/// each tree's root directory.
///
/// A real SDK holds tens of thousands of files and walking them costs
/// hundreds of milliseconds on every command, so a caller caches the tree
/// fingerprints keyed on this stamp: a matching stamp identifies the same
/// Xcode install that produced the cached fingerprint. The identity files
/// are content-hashed (not just stat-ed), so a rewritten version file
/// always busts the stamp even when its mtime and size did not move. What
/// the stamp deliberately does not see is an in-place edit of a file deep
/// inside an installed SDK — the same boundary Xcode and `SwiftPM` draw when
/// they treat the toolchain as immutable between installs.
#[must_use]
pub fn layout_stamp(layout: &crate::probe::ToolchainLayout) -> String {
    let mut hasher = Hasher::new();
    hasher.update(layout.developer_dir.display().to_string().as_bytes());
    hasher.update(layout.toolchain_dir.display().to_string().as_bytes());
    for root in [Some(&layout.toolchain_dir), layout.sdk_root.as_ref()]
        .into_iter()
        .flatten()
    {
        hasher.update(root.display().to_string().as_bytes());
        stamp_metadata(root, &mut hasher);
        for name in ["Info.plist", "SDKSettings.plist", "version.plist"] {
            let path = root.join(name);
            hasher.update(path.display().to_string().as_bytes());
            match std::fs::read(&path) {
                Ok(bytes) => {
                    hasher.update(b"present");
                    hasher.update(Digest::of_bytes(&bytes).as_bytes());
                }
                Err(_) => {
                    hasher.update(b"absent");
                }
            }
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// Stamps one path's mtime and size: the root directory's mtime moves when
/// an install adds, removes or renames an entry beside it.
fn stamp_metadata(path: &Path, hasher: &mut Hasher) {
    hasher.update(path.display().to_string().as_bytes());
    match std::fs::metadata(path) {
        Ok(meta) => {
            hasher.update(b"present");
            let mtime = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_nanos());
            hasher.update(&mtime.to_le_bytes());
            hasher.update(&meta.len().to_le_bytes());
        }
        Err(_) => {
            hasher.update(b"absent");
        }
    }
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

/// The layout identity stamp (the 24-module corpus's warm-probe half):
/// a BLAKE3 hex digest over the identity files an Xcode install rewrites —
/// the toolchain's `Info.plist` and the SDK's `SDKSettings.plist` and
/// `version.plist` — plus each tree root's mtime. The identity files are
/// CONTENT-hashed, never stat-ed: a same-size same-mtime rewrite still
/// busts the stamp (the stat-only draft answered the old install forever).
/// A matching stamp lets the warm probe reuse the previous tree
/// fingerprints instead of re-walking tens of thousands of SDK files per
/// command (A2: stable across probes of an identical layout, changed by
/// any identity-content change).
#[must_use]
pub fn layout_stamp(layout: &crate::probe::ToolchainLayout) -> String {
    let mut hasher = Hasher::new();
    stamp_file(
        &mut hasher,
        b"toolchain-info-plist",
        &layout.toolchain_dir.join("Info.plist"),
    );
    stamp_mtime(&mut hasher, b"toolchain-root-mtime", &layout.toolchain_dir);
    match &layout.sdk_root {
        Some(sdk_root) => {
            stamp_file(
                &mut hasher,
                b"sdk-settings-plist",
                &sdk_root.join("SDKSettings.plist"),
            );
            stamp_file(
                &mut hasher,
                b"sdk-version-plist",
                &sdk_root.join("version.plist"),
            );
            stamp_mtime(&mut hasher, b"sdk-root-mtime", sdk_root);
        }
        None => {
            hasher.update(b"sdk:absent");
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// Feeds one identity file's tag plus its content bytes into the stamp;
/// an unreadable or absent file feeds the tag and an absent marker, so
/// presence is part of the stamp deterministically.
fn stamp_file(hasher: &mut Hasher, tag: &[u8], path: &Path) {
    hasher.update(tag);
    match std::fs::read(path) {
        Ok(bytes) => {
            hasher.update(b"present");
            hasher.update(&bytes);
        }
        Err(_) => {
            hasher.update(b"absent");
        }
    }
}

/// Feeds one tree root's mtime into the stamp (the coarse half: the
/// identity files carry the content; the mtime moves when an install
/// rearranges the root). A missing or pre-epoch timestamp hashes as
/// absent.
fn stamp_mtime(hasher: &mut Hasher, tag: &[u8], root: &Path) {
    hasher.update(tag);
    let seconds = std::fs::metadata(root)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    match seconds {
        Some(elapsed) => {
            hasher.update(b"present");
            hasher.update(&elapsed.as_secs().to_le_bytes());
            hasher.update(&elapsed.subsec_nanos().to_le_bytes());
        }
        None => {
            hasher.update(b"absent");
        }
    }
}

/// The stamp-keyed fingerprint memo (`fingerprints.v1`, the warm probe's
/// short-circuit): the fingerprints of the previous walk keyed by
/// [`layout_stamp`]. A matching stamp answers the fingerprints with zero
/// tree walks; a missing, corrupt or stamp-mismatched memo is the cold
/// path (an optimization, never trusted — the HM-04 load contract).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FingerprintMemo {
    /// The [`layout_stamp`] the fingerprints were computed at.
    pub stamp: String,
    /// The fingerprints the previous probe computed.
    pub fingerprints: Fingerprints,
}

/// Loads the memo from `<meta_dir>/fingerprints.v1`. `None` on any
/// missing, corrupt or shape-mismatched file (the cold path; never a
/// diagnostic — the memo is an optimization).
#[must_use]
pub fn load_fingerprint_memo(meta_dir: &Path) -> Option<FingerprintMemo> {
    let bytes = std::fs::read(meta_dir.join("fingerprints.v1")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let stamp = value.get("stamp")?.as_str()?.to_owned();
    let fingerprints = value.get("fingerprints")?;
    let toolchain = fingerprints.get("toolchain")?.as_str()?.to_owned();
    let sdk = match fingerprints.get("sdk") {
        Some(serde_json::Value::Null) | None => None,
        Some(value) => Some(value.as_str()?.to_owned()),
    };
    Some(FingerprintMemo {
        stamp,
        fingerprints: Fingerprints { toolchain, sdk },
    })
}

/// Stores the memo at `<meta_dir>/fingerprints.v1` for the next probe.
///
/// # Errors
///
/// The underlying [`hbr_fs::FsError`]; a failed store only costs a re-walk
/// on the next probe, never correctness.
pub fn store_fingerprint_memo(
    meta_dir: &Path,
    memo: &FingerprintMemo,
) -> Result<(), hbr_fs::FsError> {
    let path = meta_dir.join("fingerprints.v1");
    let value = serde_json::json!({
        "stamp": memo.stamp,
        "fingerprints": {
            "toolchain": memo.fingerprints.toolchain,
            "sdk": memo.fingerprints.sdk,
        },
    });
    let rendered = serde_json::to_string(&value).map_err(|error| hbr_fs::FsError::AtomicWrite {
        path: path.clone(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()),
    })?;
    hbr_fs::write_atomic(&path, rendered.as_bytes())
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
    // A real Xcode SDK carries tens of thousands of files: the walk runs
    // in parallel subtrees and the per-file digests fan out over the
    // available cores (the stat cache is sharded, so the passes compose).
    let mut tokens = walk_sorted_with(
        root,
        &WalkOptions {
            parallel: true,
            ..WalkOptions::default()
        },
    )
    .map_err(|error| ToolchainError::Fingerprint {
        path: root.to_path_buf(),
        detail: format!("sorted walk failed: {error}"),
    })?;
    tokens.sort();
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(8);
    let chunk = tokens.len().div_ceil(workers).max(1);
    // The stat of every token (`is_file`) rides the workers too: a real
    // SDK has tens of thousands of entries and a sequential pass over
    // them costs as much as the hashing itself.
    let mut digests: Vec<(&hbr_fs::PathToken, Digest)> = Vec::with_capacity(tokens.len());
    let mut failure: Option<ToolchainError> = None;
    std::thread::scope(|scope| {
        let handles: Vec<_> = tokens
            .chunks(chunk)
            .map(|slice| {
                scope.spawn(
                    move || -> Result<Vec<(&hbr_fs::PathToken, Digest)>, String> {
                        let mut out = Vec::new();
                        for token in slice {
                            let path = root.join(token.as_path());
                            if !path.is_file() {
                                continue; // directories contribute no bytes
                            }
                            let digest = cache
                                .digest(root, token)
                                .map_err(|error| format!("{}: {error}", token.as_str()))?;
                            out.push((token, digest));
                        }
                        Ok(out)
                    },
                )
            })
            .collect();
        for handle in handles {
            let results = match handle.join() {
                Ok(Ok(results)) => results,
                Ok(Err(detail)) => {
                    failure = Some(ToolchainError::Fingerprint {
                        path: root.to_path_buf(),
                        detail: format!("file digest failed: {detail}"),
                    });
                    return;
                }
                Err(_) => {
                    failure = Some(ToolchainError::Fingerprint {
                        path: root.to_path_buf(),
                        detail: "the digest worker panicked".to_owned(),
                    });
                    return;
                }
            };
            digests.extend(results);
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    digests.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
    let mut hasher = Hasher::new();
    for (token, digest) in &digests {
        hasher.update(token.as_str().as_bytes());
        hasher.update(digest.as_bytes());
    }
    Ok(hasher.finalize().to_hex().to_string())
}
