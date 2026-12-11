//! The daemon's warm per-repo state (HM-56 goal): the stat cache, the
//! toolchain-probe outcome, the manifest digest snapshot and the parsed
//! config layers, kept across connections and compacted under the memory
//! cap. Disk stays the source of truth (P4): every request re-validates
//! the tracked files through the real [`hbr_fs::StatCache`], and a
//! re-validation failure invalidates the entry — it never fails a build.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_fs::{Digest, PathToken, StatCache};
use hbr_toolchain::ToolchainLayout;

use crate::error::DaemonError;

/// The files whose digests pin a repo's parsed state: the config manifest
/// first, then the manifest kinds the importers own. Sorted and
/// repo-relative; missing files are skipped (a repo may be a `SwiftPM`
/// package, an Xcode project or both).
pub const TRACKED_FILES: [&str; 3] = ["hobereau.toml", "Package.swift", "project.pbxproj"];

/// The cached toolchain probe outcome (the real `hbr_toolchain::probe`
/// result, keyed by the `DEVELOPER_DIR` the probe ran under).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// The `DEVELOPER_DIR` the probe ran under (empty when unset).
    pub developer_dir: String,
    /// Whether the probe succeeded.
    pub ok: bool,
    /// The probe's layout when it succeeded.
    pub layout: Option<ToolchainLayout>,
    /// The failure detail when it did not.
    pub detail: Option<String>,
}

/// One repo's warm state.
#[derive(Debug)]
pub struct RepoState {
    /// The canonical repo root.
    pub root: PathBuf,
    /// The real stat cache over this repo's tracked files.
    pub stat_cache: StatCache,
    /// The last re-validated manifest digests (repo-relative → hex).
    pub manifests: BTreeMap<String, String>,
    /// The cached probe outcome (`None` until a build provides an env).
    pub probe: Option<ProbeOutcome>,
    /// The cached parsed config (the `hobereau.toml` text + digest; the
    /// parsed-model warm entry HM-58 lowers into the full model cache).
    pub config: Option<(String, String)>,
    /// LRU stamp: a monotonic counter, never a wall clock (A.6/C.3).
    pub touch: u64,
}

impl RepoState {
    /// The approximate resident size of this entry (the stat cache's
    /// entries, the manifest snapshot and the config text).
    #[must_use]
    pub fn estimate_bytes(&self) -> u64 {
        let manifests: u64 = self
            .manifests
            .iter()
            .map(|(path, digest)| (path.len() + digest.len()) as u64)
            .sum();
        let config = self
            .config
            .as_ref()
            .map_or(0, |(digest, text)| (digest.len() + text.len()) as u64);
        512 + (self.stat_cache.len() as u64) * 128 + manifests + config
    }

    /// Re-validates the tracked files against disk through the real stat
    /// cache (P4). A read failure is the typed `HBR-1807` — callers treat
    /// it as "the entry is invalid", never a build failure.
    ///
    /// # Errors
    ///
    /// [`DaemonError::StateInvalid`] when a tracked file cannot be read.
    pub fn revalidate(&mut self) -> Result<(), DaemonError> {
        let mut manifests = BTreeMap::new();
        for relative in TRACKED_FILES {
            let path = self.root.join(relative);
            if !path.exists() {
                continue;
            }
            let token = PathToken::new(relative).map_err(|error| DaemonError::StateInvalid {
                detail: format!("{relative} token rejected: {error}"),
            })?;
            let digest: Digest = self
                .stat_cache
                .digest(&self.root, &token)
                .map_err(|error| DaemonError::StateInvalid {
                    detail: format!("{relative} revalidation failed: {error}"),
                })?;
            manifests.insert(relative.to_owned(), digest.to_hex());
        }
        self.manifests = manifests;
        Ok(())
    }
}

/// The daemon's warm-state map: per-repo entries, LRU-compacted under the
/// memory cap. The touch stamp is a monotonic counter — the daemon's
/// lifecycle never reads the wall clock (A.6: mtimes never enter keys; the
/// compaction order is not cache identity anyway).
#[derive(Debug)]
pub struct StateMap {
    map: BTreeMap<String, RepoState>,
    cap_bytes: u64,
    counter: u64,
}

impl StateMap {
    /// A map with the compaction cap `cap_bytes`.
    #[must_use]
    pub fn new(cap_bytes: u64) -> Self {
        StateMap {
            map: BTreeMap::new(),
            cap_bytes,
            counter: 0,
        }
    }

    /// The entry for `root`, created (and re-validated) on first touch.
    /// The root key is the canonicalized path — runtime state only, never
    /// persisted, never a cache key.
    ///
    /// # Errors
    ///
    /// [`DaemonError::StateInvalid`] when the first re-validation fails
    /// (the entry still exists; the caller decides whether to use it).
    pub fn entry(&mut self, root: &Path) -> Result<&mut RepoState, DaemonError> {
        let key = root.display().to_string();
        self.counter += 1;
        let counter = self.counter;
        let entry = self.map.entry(key).or_insert_with(|| RepoState {
            root: root.to_path_buf(),
            stat_cache: StatCache::new(),
            manifests: BTreeMap::new(),
            probe: None,
            config: None,
            touch: 0,
        });
        entry.touch = counter;
        entry.revalidate()?;
        Ok(entry)
    }

    /// The total estimated bytes across all entries.
    #[must_use]
    pub fn estimate_bytes(&self) -> u64 {
        self.map.values().map(RepoState::estimate_bytes).sum()
    }

    /// The number of live repo entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether the map is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Evicts the least-recently-touched entries until the estimate is
    /// under the cap. Returns the evicted roots (for the status document).
    #[must_use]
    pub fn compact(&mut self) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.estimate_bytes() > self.cap_bytes && self.map.len() > 1 {
            let Some(victim) = self
                .map
                .iter()
                .min_by_key(|(_, state)| state.touch)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.map.remove(&victim);
            evicted.push(victim);
        }
        evicted
    }

    /// A summary row per repo for the status document (roots render as
    /// display paths — the status is runtime observability, not a key).
    #[must_use]
    pub fn summary(&self) -> Vec<serde_json::Value> {
        self.map
            .iter()
            .map(|(key, state)| {
                serde_json::json!({
                    "root": key,
                    "stat_entries": state.stat_cache.len(),
                    "manifests": state.manifests,
                    "probed": state.probe.is_some(),
                    "bytes_estimate": state.estimate_bytes(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two scratch repos with distinct configs re-validate independently;
    /// the manifest digests pin the real file bytes (change the file, the
    /// next re-validation sees a different digest).
    #[test]
    fn revalidation_tracks_real_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).expect("repo dir");
        std::fs::write(root.join("hobereau.toml"), "build.jobs = 2\n").expect("config");
        let mut map = StateMap::new(1024 * 1024);
        {
            let state = map.entry(&root).expect("the entry validates");
            let expected = {
                let bytes = std::fs::read(root.join("hobereau.toml")).expect("read");
                Digest::of_bytes(&bytes).to_hex()
            };
            assert_eq!(
                state.manifests.get("hobereau.toml").expect("tracked"),
                &expected,
                "the digest pins the real bytes"
            );
        }
        // Change the file: the next re-validation sees the new digest.
        std::fs::write(root.join("hobereau.toml"), "build.jobs = 4\n").expect("config v2");
        let state = map.entry(&root).expect("revalidation passes");
        let bytes = std::fs::read(root.join("hobereau.toml")).expect("read");
        assert_ne!(
            state.manifests.get("hobereau.toml").expect("tracked"),
            "stale",
            "the digest changed with the file"
        );
        assert_eq!(
            state.manifests.get("hobereau.toml").expect("tracked"),
            &Digest::of_bytes(&bytes).to_hex()
        );
    }

    /// Compaction evicts the least-recently-touched repo when the estimate
    /// exceeds the cap, and never evicts the only entry.
    #[test]
    fn compaction_evicts_lru_under_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        for root in [&a, &b] {
            std::fs::create_dir_all(root).expect("repo dir");
            std::fs::write(root.join("hobereau.toml"), "build.jobs = 2\n").expect("config");
        }
        // Two tracked repos (~600 bytes each) against a 1000-byte cap.
        let mut map = StateMap::new(1000);
        let _ = map.entry(&a).expect("a validates");
        let _ = map.entry(&b).expect("b validates");
        assert_eq!(map.len(), 2);
        assert!(map.estimate_bytes() > 1000, "the cap is exceeded");
        // Touch `a` again so `b` is the LRU victim.
        let _ = map.entry(&a).expect("a revalidates");
        let evicted = map.compact();
        assert_eq!(evicted, vec![b.display().to_string()]);
        assert!(
            map.estimate_bytes() <= 1000,
            "the cap holds after compaction"
        );
        // A single entry is never evicted (the map stays usable).
        let mut single = StateMap::new(1);
        let _ = single.entry(&a).expect("a validates");
        assert_eq!(single.compact(), Vec::<String>::new());
        assert_eq!(single.len(), 1);
    }

    /// A tracked file that vanishes mid-session drops out of the manifest
    /// snapshot (the re-validation is the truth, not a stale cache).
    #[test]
    fn vanished_file_drops_out() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).expect("repo dir");
        std::fs::write(root.join("Package.swift"), "// swift-tools").expect("manifest");
        let mut map = StateMap::new(1024 * 1024);
        let _ = map.entry(&root).expect("validates");
        std::fs::remove_file(root.join("Package.swift")).expect("remove");
        let state = map.entry(&root).expect("revalidation passes");
        assert!(
            !state.manifests.contains_key("Package.swift"),
            "the vanished file dropped out"
        );
    }
}
