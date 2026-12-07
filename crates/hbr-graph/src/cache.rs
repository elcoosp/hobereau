//! The [`CacheProvider`] trait (HM-13): the seam between the scheduler and
//! the content-addressed cache (docs/ARCHITECTURE.md A.6). The scheduler
//! never touches a concrete store: it looks up an [`ActionKey`],
//! materializes the cached outputs into the build scratch before a cached
//! action's dependents could read them, and stores fresh outputs after a
//! successful run. The production implementation wraps the HM-10
//! [`CasStore`] blob cache and the [`ActionCache`] manifest cache.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionCache, ActionKey, CasStore};
use hbr_diag::Diagnostic;
use hbr_fs::FileCopy;

use crate::action::ActionOutput;

/// The outcome of a [`CacheProvider::lookup`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheLookup {
    /// The cache holds outputs for the key; the action's `run` is never
    /// called and the outputs are materialized instead (A.6).
    Hit,
    /// No cached outputs exist under the key; the action runs.
    Miss,
}

/// The cache seam the scheduler drives (HM-13 scope: "`CacheProvider`
/// trait: lookup `ActionKey`, materialize outputs, store after success").
/// All methods are synchronous: the scheduler calls them from its worker
/// tasks, never from the async loop.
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
}

/// The production [`CacheProvider`]: HM-10 blob store for the action
/// payload plus the HM-10 manifest cache for tree-shaped outputs. A cache
/// hit is a blob, a manifest, or both; materialization prefers the
/// manifest replay (multi-file outputs) and falls back to the blob copy.
/// The manifest level becomes the primary lookup once HM-14 introduces
/// two-level keys; the seam stays the same.
pub struct CasCache {
    store: Arc<CasStore>,
    manifests: ActionCache,
    file_copy: FileCopy,
}

impl CasCache {
    /// Builds the provider over an open store and manifest cache.
    #[must_use]
    pub fn new(store: Arc<CasStore>, manifests: ActionCache) -> Self {
        CasCache {
            store,
            manifests,
            file_copy: FileCopy::new(),
        }
    }

    /// The materialization destination for a blob-shaped output: one file
    /// per key, named by the key digest (`<scratch>/<key-hex>`), so the
    /// path is deterministic and free of wall-clock or absolute-path
    /// influence.
    fn blob_target(scratch_dir: &Path, key: &ActionKey) -> PathBuf {
        scratch_dir.join(key.digest_hex())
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
}
