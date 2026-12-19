//! The persisted BLAKE3-to-SHA-256 digest map (ADR-0030 decision 3, HM-97
//! A4): SHA-256 is computed lazily for remote-bound blobs and the pair is
//! recorded so the next push or fetch consults the map instead of
//! re-hashing. The map is advisory — a fetch with no recorded mapping is
//! an honest miss, never a full-CAS re-hash — so the file lives under the
//! cache root's `remote/` sidecar and nothing keys on it.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{RemoteError, RemoteResult};

/// The sidecar directory under the cache root (ADR-0030 decision 3).
pub const MAP_DIR: &str = "remote";

/// The sidecar file name (ADR-0030 decision 3).
pub const MAP_FILE: &str = "digest-map.json";

/// The map schema version; the file is a sidecar, so a schema change
/// re-derives entries instead of migrating them.
const MAP_SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MapRow {
    blake3: String,
    sha256: String,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct MapDoc {
    schema: u32,
    entries: Vec<MapRow>,
}

/// The persisted BLAKE3↔SHA-256 mapping for remote-bound blobs. The
/// `BTreeMap` keeps the persisted file sorted by the BLAKE3 key so the
/// document is byte-stable across rewrites (the sorted-everything rule).
#[derive(Debug)]
pub struct DigestMap {
    entries: BTreeMap<String, MapRow>,
    path: PathBuf,
    dirty: bool,
}

impl DigestMap {
    /// Opens (and lazily creates) the map under
    /// `<cache-root>/remote/digest-map.json`. A missing file is an empty
    /// map; an unreadable or malformed one is the typed `HBR-1904`
    /// refusal (the facade never guesses over a document it cannot read).
    ///
    /// # Errors
    ///
    /// [`RemoteError::DigestMapInvalid`] when the file exists but does
    /// not read as the schema document.
    pub fn open(cache_root: &Path) -> RemoteResult<Self> {
        let path = cache_root.join(MAP_DIR).join(MAP_FILE);
        let mut entries = BTreeMap::new();
        match fs::read(&path) {
            Ok(bytes) => {
                let doc: MapDoc = serde_json::from_slice(&bytes).map_err(|source| {
                    RemoteError::DigestMapInvalid {
                        detail: format!("{}: {source}", path.display()),
                    }
                })?;
                if doc.schema != MAP_SCHEMA {
                    return Err(RemoteError::DigestMapInvalid {
                        detail: format!(
                            "{}: schema {} (expected {MAP_SCHEMA})",
                            path.display(),
                            doc.schema
                        ),
                    });
                }
                for row in doc.entries {
                    entries.insert(row.blake3.clone(), row);
                }
            }
            Err(source) if source.kind() == ErrorKind::NotFound => {}
            Err(source) => {
                return Err(RemoteError::DigestMapInvalid {
                    detail: format!("{}: {source}", path.display()),
                });
            }
        }
        Ok(Self {
            entries,
            path,
            dirty: false,
        })
    }

    /// The SHA-256 hex recorded for `blake3_hex`, when the blob was
    /// already pushed or fetched through a SHA-256 backend.
    #[must_use]
    pub fn lookup_sha256(&self, blake3_hex: &str) -> Option<&str> {
        self.entries.get(blake3_hex).map(|row| row.sha256.as_str())
    }

    /// Records (or confirms) the pair for one remote-bound blob. Recording
    /// an identical pair leaves the map clean; only a genuinely new or
    /// changed row marks it dirty.
    pub fn record(&mut self, blake3_hex: &str, sha256_hex: &str, size: u64) {
        let row = MapRow {
            blake3: blake3_hex.to_owned(),
            sha256: sha256_hex.to_owned(),
            size,
        };
        if self.entries.get(blake3_hex) != Some(&row) {
            self.entries.insert(blake3_hex.to_owned(), row);
            self.dirty = true;
        }
    }

    /// Persists the map atomically (write the sidecar under a `.tmp` name,
    /// then rename over the final path) when it is dirty; a clean map is a
    /// no-op.
    ///
    /// # Errors
    ///
    /// [`RemoteError::StoreFailed`] when the sidecar cannot be written or
    /// the rename fails.
    pub fn persist(&mut self) -> RemoteResult<()> {
        if !self.dirty {
            return Ok(());
        }
        let doc = MapDoc {
            schema: MAP_SCHEMA,
            entries: self.entries.values().cloned().collect(),
        };
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|source| RemoteError::StoreFailed {
            detail: format!("digest map render: {source}"),
        })?;
        let parent = self
            .path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_owned();
        fs::create_dir_all(&parent).map_err(|source| RemoteError::StoreFailed {
            detail: format!("{}: {source}", parent.display()),
        })?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, &bytes).map_err(|source| RemoteError::StoreFailed {
            detail: format!("{}: {source}", tmp.display()),
        })?;
        fs::rename(&tmp, &self.path).map_err(|source| RemoteError::StoreFailed {
            detail: format!("{}: {source}", self.path.display()),
        })?;
        self.dirty = false;
        Ok(())
    }

    /// The number of recorded pairs (observational).
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no pair is recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("scratch dir");
        let path = dir.path().join(label);
        std::fs::create_dir_all(&path).expect("subdir");
        (dir, path)
    }

    /// ADR-0030 decision 3: the mapping is PERSISTED — a fresh reader of
    /// the same cache root finds the pair without re-hashing (the A4
    /// e2e exercises the same contract through the facade).
    #[test]
    fn map_persists_and_reopens() {
        let (_guard, root) = scratch("map-persist");
        let blake = &"aa".repeat(32);
        let sha = &"bb".repeat(32);
        {
            let mut map = DigestMap::open(&root).expect("opens empty");
            assert!(map.is_empty(), "a missing sidecar opens empty");
            map.record(blake, sha, 19);
            map.persist().expect("persists");
            assert!(map.path.exists(), "the sidecar exists after persist");
        }
        let mut map = DigestMap::open(&root).expect("reopens");
        assert_eq!(map.lookup_sha256(blake), Some(sha.as_str()));
        assert_eq!(map.len(), 1);
        // Recording the identical pair keeps the map clean: the next
        // persist writes nothing (no tmp sidecar appears).
        map.record(blake, sha, 19);
        map.persist().expect("no-op persist");
        assert!(
            !root.join(MAP_DIR).join("digest-map.json.tmp").exists(),
            "a clean map writes nothing"
        );
    }

    /// The typed `HBR-1904` refusal: a malformed or foreign-schema map
    /// never reads as an empty map (silence would poison every later
    /// lookup with a rebuilt map while the broken file stays on disk).
    #[test]
    fn unreadable_map_is_a_typed_refusal() {
        let (_guard, root) = scratch("map-broken");
        let dir = root.join(MAP_DIR);
        std::fs::create_dir_all(&dir).expect("sidecar dir");
        std::fs::write(dir.join(MAP_FILE), b"{not json").expect("write broken file");
        let error = DigestMap::open(&root).expect_err("refuses");
        assert!(
            error
                .to_string()
                .contains("the persisted digest mapping does not read"),
            "{error}"
        );
        let (_guard2, root2) = scratch("map-schema");
        let dir2 = root2.join(MAP_DIR);
        std::fs::create_dir_all(&dir2).expect("sidecar dir");
        std::fs::write(dir2.join(MAP_FILE), br#"{"schema": 99, "entries": []}"#)
            .expect("write schema doc");
        assert!(DigestMap::open(&root2).is_err(), "foreign schema refuses");
    }

    /// A missing sidecar is an empty map — the lazy-create contract.
    #[test]
    fn missing_map_is_empty() {
        let (_guard, root) = scratch("map-missing");
        let map = DigestMap::open(&root).expect("opens");
        assert!(map.is_empty(), "a missing sidecar opens empty");
        assert!(map.lookup_sha256("00").is_none());
    }
}
