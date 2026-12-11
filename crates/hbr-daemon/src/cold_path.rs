//! HM-58 A2: the cold-CLI no-change fast path. Without a resident daemon,
//! the CLI stats the tracked project files in one parallel pass, computes
//! the build fingerprint and compares it to the last-build record; on a
//! match it answers "up to date" without scheduling — zero tool
//! invocations (the scheduler never runs, so the journal records no
//! [`hbr_events::Event::ToolExec`]) and zero content hashing (the
//! [`StatCache`]'s `rehashes` is unchanged because the
//! `(mtime, size, inode, dev)` tuples match the cached entries from the
//! prior build).
//!
//! The cold path reuses the daemon's [`BuildFingerprint`] (HM-58's single
//! fingerprint noun): the state generation is always `0` here (the cold
//! path has no watcher — the manifest digests themselves carry the
//! no-change signal), the toolchain fingerprint is whatever the caller
//! probed (or `None` for an unprobed host), and the manifest digests and
//! env whitelist are the same inputs the warm path keys. A cold no-change
//! rebuild and a warm no-change consult therefore agree on the fingerprint,
//! so the daemon and the CLI never disagree about "up to date."

use std::collections::BTreeMap;
use std::path::Path;

use hbr_fs::{PathToken, StatCache};

use crate::error::DaemonError;
use crate::fingerprint::{BuildFingerprint, EnvWhitelist, FingerprintInput};
use crate::state::TRACKED_FILES;

/// The cold fast-path consult verdict (HM-58 A2):
/// [`ColdVerdict::UpToDate`] when the fingerprint matches the last-build
/// record (skip scheduling — zero tool invocations, zero content hashing),
/// or [`ColdVerdict::Miss`] carrying the freshly-computed fingerprint the
/// caller records after the real build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColdVerdict {
    /// The fingerprint matches the last-build record: the CLI skips the
    /// scheduler (zero tool invocations) and the `StatCache` re-hashes
    /// nothing (zero content hashing).
    UpToDate {
        /// The matching fingerprint.
        fingerprint: BuildFingerprint,
    },
    /// The fingerprint drifted (or this is the first consult): the caller
    /// runs the real build, then records the fingerprint.
    Miss {
        /// The freshly-computed fingerprint to record.
        fingerprint: BuildFingerprint,
    },
}

/// The cold-CLI no-change fast path (HM-58 A2). Holds the last-build
/// fingerprint record and the env whitelist; consults the tracked project
/// files through the real [`StatCache`] in a parallel stat pass.
pub struct ColdFastPath {
    last_fingerprint: Option<BuildFingerprint>,
    env_whitelist: EnvWhitelist,
}

impl ColdFastPath {
    /// A cold fast path with `env_whitelist` and no last-build record
    /// (every consult is a miss until the caller records one).
    #[must_use]
    pub fn new(env_whitelist: EnvWhitelist) -> Self {
        ColdFastPath {
            last_fingerprint: None,
            env_whitelist,
        }
    }

    /// A cold fast path with the default build env whitelist.
    #[must_use]
    pub fn with_default_env() -> Self {
        Self::new(EnvWhitelist::default_build())
    }

    /// Records `fingerprint` as the last-build fingerprint (the caller does
    /// this after a real build so the next no-change consult hits).
    pub fn record(&mut self, fingerprint: BuildFingerprint) {
        self.last_fingerprint = Some(fingerprint);
    }

    /// The last-recorded build fingerprint (`None` until the first record).
    #[must_use]
    pub fn last_fingerprint(&self) -> Option<&BuildFingerprint> {
        self.last_fingerprint.as_ref()
    }

    /// Consults the cold fast path: stats the tracked project files under
    /// `root` in a parallel pass through `stat_cache`, computes the build
    /// fingerprint and compares it to the last-recorded one. On a match —
    /// [`ColdVerdict::UpToDate`] (zero tool invocations, zero content
    /// hashing). On a drift or first consult — [`ColdVerdict::Miss`]
    /// carrying the fingerprint to record.
    ///
    /// The `toolchain_fingerprint` is the caller's probed toolchain
    /// fingerprint (`None` for an unprobed host — the fingerprint uses the
    /// `<unprobed>` marker, stable across consults).
    ///
    /// # Errors
    ///
    /// [`DaemonError::StateInvalid`] when a present tracked file cannot be
    /// statted or hashed (the caller falls back to the full build, which
    /// surfaces the error; the cold path never serves a stale up-to-date).
    pub fn consult(
        &self,
        stat_cache: &StatCache,
        root: &Path,
        request_env: &BTreeMap<String, String>,
        toolchain_fingerprint: Option<&str>,
    ) -> Result<ColdVerdict, DaemonError> {
        let manifests = parallel_manifest_digests(stat_cache, root, &TRACKED_FILES)?;
        let env_digest = self.env_whitelist.digest_of(request_env);
        let fingerprint = BuildFingerprint::of(&FingerprintInput {
            // The cold path has no watcher: the generation is always 0, and
            // the manifest digests carry the no-change signal directly.
            state_generation: 0,
            toolchain_fingerprint,
            manifest_digests: &manifests,
            env_digest: &env_digest,
        });
        if matches!(
            self.last_fingerprint.as_ref(),
            Some(last) if *last == fingerprint
        ) {
            Ok(ColdVerdict::UpToDate { fingerprint })
        } else {
            Ok(ColdVerdict::Miss { fingerprint })
        }
    }
}

/// Stats `files` under `root` in a parallel pass through `stat_cache`,
/// returning the repo-relative path → hex digest map. A missing file is
/// skipped (a repo may carry any subset of the tracked files). The
/// `StatCache` is `Sync` (sharded `RwLock` + atomic counters), so the
/// parallel reads are safe and the `rehashes` counter advances exactly once
/// per file that actually re-hashes.
fn parallel_manifest_digests(
    stat_cache: &StatCache,
    root: &Path,
    files: &[&str],
) -> Result<BTreeMap<String, String>, DaemonError> {
    let pairs = std::thread::scope(|scope| {
        let handles: Vec<_> = files
            .iter()
            .map(|relative| {
                let relative = (*relative).to_owned();
                let rel_for_tuple = relative.clone();
                let handle = scope.spawn(move || -> Result<Option<String>, DaemonError> {
                    let path = root.join(&relative);
                    if !path.exists() {
                        return Ok(None);
                    }
                    let token =
                        PathToken::new(&relative).map_err(|error| DaemonError::StateInvalid {
                            detail: format!("{relative} token rejected: {error}"),
                        })?;
                    let digest = stat_cache.digest(root, &token).map_err(|error| {
                        DaemonError::StateInvalid {
                            detail: format!("{relative} stat failed: {error}"),
                        }
                    })?;
                    Ok(Some(digest.to_hex()))
                });
                (rel_for_tuple, handle)
            })
            .collect();
        handles
            .into_iter()
            .map(|(relative, handle)| {
                let result = handle.join().unwrap_or(Err(DaemonError::StateInvalid {
                    detail: format!("{relative} stat thread panicked"),
                }));
                (relative, result)
            })
            .collect::<Vec<_>>()
    });
    let mut manifests = BTreeMap::new();
    for (relative, result) in pairs {
        if let Some(hex) = result? {
            manifests.insert(relative, hex);
        }
    }
    Ok(manifests)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh cold path with no record always misses.
    #[test]
    fn a_fresh_cold_path_always_misses() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("hobereau.toml"), "name = \"fresh\"\n").expect("config");
        let stat_cache = StatCache::new();
        let cold = ColdFastPath::with_default_env();
        let verdict = cold
            .consult(&stat_cache, root, &BTreeMap::new(), None)
            .expect("the consult stats");
        assert!(matches!(verdict, ColdVerdict::Miss { .. }));
        assert!(cold.last_fingerprint().is_none(), "no record yet");
    }

    /// The parallel stat pass skips missing tracked files (a SwiftPM-only
    /// repo has no `project.pbxproj`).
    #[test]
    fn parallel_stat_skips_missing_tracked_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("Package.swift"), "// swift package\n").expect("package");
        let stat_cache = StatCache::new();
        let manifests =
            parallel_manifest_digests(&stat_cache, root, &TRACKED_FILES).expect("the pass stats");
        assert!(manifests.contains_key("Package.swift"));
        assert!(!manifests.contains_key("hobereau.toml"));
        assert!(!manifests.contains_key("project.pbxproj"));
    }
}
