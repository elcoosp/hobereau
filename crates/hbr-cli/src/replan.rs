//! The incremental re-plan (HM-122 A4): per-target plan fingerprints and
//! the touched-set diff. The first scoped plan stores a BLAKE3
//! fingerprint per loaded target (its identity, sources, resources and
//! settings — the data a settings edit changes); the next plan diffs the
//! fresh fingerprints against the stored ones, walks the dependents
//! edges (`hbr_model::dependents_edges`) and re-plans exactly the edited
//! targets plus their transitive dependents
//! (`hbr_model::touched_set`) — everything else keeps its previous plan
//! untouched, and the instrumented counts ride the report.
//!
//! The store is `.hobereau/state/plan-fingerprints.v1.json` under the
//! cache root (A.11's state directory; schema-versioned and additive, C.5).
//! A missing store means nothing is known unchanged — the whole load
//! re-plans and the report says so (`stored: false`), never a guessed
//! touched set.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_diag::Diagnostic;
use hbr_model::Target;

/// The store's schema version (additive and versioned, C.5).
pub const PLAN_FINGERPRINTS_SCHEMA: &str = "hbr-cli-plan-fingerprints/v1";

/// The per-target fingerprints of one plan pass.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlanFingerprints {
    /// The schema (`hbr-cli-plan-fingerprints/v1`).
    pub schema: String,
    /// Target name → BLAKE3 hex of the target's planned data.
    pub entries: BTreeMap<String, String>,
}

impl PlanFingerprints {
    /// An empty store (the [`Default`] with the current schema version).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Default for PlanFingerprints {
    fn default() -> Self {
        Self {
            schema: PLAN_FINGERPRINTS_SCHEMA.to_owned(),
            entries: BTreeMap::new(),
        }
    }
}

impl PlanFingerprints {
    /// The store path under the cache root:
    /// `<cache>/.hobereau/state/plan-fingerprints.v1.json`.
    #[must_use]
    pub fn path(cache_root: &Path) -> std::path::PathBuf {
        cache_root.join(".hobereau/state/plan-fingerprints.v1.json")
    }

    /// Loads the store; `None` when it does not exist (the first plan —
    /// nothing is known unchanged). A corrupt store behaves like a
    /// missing one (observational, fail-open to a full re-plan, never a
    /// wrong touched set).
    ///
    /// # Errors
    ///
    /// [`ReplanError::StoreUnwritable`] when a readable store fails to
    /// parse (the caller records the diagnostic and re-plans whole).
    pub fn load(cache_root: &Path) -> Result<Option<Self>, ReplanError> {
        let path = Self::path(cache_root);
        if !path.is_file() {
            return Ok(None);
        }
        let text =
            std::fs::read_to_string(&path).map_err(|source| ReplanError::StoreUnreadable {
                detail: source.to_string(),
            })?;
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| ReplanError::StoreUnreadable {
                detail: error.to_string(),
            })
    }

    /// Stores the fingerprints (the parent directory is created).
    ///
    /// # Errors
    ///
    /// [`ReplanError::StoreUnwritable`] when the write fails (the next
    /// plan re-plans whole — observational, never a wrong plan).
    pub fn store(&self, cache_root: &Path) -> Result<(), ReplanError> {
        let path = Self::path(cache_root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ReplanError::StoreUnwritable {
                detail: source.to_string(),
            })?;
        }
        let text =
            serde_json::to_string_pretty(self).map_err(|error| ReplanError::StoreUnwritable {
                detail: error.to_string(),
            })?;
        std::fs::write(&path, text).map_err(|source| ReplanError::StoreUnwritable {
            detail: source.to_string(),
        })
    }
}

/// The BLAKE3 fingerprint of one target's planned data: its identity
/// (name, product, min OS), its materialized sources and resources and
/// its resolved settings pairs — the data a settings edit or a source
/// edit changes. Order-stable: sources ride their importer order (the
/// order is semantic), settings pairs sort.
#[must_use]
pub fn fingerprint_target(target: &Target) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(target.name.as_bytes());
    hasher.update(target.product.as_str().as_bytes());
    hasher.update(target.min_os.as_bytes());
    for source in &target.sources {
        hasher.update(source.as_bytes());
        hasher.update(b"\n");
    }
    for resource in &target.resources {
        hasher.update(resource.as_bytes());
        hasher.update(b"\n");
    }
    for (key, value) in &target.settings {
        hasher.update(key.as_bytes());
        hasher.update(b"=");
        hasher.update(value.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

/// The fingerprints of every loaded target.
#[must_use]
pub fn fingerprints_of(targets: &[Target]) -> PlanFingerprints {
    let mut store = PlanFingerprints::new();
    for target in targets {
        store
            .entries
            .insert(target.name.clone(), fingerprint_target(target));
    }
    store
}

/// The incremental re-plan errors (observational: every one degrades to
/// a full re-plan, never a wrong touched set).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplanError {
    /// The stored fingerprints are unreadable or schema-invalid.
    #[error("the plan fingerprint store is unreadable: {detail}")]
    StoreUnreadable {
        /// The underlying error text.
        detail: String,
    },
    /// The fingerprints could not be stored (the next plan re-plans
    /// whole).
    #[error("the plan fingerprint store is unwritable: {detail}")]
    StoreUnwritable {
        /// The underlying error text.
        detail: String,
    },
}

impl ReplanError {
    /// The registered diagnostic (HBR-0931, the hbr-cli block's next
    /// free code).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            Self::StoreUnreadable { detail } => (
                931u16,
                format!("the plan fingerprint store is unreadable: {detail}"),
                "re-plan whole (the store is discarded and rebuilt from the fresh \
                 fingerprints)",
            ),
            Self::StoreUnwritable { detail } => (
                931u16,
                format!("the plan fingerprint store is unwritable: {detail}"),
                "check the state directory's write permission; the next plan re-plans \
                 whole",
            ),
        };
        Diagnostic::new(hbr_diag::Code::new(code), message, remediation)
            .with_context("origin", "hbr-cli")
    }
}
