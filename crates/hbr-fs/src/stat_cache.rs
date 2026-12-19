//! The [`StatCache`]: stat-tuple-guided BLAKE3 digests, safe to share across
//! scheduler threads and persistent across runs (docs/ARCHITECTURE.md A.6,
//! HM-04).
//!
//! The cache skips a re-hash exactly when `(mtime, ctime, size, inode, dev)`
//! is unchanged *and* the entry is outside the racy window (git's
//! racy-index rule: an entry recorded within the filesystem granularity
//! window of the file's mtime may be stale, so it is re-hashed until
//! settled). mtime never enters a key — the digest is the content identity.

use std::collections::HashMap;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hbr_diag::Diagnostic;

use crate::atomic::write_atomic;
use crate::digest::{Digest, HashPolicy, hash_file};
use crate::error::{FsError, FsResult, io_stat};
use crate::token::PathToken;

/// Number of lock shards (HM-04 scope: "64 shards by token hash").
const SHARDS: usize = 64;

/// The persisted-cache framing: magic, version, checksummed payload.
const MAGIC: &[u8; 8] = b"HBRSC001";
const FORMAT_VERSION: u32 = 1;

/// One cached file identity: the stat tuple, the mode (observability and
/// persistence only — a mode change does not invalidate content), the digest
/// and the moment the entry was recorded (for the racy window).
#[derive(Clone, Copy, Debug)]
struct Entry {
    mtime_secs: i64,
    mtime_nanos: i64,
    ctime_secs: i64,
    ctime_nanos: i64,
    size: u64,
    inode: u64,
    dev: u64,
    mode: u32,
    digest: Digest,
    recorded_at: SystemTime,
}

impl Entry {
    /// Builds an entry from fresh metadata and a newly hashed digest.
    fn from_meta(meta: &std::fs::Metadata, digest: Digest, recorded_at: SystemTime) -> Self {
        Entry {
            mtime_secs: meta.mtime(),
            mtime_nanos: meta.mtime_nsec(),
            ctime_secs: meta.ctime(),
            ctime_nanos: meta.ctime_nsec(),
            size: meta.len(),
            inode: meta.ino(),
            dev: meta.dev(),
            mode: meta.mode(),
            digest,
            recorded_at,
        }
    }

    /// The content-invalidation tuple: `(mtime, ctime, size, inode, dev)`.
    fn matches(&self, current: &CurrentStat) -> bool {
        self.mtime_secs == current.mtime_secs
            && self.mtime_nanos == current.mtime_nanos
            && self.ctime_secs == current.ctime_secs
            && self.ctime_nanos == current.ctime_nanos
            && self.size == current.size
            && self.inode == current.inode
            && self.dev == current.dev
    }

    /// `true` when the entry was recorded more than the racy window after
    /// the file's last modification (git's racy-index rule: settled).
    fn is_settled(&self, window: Duration) -> bool {
        let mtime = unix_time(self.mtime_secs, self.mtime_nanos);
        match self.recorded_at.duration_since(mtime) {
            Ok(delta) => delta > window,
            // mtime at/after the recording moment (clock skew): racy.
            Err(_) => false,
        }
    }

    /// Appends the little-endian record to `out` (token first).
    fn encode(&self, token: &str, out: &mut Vec<u8>) {
        let token_bytes = token.as_bytes();
        let token_len = u16::try_from(token_bytes.len()).expect("persisted tokens fit in 64 KiB");
        out.extend_from_slice(&token_len.to_le_bytes());
        out.extend_from_slice(token_bytes);
        out.extend_from_slice(&self.mtime_secs.to_le_bytes());
        out.extend_from_slice(&self.mtime_nanos.to_le_bytes());
        out.extend_from_slice(&self.ctime_secs.to_le_bytes());
        out.extend_from_slice(&self.ctime_nanos.to_le_bytes());
        out.extend_from_slice(&self.size.to_le_bytes());
        out.extend_from_slice(&self.inode.to_le_bytes());
        out.extend_from_slice(&self.dev.to_le_bytes());
        out.extend_from_slice(&self.mode.to_le_bytes());
        out.extend_from_slice(self.digest.as_bytes());
        let recorded = self.recorded_at.duration_since(UNIX_EPOCH);
        match recorded {
            Ok(delta) => {
                out.extend_from_slice(&delta.as_secs().cast_signed().to_le_bytes());
                out.extend_from_slice(&delta.subsec_nanos().to_le_bytes());
            }
            Err(skew) => {
                // recorded_at before the epoch (impossible clocks): keep the
                // record decodable, marking it maximally racy.
                out.extend_from_slice(&i64::MIN.to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes());
                let _ = skew;
            }
        }
    }

    /// Decodes one record from `raw` at `cursor`; returns the token and the
    /// entry, or `None` when anything is out of bounds or unparsable.
    fn decode(cursor: &mut FrameCursor) -> Option<(PathToken, Entry)> {
        let token_len = usize::from(cursor.u16()?);
        let token_bytes = cursor.take(token_len)?;
        let token = PathToken::new(std::str::from_utf8(token_bytes).ok()?).ok()?;
        let mtime_secs = cursor.i64()?;
        let mtime_nanos = cursor.i64()?;
        let ctime_secs = cursor.i64()?;
        let ctime_nanos = cursor.i64()?;
        let size = cursor.u64()?;
        let inode = cursor.u64()?;
        let dev = cursor.u64()?;
        let mode = cursor.u32()?;
        let digest_bytes: [u8; 32] = cursor.take(32)?.try_into().ok()?;
        let recorded_secs = cursor.i64()?;
        let recorded_nanos = cursor.u32()?;
        let entry = Entry {
            mtime_secs,
            mtime_nanos,
            ctime_secs,
            ctime_nanos,
            size,
            inode,
            dev,
            mode,
            digest: Digest::from_raw(digest_bytes),
            recorded_at: unix_time(recorded_secs, i64::from(recorded_nanos)),
        };
        Some((token, entry))
    }
}

/// A bounds-checked little-endian cursor over the persisted frame.
struct FrameCursor<'a> {
    raw: &'a [u8],
    pos: usize,
}

impl FrameCursor<'_> {
    /// Takes `len` bytes, advancing the cursor; `None` past the end.
    fn take(&mut self, len: usize) -> Option<&[u8]> {
        let end = self.pos.checked_add(len)?;
        if end > self.raw.len() {
            return None;
        }
        let slice = &self.raw[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

/// The freshly stat'ed tuple compared against a cached [`Entry`].
struct CurrentStat {
    mtime_secs: i64,
    mtime_nanos: i64,
    ctime_secs: i64,
    ctime_nanos: i64,
    size: u64,
    inode: u64,
    dev: u64,
}

impl CurrentStat {
    fn of(meta: &std::fs::Metadata) -> Self {
        CurrentStat {
            mtime_secs: meta.mtime(),
            mtime_nanos: meta.mtime_nsec(),
            ctime_secs: meta.ctime(),
            ctime_nanos: meta.ctime_nsec(),
            size: meta.len(),
            inode: meta.ino(),
            dev: meta.dev(),
        }
    }
}

/// `UNIX_EPOCH` plus (possibly negative) seconds and non-negative nanos.
fn unix_time(secs: i64, nanos: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH
            + Duration::new(
                secs.cast_unsigned(),
                u32::try_from(nanos.clamp(0, i64::from(u32::MAX))).expect("clamped to u32 range"),
            )
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    }
}

/// One lock shard: a reader-friendly `RwLock` over the token map; digests
/// are served from the read lock on the hot path.
#[derive(Debug)]
struct Shard {
    entries: RwLock<HashMap<PathToken, Entry>>,
}

impl Shard {
    fn empty() -> Self {
        Shard {
            entries: RwLock::new(HashMap::new()),
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<PathToken, Entry>> {
        self.entries.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<PathToken, Entry>> {
        self.entries.write().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The load outcome of [`StatCache::load`]: the (possibly empty) cache plus
/// the diagnostics collected while reading a damaged file. A damaged file
/// never fails the load — the cache is a heuristic, never authoritative
/// (HM-04 A3: "yields an empty cache plus a diagnostic, never an error").
#[derive(Debug)]
pub struct CacheLoad {
    /// The loaded cache (empty when the file was damaged or missing).
    pub cache: StatCache,
    /// Diagnostics for a corrupt or version-mismatched file (empty for a
    /// clean load and for the normal first run with no file).
    pub diagnostics: Vec<Diagnostic>,
}

/// Maps `PathToken`s to BLAKE3 digests, skipping a re-hash exactly when the
/// `(mtime, ctime, size, inode, dev)` tuple is unchanged and the entry is
/// settled (outside the racy window). The stat tuple is a cache heuristic
/// only — it never enters an `ActionKey`; the [`Digest`] is the content
/// identity that keys are built from.
///
/// The cache is `Send + Sync` (sharded locks, HM-04 A2) and persistent:
/// [`StatCache::save`] writes a versioned checksum-framed file with
/// [`write_atomic`]; [`StatCache::load`] reads it back, degrading to an
/// empty cache plus a diagnostic instead of an error.
#[derive(Debug)]
pub struct StatCache {
    shards: Vec<Shard>,
    policy: HashPolicy,
    rehashes: AtomicUsize,
}

impl StatCache {
    /// Creates an empty cache with the default [`HashPolicy`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_policy(HashPolicy::default())
    }

    /// Creates an empty cache under an explicit policy.
    #[must_use]
    pub fn with_policy(policy: HashPolicy) -> Self {
        StatCache {
            shards: (0..SHARDS).map(|_| Shard::empty()).collect(),
            policy,
            rehashes: AtomicUsize::new(0),
        }
    }

    /// The BLAKE3 [`Digest`] of the file `root`/`token`, hashed through the
    /// cache. Single-flight per shard: N threads racing on one token cause
    /// exactly one hash (HM-04 A2).
    ///
    /// # Errors
    ///
    /// [`crate::error::FsError::Stat`] (`HBR-0004`) when the file's metadata
    /// is unavailable; [`crate::error::FsError::Hash`] (`HBR-0005`) when the
    /// file cannot be read for hashing.
    pub fn digest(&self, root: &Path, token: &PathToken) -> FsResult<Digest> {
        let path = root.join(token.as_path());
        let meta = std::fs::metadata(&path).map_err(|e| io_stat(&path, e))?;
        let current = CurrentStat::of(&meta);
        let window = self.policy.racy_window;

        let shard = &self.shards[shard_of(token)];
        if let Some(hit) = shard
            .read()
            .get(token)
            .filter(|entry| entry.matches(&current) && entry.is_settled(window))
        {
            return Ok(hit.digest);
        }

        // Slow path: single-flight on the write lock; re-check before
        // hashing so racing threads observe the winner's entry.
        let mut entries = shard.write();
        if let Some(hit) = entries
            .get(token)
            .filter(|entry| entry.matches(&current) && entry.is_settled(window))
        {
            return Ok(hit.digest);
        }
        let digest = hash_file(&path, &self.policy)?;
        entries.insert(
            token.clone(),
            Entry::from_meta(&meta, digest, SystemTime::now()),
        );
        self.rehashes.fetch_add(1, Ordering::Relaxed);
        Ok(digest)
    }

    /// Writes the cache to `path`: sorted entries in a versioned
    /// checksum-framed file, atomically (temp + rename).
    ///
    /// # Errors
    ///
    /// [`FsError::AtomicWrite`] (`HBR-0006`) when the write fails.
    ///
    /// # Panics
    ///
    /// Panics when a path token exceeds 64 KiB — impossible for real paths
    /// (Linux `PATH_MAX` is 4 KiB; macOS caps components at 255 bytes) — or
    /// when the cache outgrows `u64` entries.
    pub fn save(&self, path: &Path) -> FsResult<()> {
        // Collect owned (token, entry) pairs: guards must not outlive their
        // shard iteration, and Entry is Copy.
        let mut entries: Vec<(PathToken, Entry)> = Vec::new();
        for shard in &self.shards {
            let guard = shard.read();
            for (token, entry) in guard.iter() {
                entries.push((token.clone(), *entry));
            }
        }
        entries.sort_by(|left, right| left.0.cmp(&right.0));

        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(
            &u64::try_from(entries.len())
                .expect("entry count fits u64")
                .to_le_bytes(),
        );
        for (token, entry) in &entries {
            entry.encode(token.as_str(), &mut out);
        }
        let checksum = blake3::hash(&out);
        out.extend_from_slice(checksum.as_bytes());
        write_atomic(path, &out)
    }

    /// Loads a cache from `path`. Missing file: empty cache, no diagnostics
    /// (the normal first run). Corrupt or version-mismatched file: empty
    /// cache plus a diagnostic — never a panic, never an error, never a
    /// wrong digest (HM-04 A3). Uses the default [`HashPolicy`].
    #[must_use]
    pub fn load(path: &Path) -> CacheLoad {
        Self::load_with(path, HashPolicy::default())
    }

    /// Loads a cache from `path` under an explicit [`HashPolicy`]; see
    /// [`StatCache::load`] for the degradation contract.
    #[must_use]
    pub fn load_with(path: &Path, policy: HashPolicy) -> CacheLoad {
        match std::fs::read(path) {
            Ok(raw) => Self::decode_load(path, &raw, policy),
            Err(error) if error.kind() == io::ErrorKind::NotFound => CacheLoad {
                cache: StatCache::with_policy(policy),
                diagnostics: Vec::new(),
            },
            Err(error) => CacheLoad {
                cache: StatCache::with_policy(policy),
                diagnostics: vec![cache_corrupt(path, format!("read failed: {error}"))],
            },
        }
    }

    /// Decodes the frame: magic, version, count, sorted records, checksum.
    fn decode_load(path: &Path, raw: &[u8], policy: HashPolicy) -> CacheLoad {
        let corrupt = |detail: &str| CacheLoad {
            cache: StatCache::with_policy(policy),
            diagnostics: vec![cache_corrupt(path, detail.to_owned())],
        };
        let min_len = MAGIC.len() + 4 + 8 + 32;
        if raw.len() < min_len {
            return corrupt("shorter than an empty frame");
        }
        if &raw[..MAGIC.len()] != MAGIC {
            return corrupt("bad magic");
        }
        let mut cursor = FrameCursor {
            raw,
            pos: MAGIC.len(),
        };
        let version = cursor.u32().expect("bounds checked above");
        if version != FORMAT_VERSION {
            return CacheLoad {
                cache: StatCache::with_policy(policy),
                diagnostics: vec![cache_version(
                    path,
                    format!("found {version}, expected {FORMAT_VERSION}"),
                )],
            };
        }
        let count = cursor.u64().expect("bounds checked above");

        let payload_end = raw.len() - 32;
        let checksum = blake3::Hash::from_bytes(raw[payload_end..].try_into().expect("in bounds"));
        if blake3::hash(&raw[..payload_end]) != checksum {
            return corrupt("checksum mismatch");
        }

        let cache = StatCache::with_policy(policy);
        let mut decoded = 0u64;
        while decoded < count {
            let Some((token, entry)) = Entry::decode(&mut cursor) else {
                return corrupt("record out of bounds");
            };
            let shard = &cache.shards[shard_of(&token)];
            shard.write().insert(token, entry);
            decoded += 1;
        }
        if cursor.pos != payload_end {
            return corrupt("trailing bytes after the last record");
        }
        CacheLoad {
            cache,
            diagnostics: Vec::new(),
        }
    }

    /// How many times the cache actually re-hashed a file (observability).
    #[must_use]
    pub fn rehashes(&self) -> usize {
        self.rehashes.load(Ordering::Relaxed)
    }

    /// The number of cached tokens.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shards.iter().map(|shard| shard.read().len()).sum()
    }

    /// `true` when nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for StatCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Shards by token hash (`% 64`).
fn shard_of(token: &PathToken) -> usize {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    token.hash(&mut hasher);
    let index = hasher.finish() % (SHARDS as u64);
    usize::try_from(index).expect("shard index fits usize")
}

fn cache_corrupt(path: &Path, detail: String) -> Diagnostic {
    FsError::CacheCorrupt {
        path: PathBuf::from(path),
        detail,
    }
    .diagnostic()
}

fn cache_version(path: &Path, detail: String) -> Diagnostic {
    FsError::CacheVersion {
        path: PathBuf::from(path),
        detail,
    }
    .diagnostic()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_hex_is_stable_64_chars() {
        let dir = std::env::temp_dir().join(format!("hbr-fs-unit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("u.bin"), b"unit").expect("file");
        let token = PathToken::new("u.bin").expect("valid token");
        let cache = StatCache::new();
        let digest = cache.digest(&dir, &token).expect("digest");
        assert_eq!(digest.to_hex().len(), 64);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
