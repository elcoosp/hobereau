//! The [`StatCache`]: stat-triple-guided BLAKE3 digests
//! (docs/ARCHITECTURE.md §5.1).

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::error::{FsResult, io_hash, io_stat};
use crate::token::PathToken;

/// One cached file identity: the stat triple plus its content digest. The
/// mtime is stored as its two POSIX components (seconds + nanoseconds)
/// because `mtime_nsec()` is only the fractional part.
#[derive(Clone, Copy, Debug)]
struct Entry {
    mtime_secs: i64,
    mtime_nsec: i64,
    size: u64,
    inode: u64,
    digest: blake3::Hash,
}

/// Maps [`PathToken`]s to BLAKE3 digests, skipping a re-hash exactly when
/// the `(mtime, size, inode)` stat triple is unchanged (§5.1). The stat
/// triple is a cache heuristic only — it never enters an `ActionKey`; the
/// digest itself is the content identity that keys are built from.
#[derive(Debug, Default)]
pub struct StatCache {
    entries: BTreeMap<PathToken, Entry>,
    rehashes: usize,
}

impl StatCache {
    /// Creates an empty cache.
    #[must_use]
    pub fn new() -> Self {
        StatCache::default()
    }

    /// The BLAKE3 digest (hex) of the file `root`/`token`, hashed through
    /// the cache.
    ///
    /// # Errors
    ///
    /// [`crate::error::FsError::Stat`] (`HBR-0004`) when the file's metadata is
    /// unavailable; [`crate::error::FsError::Hash`] (`HBR-0005`) when the file cannot be
    /// read for hashing.
    pub fn digest(&mut self, root: &Path, token: &PathToken) -> FsResult<String> {
        let path = root.join(token.as_path());
        let meta = std::fs::metadata(&path).map_err(|e| io_stat(&path, e))?;
        let triple = (meta.mtime(), meta.mtime_nsec(), meta.len(), meta.ino());

        let cached = self.entries.get(token).copied();
        let entry = match cached {
            Some(entry)
                if entry.mtime_secs == triple.0
                    && entry.mtime_nsec == triple.1
                    && entry.size == triple.2
                    && entry.inode == triple.3 =>
            {
                // (mtime, size, inode) unchanged: skip the re-hash (A2).
                entry
            }
            _ => {
                let digest = hash_file(&path)?;
                self.rehashes += 1;
                Entry {
                    mtime_secs: triple.0,
                    mtime_nsec: triple.1,
                    size: triple.2,
                    inode: triple.3,
                    digest,
                }
            }
        };
        self.entries.insert(token.clone(), entry);
        Ok(entry.digest.to_hex().to_string())
    }

    /// How many times the cache actually re-hashed a file (observability
    /// for the A2 tests).
    #[must_use]
    pub const fn rehashes(&self) -> usize {
        self.rehashes
    }

    /// The number of cached tokens.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn hash_file(path: &Path) -> FsResult<blake3::Hash> {
    let mut file = std::fs::File::open(path).map_err(|e| io_hash(path, e))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).map_err(|e| io_hash(path, e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_hex_is_stable_64_chars() {
        let dir = std::env::temp_dir().join(format!("hbr-fs-unit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("u.bin"), b"unit").expect("file");
        let token = PathToken::new("u.bin").expect("valid");
        let mut cache = StatCache::new();
        let hex = cache.digest(&dir, &token).expect("digest");
        assert_eq!(hex.len(), 64);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
