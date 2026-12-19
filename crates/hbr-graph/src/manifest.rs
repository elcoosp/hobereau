//! The discovered-input manifest store (HM-14, ADR-0003): the **second
//! level** of the two-key lookup. A pre-key over declared inputs maps to a
//! bounded LRU list of [`DiscoveredManifest`]s; each manifest records the
//! depfile-discovered inputs and their digests at record time. The next
//! build verifies a manifest entry-by-entry (repo files re-hashed through
//! the stat cache, `@sdk/`/`@toolchain/` entries against the current
//! fingerprints unless paranoid) before its result key is consulted in the
//! CAS — the ccache manifest-mode precedent named by HM-14.
//!
//! Manifests are observational cache entries: a missing or corrupt file is
//! an empty list, never an error (the HM-10 A1 convention). The schema is
//! versioned; readers drop versions they do not know and tolerate nothing
//! outside the versioned shape (append-only contract).

use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use hbr_cas::ActionKey;
use hbr_fs::{Digest, PathToken, write_atomic};

use crate::error::{GraphError, GraphResult};

/// The manifest-list schema version (append-only: fields are added, never
/// renumbered; a version bump is a new reader contract).
pub const DISCOVERED_MANIFEST_SCHEMA_VERSION: u32 = 1;

/// The default per-key LRU bound (ccache keeps a bounded manifest list per
/// manifest key too; sixteen covers a long incremental history without
/// unbounded growth).
pub const DEFAULT_MANIFEST_BOUND: usize = 16;

/// One verified discovered input: its hermetic token (`@repo/`, `@sdk/` or
/// `@toolchain/`) and the digest it was keyed by at record time — a content
/// digest for repo files (and for paranoid SDK/toolchain files), the
/// domain-separated fingerprint digest otherwise (HM-14 A2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestInput {
    /// The dependency's hermetic token.
    pub token: PathToken,
    /// The digest the input is keyed by.
    pub digest: Digest,
}

/// The wire form of one manifest input: the token as its canonical
/// rendering (the token type is not serde-shaped).
#[derive(Serialize, Deserialize)]
struct ManifestInputDto {
    token: String,
    digest: Digest,
}

#[derive(Serialize, Deserialize)]
struct ManifestDto {
    inputs: Vec<ManifestInputDto>,
    result_key: String,
}

#[derive(Serialize, Deserialize)]
struct ManifestFileDto {
    schema_version: u32,
    manifests: Vec<ManifestDto>,
}

/// One discovered-input manifest: the sorted inputs a run discovered via
/// its depfile, plus the concrete key those inputs produced (observational:
/// verification recomputes the key from the current preimage and the
/// verified inputs, and a mismatch is treated as a poisoned manifest and
/// skipped — the "lying tools" defense of HM-14's risk table).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoveredManifest {
    /// The schema version this manifest was written under.
    pub schema_version: u32,
    /// The discovered inputs, sorted by token.
    pub inputs: Vec<ManifestInput>,
    /// The concrete key the outputs were stored under when the manifest was
    /// recorded (`hbr:v1:<domain>:<blake3-hex>`).
    pub result_key: String,
}

impl DiscoveredManifest {
    /// An empty manifest under the current schema version.
    #[must_use]
    pub fn new() -> Self {
        DiscoveredManifest {
            schema_version: DISCOVERED_MANIFEST_SCHEMA_VERSION,
            inputs: Vec::new(),
            result_key: String::new(),
        }
    }

    /// Inserts one input, keeping the list sorted by token (a repeated
    /// token replaces its digest deterministically).
    ///
    /// # Errors
    ///
    /// [`GraphError::ManifestIo`] when the manifest already carries a
    /// schema version other than the reader's (a mixed-version list is a
    /// producer bug, never silently merged).
    pub fn push(&mut self, token: PathToken, digest: Digest) -> GraphResult<()> {
        if self.schema_version != DISCOVERED_MANIFEST_SCHEMA_VERSION {
            return Err(GraphError::ManifestIo {
                detail: format!(
                    "manifest schema version {} (this writer knows \
                     {DISCOVERED_MANIFEST_SCHEMA_VERSION})",
                    self.schema_version
                ),
            });
        }
        match self
            .inputs
            .binary_search_by(|probe| probe.token.cmp(&token))
        {
            Ok(index) => self.inputs[index] = ManifestInput { token, digest },
            Err(index) => self.inputs.insert(index, ManifestInput { token, digest }),
        }
        Ok(())
    }

    /// The discovered inputs, sorted by token.
    #[must_use]
    pub fn inputs(&self) -> &[ManifestInput] {
        &self.inputs
    }

    /// The concrete key the outputs were stored under.
    #[must_use]
    pub fn result_key(&self) -> &str {
        &self.result_key
    }

    fn to_dto(&self) -> ManifestDto {
        ManifestDto {
            inputs: self
                .inputs
                .iter()
                .map(|input| ManifestInputDto {
                    token: input.token.to_string(),
                    digest: input.digest,
                })
                .collect(),
            result_key: self.result_key.clone(),
        }
    }

    fn from_dto(dto: ManifestDto) -> Self {
        let inputs = dto
            .inputs
            .into_iter()
            .filter_map(|entry| {
                PathToken::from_str(&entry.token)
                    .ok()
                    .map(|token| ManifestInput {
                        token,
                        digest: entry.digest,
                    })
            })
            .collect();
        DiscoveredManifest {
            schema_version: DISCOVERED_MANIFEST_SCHEMA_VERSION,
            inputs,
            result_key: dto.result_key,
        }
    }
}

/// The bounded LRU manifest store rooted at `<cache>/manifests/v1`: one
/// JSON list per pre-key, most-recent-first, evicting the oldest beyond the
/// bound (HM-14 scope: "Manifest storage bounded per key with LRU").
#[derive(Debug)]
pub struct ManifestStore {
    root: PathBuf,
    bound: usize,
}

impl ManifestStore {
    /// Opens (and creates) the store under `<cache>/manifests/v1` with the
    /// default bound.
    ///
    /// # Errors
    ///
    /// [`GraphError::ManifestIo`] (`HBR-0210`) when the layout cannot be
    /// created.
    pub fn open(cache_dir: &Path) -> GraphResult<Self> {
        Self::with_bound(cache_dir, DEFAULT_MANIFEST_BOUND)
    }

    /// Opens the store with an explicit per-key bound (at least one).
    ///
    /// # Errors
    ///
    /// [`GraphError::ManifestIo`] (`HBR-0210`) when the layout cannot be
    /// created.
    pub fn with_bound(cache_dir: &Path, bound: usize) -> GraphResult<Self> {
        let root = cache_dir.join("manifests").join("v1");
        std::fs::create_dir_all(&root)
            .map_err(|error| manifest_io(&root, "cannot create", &error))?;
        Ok(ManifestStore {
            root,
            bound: bound.max(1),
        })
    }

    /// The store root (`<cache>/manifests/v1`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn list_path(&self, prekey: &ActionKey) -> PathBuf {
        let hex = prekey.digest_hex();
        self.root.join(&hex[0..2]).join(hex)
    }

    /// The manifests stored under `prekey`, most-recent-first. A missing or
    /// corrupt file, or an unknown schema version, is an empty list — the
    /// store is observational and never fails a lookup.
    #[must_use]
    pub fn get(&self, prekey: &ActionKey) -> Vec<DiscoveredManifest> {
        let path = self.list_path(prekey);
        let Ok(bytes) = std::fs::read(&path) else {
            return Vec::new();
        };
        let Ok(file) = serde_json::from_slice::<ManifestFileDto>(&bytes) else {
            return Vec::new();
        };
        if file.schema_version != DISCOVERED_MANIFEST_SCHEMA_VERSION {
            return Vec::new();
        }
        file.manifests
            .into_iter()
            .map(DiscoveredManifest::from_dto)
            .collect()
    }

    /// Records `manifest` under `prekey` as the most recent entry, dedupes
    /// an existing entry with the same result key, and evicts the oldest
    /// beyond the bound (atomic temp+rename write).
    ///
    /// # Errors
    ///
    /// [`GraphError::ManifestIo`] (`HBR-0210`) when the read or write
    /// fails. A pre-existing corrupt or unknown-version file is replaced by
    /// the new list (observational cache: the fresh manifest is the truth).
    pub fn put(&self, prekey: &ActionKey, manifest: &DiscoveredManifest) -> GraphResult<()> {
        let path = self.list_path(prekey);
        let mut list = read_list(&path);
        list.manifests
            .retain(|dto| dto.result_key != manifest.result_key);
        list.manifests.insert(0, manifest.to_dto());
        list.manifests.truncate(self.bound);
        write_list(&path, &list)
    }

    /// Moves the manifest whose result key is `result_key` to the front of
    /// `prekey`'s LRU list (a verified hit stays hot). Returns whether a
    /// matching manifest was found.
    ///
    /// # Errors
    ///
    /// [`GraphError::ManifestIo`] (`HBR-0210`) when the write fails.
    pub fn touch(&self, prekey: &ActionKey, result_key: &str) -> GraphResult<bool> {
        let path = self.list_path(prekey);
        let mut list = read_list(&path);
        let Some(position) = list
            .manifests
            .iter()
            .position(|dto| dto.result_key == result_key)
        else {
            return Ok(false);
        };
        if position == 0 {
            return Ok(true);
        }
        let dto = list.manifests.remove(position);
        list.manifests.insert(0, dto);
        write_list(&path, &list)?;
        Ok(true)
    }
}

/// Reads `path` as a manifest list. A missing or corrupt file, or an
/// unknown schema version, is an empty list — the store is observational
/// and never fails a lookup.
fn read_list(path: &Path) -> ManifestFileDto {
    let corrupt = || ManifestFileDto {
        schema_version: DISCOVERED_MANIFEST_SCHEMA_VERSION,
        manifests: Vec::new(),
    };
    let Ok(bytes) = std::fs::read(path) else {
        return corrupt();
    };
    match serde_json::from_slice::<ManifestFileDto>(&bytes) {
        Ok(file) if file.schema_version == DISCOVERED_MANIFEST_SCHEMA_VERSION => file,
        _ => corrupt(),
    }
}

/// Writes the manifest list atomically (temp + rename).
///
/// # Errors
///
/// [`GraphError::ManifestIo`] (`HBR-0210`) when the write fails.
fn write_list(path: &Path, list: &ManifestFileDto) -> GraphResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| manifest_io(parent, "cannot create", &error))?;
    }
    let bytes = serde_json::to_vec_pretty(list)
        .expect("a manifest list of strings and hex digests cannot fail to serialize");
    write_atomic(path, &bytes).map_err(|error| GraphError::ManifestIo {
        detail: format!("cannot write {}: {error}", path.display()),
    })
}

/// Maps a manifest IO failure into its registered diagnostic error.
fn manifest_io(path: &Path, operation: &str, error: &std::io::Error) -> GraphError {
    GraphError::ManifestIo {
        detail: format!("{operation} {}: {error}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hbr-graph-manifest-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn prekey(seed: &[u8]) -> ActionKey {
        use hbr_cas::{Domain, KeyBuilder};
        KeyBuilder::new(Domain::Clang)
            .input(
                PathToken::new("src/a.c").expect("token"),
                Digest::of_bytes(seed),
            )
            .build()
            .key()
    }

    fn manifest(result_key: &str, token: &str) -> DiscoveredManifest {
        let mut manifest = DiscoveredManifest::new();
        manifest.result_key = result_key.to_owned();
        manifest
            .push(
                PathToken::from_str(token).expect("token"),
                Digest::of_bytes(token.as_bytes()),
            )
            .expect("push");
        manifest
    }

    #[test]
    fn push_keeps_inputs_sorted_and_replaces_at_equal_tokens() {
        let mut manifest = DiscoveredManifest::new();
        manifest
            .push(
                PathToken::new("src/b.h").expect("token"),
                Digest::of_bytes(b"b"),
            )
            .expect("push");
        manifest
            .push(
                PathToken::new("src/a.h").expect("token"),
                Digest::of_bytes(b"a"),
            )
            .expect("push");
        manifest
            .push(
                PathToken::new("src/a.h").expect("token"),
                Digest::of_bytes(b"a2"),
            )
            .expect("push");
        let tokens: Vec<String> = manifest
            .inputs()
            .iter()
            .map(|input| input.token.to_string())
            .collect();
        assert_eq!(
            tokens,
            ["@repo/src/a.h", "@repo/src/b.h"],
            "inputs stay sorted by token"
        );
        assert_eq!(manifest.inputs()[0].digest, Digest::of_bytes(b"a2"));
    }

    #[test]
    fn round_trips_through_the_wire_form() {
        let mut manifest = manifest("hbr:v1:clang:abc", "@repo/src/a.c");
        manifest
            .push(
                PathToken::sdk("usr/include/assert.h").expect("token"),
                Digest::of_bytes(b"sdk"),
            )
            .expect("push");
        let dto = manifest.to_dto();
        let back = DiscoveredManifest::from_dto(dto);
        assert_eq!(manifest, back, "the wire form round-trips exactly");
    }

    #[test]
    fn missing_and_corrupt_files_are_empty_lists() {
        let dir = temp_dir("corrupt");
        let store = ManifestStore::open(&dir).expect("opens");
        assert!(
            store.get(&prekey(b"nobody-wrote-this")).is_empty(),
            "a missing key is an empty list, never an error"
        );
        let hex = prekey(b"corrupt-test");
        let corrupt_path = store
            .root()
            .join(&hex.digest_hex()[0..2])
            .join(hex.digest_hex());
        std::fs::create_dir_all(corrupt_path.parent().expect("parent")).expect("dir");
        std::fs::write(&corrupt_path, b"{\"schema_version\": 1, \"manifests\": [")
            .expect("truncated file");
        assert!(
            store.get(&hex).is_empty(),
            "a corrupt file is an empty list (observational cache)"
        );
    }

    #[test]
    fn unknown_schema_versions_are_dropped() {
        let dir = temp_dir("version");
        let store = ManifestStore::open(&dir).expect("opens");
        let key = prekey(b"version-test");
        let path = store
            .root()
            .join(&key.digest_hex()[0..2])
            .join(key.digest_hex());
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(
            &path,
            b"{\"schema_version\": 99, \"manifests\": [{\"inputs\": [], \"result_key\": \"x\"}]}",
        )
        .expect("future file");
        assert!(
            store.get(&key).is_empty(),
            "an unknown schema version is dropped by the reader"
        );
    }
}
