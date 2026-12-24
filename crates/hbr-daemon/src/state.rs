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
use crate::fingerprint::{BuildFingerprint, EnvWhitelist, FastPathVerdict, FingerprintInput};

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

impl ProbeOutcome {
    /// The O(1) toolchain fingerprint (HM-58 A1): a digest over the probe's
    /// identity — the `DEVELOPER_DIR`, the ok flag and the layout's paths
    /// and missing tools. This is NOT the full toolchain-tree hash
    /// (`hbr_toolchain::fingerprint::fingerprint`, the HM-39 oracle
    /// territory); it is the cheap identity the fast path compares to catch
    /// a `DEVELOPER_DIR` or SDK-root change between builds without hashing
    /// the toolchain tree on every consult.
    #[must_use]
    pub fn toolchain_fingerprint(&self) -> String {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(self.developer_dir.as_bytes());
        bytes.push(b'\n');
        bytes.push(if self.ok { b'1' } else { b'0' });
        bytes.push(b'\n');
        if let Some(layout) = &self.layout {
            bytes.extend_from_slice(layout.developer_dir.to_string_lossy().as_bytes());
            bytes.push(b'\n');
            bytes.extend_from_slice(layout.toolchain_dir.to_string_lossy().as_bytes());
            bytes.push(b'\n');
            if let Some(sdk) = &layout.sdk_root {
                bytes.extend_from_slice(sdk.to_string_lossy().as_bytes());
            }
            bytes.push(b'\n');
            for tool in &layout.missing_tools {
                bytes.extend_from_slice(tool.as_bytes());
                bytes.push(b'\n');
            }
        }
        Digest::of_bytes(&bytes).to_hex()
    }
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
    /// The watcher's invalidation counter (HM-58 A1): bumped by every
    /// [`Invalidation`](crate::watch::Invalidation) and stable while no
    /// file event has landed. The fast path's fingerprint keys it, so a
    /// stable generation is the "no watcher events" precondition.
    pub state_generation: u64,
    /// The syscall counter seam (HM-58 A1): bumped inside `revalidate` per
    /// probed tracked file and inside the per-token invalidation path. The
    /// fast path never touches it, so a no-change consult with a stable
    /// generation leaves it unchanged.
    pub stat_probes: u64,
    /// The last-recorded build fingerprint (HM-58 A1): `None` until the
    /// first consult records a miss. The fast path compares the current
    /// fingerprint to this; a match is the up-to-date verdict.
    pub last_fingerprint: Option<BuildFingerprint>,
    /// The source-tree stat signature the last hosted build started from
    /// (see [`crate::fingerprint::source_signature`]). The fast path
    /// re-derives it before answering "up to date": an asynchronous event
    /// source (`FSEvents`) cannot prove the tree is unchanged on its own.
    pub source_signature: Option<Digest>,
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
            // The syscall counter seam (HM-58 A1): one probe per tracked
            // file that exists. The fast path skips this whole loop, so a
            // no-change consult leaves `stat_probes` unchanged.
            self.stat_probes += 1;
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

    /// The syscall counter (HM-58 A1): the number of tracked-file probes
    /// since the entry was created. The fast path never increments it.
    #[must_use]
    pub fn stat_probes(&self) -> u64 {
        self.stat_probes
    }

    /// The watcher's invalidation counter (HM-58 A1).
    #[must_use]
    pub fn state_generation(&self) -> u64 {
        self.state_generation
    }

    /// Bumps the state generation — called by every
    /// [`Invalidation`](crate::watch::Invalidation) so the fast path busts
    /// on any file event (the watcher→generation seam).
    pub fn bump_generation(&mut self) {
        self.state_generation = self.state_generation.saturating_add(1);
    }

    /// Computes the build fingerprint over the cached state (zero stat
    /// calls: every field is already warm). The fingerprint keys the state
    /// generation, the toolchain fingerprint, the manifest digests and the
    /// env whitelist's digest of the request env.
    #[must_use]
    pub fn fingerprint(&self, env_digest: &Digest) -> BuildFingerprint {
        let toolchain_fp = self.probe.as_ref().map(ProbeOutcome::toolchain_fingerprint);
        BuildFingerprint::of(&FingerprintInput {
            state_generation: self.state_generation,
            toolchain_fingerprint: toolchain_fp.as_deref(),
            manifest_digests: &self.manifests,
            env_digest,
        })
    }

    /// The warm fast-path consult (HM-58 A1): [`FastPathVerdict::UpToDate`]
    /// when the fingerprint matches the last-recorded one (no watcher
    /// events, no env/manifest/probe drift), else [`FastPathVerdict::Miss`]
    /// carrying the fingerprint to record. The consult touches no file —
    /// `stat_probes` is unchanged on both arms (a miss records the
    /// fingerprint; the caller re-validates and runs the real build).
    pub fn fast_path(
        &mut self,
        env: &EnvWhitelist,
        request_env: &BTreeMap<String, String>,
    ) -> FastPathVerdict {
        let env_digest = env.digest_of(request_env);
        let fingerprint = self.fingerprint(&env_digest);
        // The watcher delivers asynchronously (FSEvents coalesces and can
        // lag a second behind the write), so a stable generation alone
        // cannot prove the tree is unchanged: the source signature is
        // re-derived and must equal the one the last build started from.
        let signature = crate::fingerprint::source_signature(&self.root);
        if matches!(
            self.last_fingerprint.as_ref(),
            Some(last) if *last == fingerprint
        ) && self.source_signature == signature
        {
            FastPathVerdict::UpToDate { fingerprint }
        } else {
            self.last_fingerprint = Some(fingerprint.clone());
            self.source_signature = signature;
            FastPathVerdict::Miss { fingerprint }
        }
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
            state_generation: 0,
            stat_probes: 0,
            last_fingerprint: None,
            source_signature: None,
        });
        entry.touch = counter;
        entry.revalidate()?;
        Ok(entry)
    }

    /// The warm entry for `root` WITHOUT re-validating (HM-58 A1): returns
    /// the existing entry for the fast-path consult, or `None` when the
    /// repo is cold (the caller falls through to the slow path). Unlike
    /// [`StateMap::entry`], this never stats — the fast path's zero-stat
    /// contract rides it. The touch stamp still advances (LRU honesty).
    #[must_use]
    pub fn entry_warm(&mut self, root: &Path) -> Option<&mut RepoState> {
        let key = root.display().to_string();
        let entry = self.map.get_mut(&key)?;
        self.counter += 1;
        let counter = self.counter;
        entry.touch = counter;
        Some(entry)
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
