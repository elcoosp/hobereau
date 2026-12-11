//! HM-58 A3: the lowered-model cache. Keyed by the digests of exactly the
//! project files and settings the lowered artifact depends on, so a
//! no-change rebuild skips re-parsing `Package.swift` / `project.pbxproj`
//! and re-lowering under unchanged settings. A file NOT in the key never
//! busts the cache; a file IN the key, or a settings change, always does.
//!
//! The cache is generic over the cached artifact `V` (the parsed model, a
//! lowered manifest, a graph — whatever the caller lowers from the project
//! files). The key is [`ProjectDigests`] (repo-relative path → hex digest,
//! sorted) plus a settings digest string; both are compared by equality, so
//! the invalidation set is exactly the key's files plus the settings, no
//! more. The single-entry design matches hobereau's one-project-per-repo
//! shape (the daemon's warm state is per-repo too); a multi-project cache
//! would key by the project root, which is the same identity the
//! [`ProjectDigests`] already carries implicitly through its file set.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_fs::{Digest, FsResult, PathToken, StatCache};

/// The project file digests a lowered artifact depends on — the cache key
/// (HM-58 A3). Repo-relative path → hex content digest, sorted by path.
/// Built from the real [`StatCache`] over the tracked project files, so the
/// key pins the bytes the artifact was lowered from: a changed file changes
/// its digest and busts the cache; a file not in the key is invisible to
/// it and never busts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectDigests(BTreeMap<String, String>);

impl ProjectDigests {
    /// A key from explicit `(path, hex_digest)` pairs (sorted, deduped by
    /// path). The digests are opaque hex strings the caller already holds
    /// (from a [`StatCache`] or a fixture); the key never re-hashes them.
    #[must_use]
    pub fn from_pairs<I, S>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (S, S)>,
        S: Into<String>,
    {
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        for (path, digest) in pairs {
            map.insert(path.into(), digest.into());
        }
        Self(map)
    }

    /// Builds the key by stat-ing `files` under `root` through the real
    /// [`StatCache`] (HM-58's "parallel stat pass" over the project files).
    /// A missing file is skipped (a repo may be a `SwiftPM` package, an
    /// `Xcode` project or both); the caller decides whether an empty key is
    /// a miss.
    ///
    /// # Errors
    ///
    /// Propagates [`hbr_fs::FsError`] when a present file cannot be statted
    /// or hashed (the caller treats this as "cannot build a key" — never a
    /// stale cache hit).
    pub fn of(stat_cache: &StatCache, root: &Path, files: &[&str]) -> FsResult<Self> {
        let mut map = BTreeMap::new();
        for relative in files {
            let path = root.join(relative);
            if !path.exists() {
                continue;
            }
            let token = PathToken::new(relative)?;
            let digest = stat_cache.digest(root, &token)?;
            map.insert((*relative).to_owned(), digest.to_hex());
        }
        Ok(Self(map))
    }

    /// The repo-relative path → hex digest map, sorted by path.
    #[must_use]
    pub fn files(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    /// Whether the key is empty (no project files statted).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The number of project files in the key.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// A single digest over the whole key (the path+digest pairs, sorted).
    /// Convenience for callers that want one fingerprint input instead of
    /// the map; the cache itself compares the full key by equality, so this
    /// is never a collision risk (a different key digests differently).
    #[must_use]
    pub fn digest_of(&self) -> Digest {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"hm58-project-digests-v1\n");
        for (path, digest) in &self.0 {
            bytes.extend_from_slice(path.as_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(digest.as_bytes());
            bytes.push(b'\n');
        }
        Digest::of_bytes(&bytes)
    }
}

/// The lowered-model cache consult verdict: [`CacheVerdict::Hit`] when the
/// key and settings match the cached entry (skip re-parse and re-lower), or
/// [`CacheVerdict::Miss`] when they drifted (the caller re-lowers and
/// re-inserts).
#[derive(Debug)]
pub enum CacheVerdict<'a, V> {
    /// The key and settings match: borrow the cached artifact (no re-parse).
    Hit(&'a V),
    /// The key or settings drifted, or the cache is empty: re-lower and
    /// re-insert.
    Miss,
}

/// The lowered-model cache (HM-58 A3). A single-entry cache keyed by
/// [`ProjectDigests`] and a settings digest string. Invalidated by exactly
/// the project files and settings it depends on — a file or setting not in
/// the key never busts it, and a change in any keyed file or the settings
/// always does.
///
/// Generic over the cached artifact `V`. The cache is `Clone`-agnostic: it
/// owns its single entry and hands out borrows on a hit.
pub struct LoweredModelCache<V> {
    entry: Option<Entry<V>>,
}

struct Entry<V> {
    key: ProjectDigests,
    settings_digest: String,
    value: V,
}

impl<V> Default for LoweredModelCache<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> LoweredModelCache<V> {
    /// An empty cache (every consult is a miss until the first insert).
    #[must_use]
    pub fn new() -> Self {
        LoweredModelCache { entry: None }
    }

    /// Consults the cache: [`CacheVerdict::Hit`] borrowing the cached
    /// artifact when `key` and `settings_digest` both match the entry, else
    /// [`CacheVerdict::Miss`]. The consult never mutates the cache (a miss
    /// is not an eviction; the caller inserts after re-lowering).
    #[must_use]
    pub fn consult(&self, key: &ProjectDigests, settings_digest: &str) -> CacheVerdict<'_, V> {
        match &self.entry {
            Some(entry) if &entry.key == key && entry.settings_digest == settings_digest => {
                CacheVerdict::Hit(&entry.value)
            }
            _ => CacheVerdict::Miss,
        }
    }

    /// Inserts (or replaces) the cached artifact under `key` and
    /// `settings_digest`. The caller calls this after a miss, once it has
    /// re-lowered the artifact under the new key.
    pub fn insert(&mut self, key: ProjectDigests, settings_digest: String, value: V) {
        self.entry = Some(Entry {
            key,
            settings_digest,
            value,
        });
    }

    /// Evicts the entry (the next consult is a miss). Used when the caller
    /// knows the artifact is stale for a reason the key cannot express
    /// (e.g., a toolchain upgrade that changes lowering semantics).
    pub fn clear(&mut self) {
        self.entry = None;
    }

    /// Whether the cache holds an entry (not whether it would hit — a held
    /// entry with a drifted key still misses).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entry.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ProjectDigests::of` builds the key from the real `StatCache` over
    /// the tracked files; a present file's digest pins its bytes.
    #[test]
    fn project_digests_of_pins_real_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("hobereau.toml"), "name = \"x\"\n").expect("config");
        let cache = StatCache::new();
        let key = ProjectDigests::of(&cache, root, &["hobereau.toml", "Package.swift"])
            .expect("the key builds");
        // `Package.swift` is absent, so the key holds exactly the one file.
        assert_eq!(key.len(), 1);
        assert!(key.files().contains_key("hobereau.toml"));
        let expected = {
            let bytes = std::fs::read(root.join("hobereau.toml")).expect("read");
            Digest::of_bytes(&bytes).to_hex()
        };
        assert_eq!(key.files().get("hobereau.toml"), Some(&expected));
        // The single digest is deterministic.
        assert_eq!(key.digest_of(), key.digest_of());
    }

    /// An empty key (no project files) is empty and digests deterministically.
    #[test]
    fn empty_key_is_empty() {
        let key = ProjectDigests::from_pairs(Vec::<(String, String)>::new());
        assert!(key.is_empty());
        assert_eq!(
            key.digest_of(),
            ProjectDigests::from_pairs(Vec::<(String, String)>::new()).digest_of()
        );
    }
}
