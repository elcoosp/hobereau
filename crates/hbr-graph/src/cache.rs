//! The [`CacheProvider`] trait (HM-13, extended by HM-14): the seam between
//! the scheduler and the content-addressed cache
//! (docs/ARCHITECTURE.md A.6). The scheduler never touches a concrete
//! store: it resolves an [`ActionKey`], materializes the cached outputs
//! into the build scratch before a cached action's dependents could read
//! them, and stores fresh outputs after a successful run. The production
//! implementation wraps the HM-10 [`CasStore`] blob cache and the HM-10
//! [`ActionCache`] manifest cache.
//!
//! HM-14 adds the **two-level lookup** (ADR-0003): a pre-key over declared
//! inputs resolves through a bounded LRU list of discovered-input manifests
//! ([`crate::ManifestStore`]); the first manifest that verifies (repo
//! dependencies re-hashed through the stat cache, `@sdk/`/`@toolchain/`
//! entries against the current SDK/toolchain fingerprints unless paranoid)
//! names the concrete key whose outputs are cached. The manifest level is
//! consulted *before* the declared-input fallback: once discovered inputs
//! exist, a bare pre-key hit must not serve a build whose undeclared
//! dependencies changed. Both new trait methods are defaulted so HM-13
//! providers keep compiling and keep their single-level behavior.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionCache, ActionKey, CasStore, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_fs::{FileCopy, StatCache};

use crate::action::ActionOutput;
use crate::depfile::{DepfileParser, DiscoveryConfig, fingerprint_digest};
use crate::error::GraphResult;
use crate::manifest::{DiscoveredManifest, ManifestStore};

/// The outcome of a [`CacheProvider::lookup`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheLookup {
    /// The cache holds outputs for the key; the action's `run` is never
    /// called and the outputs are materialized instead (A.6).
    Hit,
    /// No cached outputs exist under the key; the action runs.
    Miss,
}

/// The outcome of a [`CacheProvider::resolve`] (HM-14): which key the
/// action's outputs are cached under, after the two-level lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedKey {
    /// Outputs are cached under this key (the verified concrete key of a
    /// manifest hit, or the declared-input key of a single-level hit);
    /// materialize it, never call `run`.
    Hit(ActionKey),
    /// Nothing verified; the action runs.
    Miss,
}

/// The cache seam the scheduler drives (HM-13 scope: "`CacheProvider`
/// trait: lookup `ActionKey`, materialize outputs, store after success";
/// HM-14 adds the manifest level). All methods are synchronous: the
/// scheduler calls them from its worker tasks, never from the async loop.
pub trait CacheProvider: Send + Sync {
    /// Whether the cache holds outputs for `key`. Infallible: a missing
    /// entry is a [`CacheLookup::Miss`], never an error.
    fn lookup(&self, key: &ActionKey) -> CacheLookup;

    /// Restores the cached outputs of `key` under `scratch_dir` so the
    /// rest of the build observes them as if the action had run.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code when the copy fails
    /// (`HBR-0104` unknown key, `HBR-0108` copy failure).
    fn materialize(&self, key: &ActionKey, scratch_dir: &Path) -> Result<(), Diagnostic>;

    /// Stores a freshly produced output under `key` after a successful
    /// run (`cost_ms` is observational metadata, never keyed).
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code when the write fails
    /// (`HBR-0103`, `HBR-0105`).
    fn store(&self, key: &ActionKey, output: &ActionOutput, cost_ms: u64)
    -> Result<(), Diagnostic>;

    /// The HM-14 two-level lookup: resolves `prekey` through the
    /// discovered-input manifest level, extending the declared-input
    /// `preimage` with the verified inputs of the first verifying manifest.
    /// The default resolves through the single-level [`CacheProvider::lookup`]
    /// (the HM-13 seam), so providers that do not implement the manifest
    /// level keep their behavior.
    fn resolve(&self, prekey: &ActionKey, _preimage: &KeyPreimage) -> ResolvedKey {
        match self.lookup(prekey) {
            CacheLookup::Hit => ResolvedKey::Hit(prekey.clone()),
            CacheLookup::Miss => ResolvedKey::Miss,
        }
    }

    /// The HM-14 record step: after a successful run, parses the depfile
    /// the action wrote (`None` when the action declared a depfile but
    /// never wrote it) and stores the discovered-input manifest under
    /// `prekey`. Returns the concrete key the outputs must be stored under
    /// (the preimage extended with the verified discovered inputs). The
    /// default keeps the declared key (single-level caching), so HM-13
    /// providers keep their behavior.
    ///
    /// # Errors
    ///
    /// A [`Diagnostic`] with a registered HBR code: `HBR-0208` for a
    /// missing or malformed depfile (HM-14 A4 — a diagnostic, never a
    /// panic), `HBR-0209` for an unkeyable dependency path, `HBR-0210` for
    /// manifest IO failures. The caller treats these as observational
    /// notes on a *successful* run and skips storing, so a lying tool can
    /// never poison the cache.
    fn record(
        &self,
        prekey: &ActionKey,
        _preimage: &KeyPreimage,
        _depfile: Option<&str>,
    ) -> Result<ActionKey, Diagnostic> {
        Ok(prekey.clone())
    }
}

/// The discovery state a two-level [`CasCache`] carries: where dependencies
/// are looked up and how they are verified.
struct Discovery {
    config: DiscoveryConfig,
    manifest_store: ManifestStore,
    stat: StatCache,
}

/// The production [`CacheProvider`]: HM-10 blob store for the action
/// payload plus the HM-10 manifest cache for tree-shaped outputs. A cache
/// hit is a blob, a manifest, or both; materialization prefers the
/// manifest replay (multi-file outputs) and falls back to the blob copy.
/// Built with [`CasCache::with_discovery`], the provider also implements
/// the HM-14 two-level lookup over a bounded LRU manifest store.
pub struct CasCache {
    store: Arc<CasStore>,
    manifests: ActionCache,
    file_copy: FileCopy,
    discovery: Option<Discovery>,
}

impl CasCache {
    /// Builds the provider over an open store and manifest cache.
    #[must_use]
    pub fn new(store: Arc<CasStore>, manifests: ActionCache) -> Self {
        CasCache {
            store,
            manifests,
            file_copy: FileCopy::new(),
            discovery: None,
        }
    }

    /// Opts the provider into the HM-14 two-level lookup: `cache_dir`
    /// receives the bounded LRU manifest store
    /// (`<cache>/manifests/v1`), and `config` names the roots dependencies
    /// are verified against (worktree root; optional SDK and toolchain
    /// roots; `paranoid` keys SDK/toolchain dependencies by per-file
    /// hashes instead of fingerprints, HM-14 A2).
    ///
    /// # Errors
    ///
    /// [`crate::GraphError::ManifestIo`] (`HBR-0210`) when the manifest
    /// store layout cannot be created.
    pub fn with_discovery(
        mut self,
        cache_dir: &Path,
        config: DiscoveryConfig,
    ) -> GraphResult<Self> {
        let manifest_store = ManifestStore::open(cache_dir)?;
        self.discovery = Some(Discovery {
            config,
            manifest_store,
            stat: StatCache::new(),
        });
        Ok(self)
    }

    /// The materialization destination for a blob-shaped output: one file
    /// per key, named by the key digest (`<scratch>/<key-hex>`), so the
    /// path is deterministic and free of wall-clock or absolute-path
    /// influence.
    fn blob_target(scratch_dir: &Path, key: &ActionKey) -> PathBuf {
        scratch_dir.join(key.digest_hex())
    }

    /// The digest an input is keyed by *right now*: content digests for
    /// repo dependencies (stat-cache re-hash), fingerprint digests for
    /// `@sdk/`/`@toolchain/` dependencies unless paranoid (HM-14 A2), and
    /// per-file content digests for them under `--paranoid`.
    ///
    /// # Errors
    ///
    /// [`crate::GraphError::ManifestIo`] when the file cannot be re-hashed
    /// (a vanished dependency) or a paranoid entry has no root to hash
    /// against.
    fn current_digest(
        discovery: &Discovery,
        preimage: &KeyPreimage,
        token: &hbr_fs::PathToken,
    ) -> Result<hbr_fs::Digest, crate::error::GraphError> {
        if token.is_repo() {
            return discovery
                .stat
                .digest(&discovery.config.repo_root, token)
                .map_err(|error| crate::error::GraphError::ManifestIo {
                    detail: format!("cannot re-hash {token}: {error}"),
                });
        }
        if token.is_sdk() || token.is_toolchain() {
            if discovery.config.paranoid {
                let configured_root = if token.is_sdk() {
                    &discovery.config.sdk_root
                } else {
                    &discovery.config.toolchain_root
                };
                let Some(root) = configured_root else {
                    return Err(crate::error::GraphError::ManifestIo {
                        detail: format!(
                            "--paranoid verification needs the configured root for {token}"
                        ),
                    });
                };
                return discovery.stat.digest(root, token).map_err(|error| {
                    crate::error::GraphError::ManifestIo {
                        detail: format!("cannot re-hash {token}: {error}"),
                    }
                });
            }
            let fingerprint = if token.is_sdk() {
                preimage.sdk_fingerprint()
            } else {
                preimage.toolchain_fingerprint()
            };
            return Ok(fingerprint_digest(fingerprint));
        }
        Err(crate::error::GraphError::ManifestIo {
            detail: format!("cannot verify {token}: CAS-resident tokens are never discovered"),
        })
    }

    /// Verifies one manifest against the current state: every input's
    /// current digest must equal the recorded one (HM-14 A3: a deleted
    /// file is a miss, not an error). Returns the verified input pairs, or
    /// `None` when the manifest does not verify.
    fn verify_manifest(
        discovery: &Discovery,
        preimage: &KeyPreimage,
        manifest: &DiscoveredManifest,
    ) -> Option<Vec<(hbr_fs::PathToken, hbr_fs::Digest)>> {
        let mut verified = Vec::with_capacity(manifest.inputs().len());
        for input in manifest.inputs() {
            let digest = Self::current_digest(discovery, preimage, &input.token).ok()?;
            if digest.as_bytes() != input.digest.as_bytes() {
                return None;
            }
            verified.push((input.token.clone(), input.digest));
        }
        Some(verified)
    }
}

impl CacheProvider for CasCache {
    fn lookup(&self, key: &ActionKey) -> CacheLookup {
        if self.store.contains(key) {
            return CacheLookup::Hit;
        }
        match self.manifests.get(key) {
            Ok(Some(_manifest)) => CacheLookup::Hit,
            Ok(None) | Err(_) => CacheLookup::Miss,
        }
    }

    fn resolve(&self, prekey: &ActionKey, preimage: &KeyPreimage) -> ResolvedKey {
        let Some(discovery) = &self.discovery else {
            return match self.lookup(prekey) {
                CacheLookup::Hit => ResolvedKey::Hit(prekey.clone()),
                CacheLookup::Miss => ResolvedKey::Miss,
            };
        };
        // The manifest level first (see the module doc): once discovered
        // inputs exist, a bare pre-key hit must not serve a build whose
        // undeclared dependencies changed.
        for manifest in discovery.manifest_store.get(prekey) {
            let Some(inputs) = Self::verify_manifest(discovery, preimage, &manifest) else {
                continue;
            };
            let concrete = preimage.clone().with_discovered_inputs(inputs).key();
            if concrete.to_string() != manifest.result_key() {
                // Poisoned manifest: the stored result key does not match
                // its own inputs. Skip it (the "lying tools" defense).
                continue;
            }
            if self.store.contains(&concrete) {
                // The verified hit stays hot in the LRU; a write failure is
                // observational and never fails the lookup.
                let _ = discovery
                    .manifest_store
                    .touch(prekey, manifest.result_key());
                return ResolvedKey::Hit(concrete);
            }
        }
        // Declared-input fallback: the HM-13 single-level seam.
        if self.store.contains(prekey) {
            return ResolvedKey::Hit(prekey.clone());
        }
        ResolvedKey::Miss
    }

    fn materialize(&self, key: &ActionKey, scratch_dir: &Path) -> Result<(), Diagnostic> {
        // A manifest (tree-shaped output) replays as a whole tree; a blob
        // (single-payload output) copies into its digest-named file. The
        // scratch directory exists by then: the scheduler creates it when
        // the build starts.
        if let Ok(Some(manifest)) = self.manifests.get(key) {
            return manifest
                .replay(&self.store, scratch_dir)
                .map(|_digest| ())
                .map_err(|error| error.diagnostic());
        }
        let target = Self::blob_target(scratch_dir, key);
        self.store
            .clone_out(key, &target, &self.file_copy)
            .map(|_mechanism| ())
            .map_err(|error| error.diagnostic())
    }

    fn store(
        &self,
        key: &ActionKey,
        output: &ActionOutput,
        cost_ms: u64,
    ) -> Result<(), Diagnostic> {
        self.store
            .put(key, &output.payload, cost_ms)
            .map_err(|error| error.diagnostic())
    }

    fn record(
        &self,
        prekey: &ActionKey,
        preimage: &KeyPreimage,
        depfile: Option<&str>,
    ) -> Result<ActionKey, Diagnostic> {
        let Some(discovery) = &self.discovery else {
            return Ok(prekey.clone());
        };
        let Some(text) = depfile else {
            return Err(crate::error::GraphError::DepfileInvalid {
                detail: format!(
                    "the action declared a depfile but never wrote it (pre-key {prekey})"
                ),
            })
            .map_err(|error| error.diagnostic());
        };
        let parsed = DepfileParser::new(discovery.config.clone())
            .parse(text)
            .map_err(|error| error.diagnostic())?;
        let mut inputs = Vec::with_capacity(parsed.inputs().len());
        for token in parsed.inputs() {
            let digest = Self::current_digest(discovery, preimage, token)
                .map_err(|error| error.diagnostic())?;
            inputs.push((token.clone(), digest));
        }
        let concrete = preimage
            .clone()
            .with_discovered_inputs(inputs.iter().cloned())
            .key();
        let mut manifest = DiscoveredManifest::new();
        for (token, digest) in inputs {
            manifest
                .push(token, digest)
                .map_err(|error| error.diagnostic())?;
        }
        manifest.result_key = concrete.to_string();
        discovery
            .manifest_store
            .put(prekey, &manifest)
            .map_err(|error| error.diagnostic())?;
        Ok(concrete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn cas_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hbr-graph-cache-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn preimage() -> KeyPreimage {
        use hbr_cas::{Domain, KeyBuilder};
        use hbr_fs::PathToken;
        KeyBuilder::new(Domain::Clang)
            .input(
                PathToken::new("src/a.c").expect("token"),
                hbr_fs::Digest::of_bytes(b"a.c"),
            )
            .build()
    }

    #[test]
    fn without_discovery_resolve_and_record_stay_single_level() {
        let dir = cas_dir("single-level");
        let cache = CasCache::new(
            Arc::new(CasStore::open(&dir).expect("store opens")),
            ActionCache::open(&dir).expect("action cache opens"),
        );
        let prekey = preimage().key();
        assert_eq!(
            cache.resolve(&prekey, &preimage()),
            ResolvedKey::Miss,
            "no discovery: nothing is cached"
        );
        assert_eq!(
            cache
                .record(&prekey, &preimage(), Some("build/a.o: src/a.c\n"))
                .expect("single-level record is a pass-through"),
            prekey,
            "no discovery: the declared key is returned unchanged"
        );
        cache
            .store(
                &prekey,
                &ActionOutput {
                    payload: b"out".to_vec(),
                },
                1,
            )
            .expect("stores");
        assert_eq!(
            cache.resolve(&prekey, &preimage()),
            ResolvedKey::Hit(prekey.clone()),
            "the declared-input fallback resolves to a hit"
        );
    }

    #[test]
    fn record_without_the_declared_depfile_is_a_typed_diagnostic() {
        let dir = cas_dir("missing-depfile");
        let cache = CasCache::new(
            Arc::new(CasStore::open(&dir).expect("store opens")),
            ActionCache::open(&dir).expect("action cache opens"),
        )
        .with_discovery(&dir, DiscoveryConfig::new(&dir))
        .expect("discovery opens");
        let prekey = preimage().key();
        let error = cache
            .record(&prekey, &preimage(), None)
            .expect_err("the declared depfile is missing");
        assert_eq!(error.code().to_string(), "HBR-0208");
    }
}
