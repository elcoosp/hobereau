//! The `hbr-bundle` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0801`…`HBR-0806`, docs/ARCHITECTURE.md §8, HM-11).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0801`: the bundle plan is structurally invalid.
    pub const PLAN_INVALID: u16 = 801;
    /// `HBR-0802`: required Info.plist keys are missing (A2: one
    /// diagnostic listing all of them).
    pub const MISSING_INFO_PLIST_KEYS: u16 = 802;
    /// `HBR-0803`: a copy or write during assembly failed.
    pub const ASSEMBLE_FAILED: u16 = 803;
    /// `HBR-0804`: the product is not bundle-shaped (no `Contents` layout).
    pub const PRODUCT_NOT_BUNDLE: u16 = 804;
    /// `HBR-0805`: the assembled bundle tree is unreadable for digesting.
    pub const TREE_UNREADABLE: u16 = 805;
    /// `HBR-0806`: the bundle state key could not be built.
    pub const KEY_INVALID: u16 = 806;
}

/// Errors raised by `hbr-bundle` while planning and assembling bundles.
/// Every variant maps to a registered HBR code via
/// [`BundleError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BundleError {
    /// The bundle plan is structurally invalid (bad path, empty name).
    #[error("bundle plan is invalid: {detail}")]
    PlanInvalid {
        /// What is wrong with the plan.
        detail: String,
    },
    /// Required Info.plist keys are missing (A2: one diagnostic listing
    /// all of them, never one error per key).
    #[error("Info.plist is missing required keys: {}", keys.join(", "))]
    MissingInfoPlistKeys {
        /// Every missing key, sorted, in one list.
        keys: Vec<String>,
    },
    /// A copy or write during assembly failed.
    #[error("bundle assembly failed at {path}: {detail}")]
    AssembleFailed {
        /// The file the assembly was writing or copying.
        path: String,
        /// The underlying error text.
        detail: String,
    },
    /// The product is not bundle-shaped (no `Contents` layout).
    #[error("product {product} is not assembled as a bundle in phase 1")]
    ProductNotBundle {
        /// The product that cannot carry a `Contents` layout.
        product: String,
    },
    /// The assembled bundle tree is unreadable for digesting.
    #[error("bundle tree is unreadable at {path}: {detail}")]
    TreeUnreadable {
        /// The tree (or file) that could not be read.
        path: String,
        /// The underlying error text.
        detail: String,
    },
    /// The bundle state key could not be built (§5.2 preimage violation).
    #[error("bundle state key is invalid: {detail}")]
    KeyInvalid {
        /// Why the key preimage was rejected.
        detail: String,
    },
}

impl BundleError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0801` invalid plan, `HBR-0802` missing required Info.plist
    /// keys, `HBR-0803` assembly failure, `HBR-0804` product not
    /// bundle-shaped, `HBR-0805` unreadable tree, `HBR-0806` invalid key.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            BundleError::PlanInvalid { detail } => (
                codes::PLAN_INVALID,
                format!("bundle plan is invalid: {detail}"),
                "the executable source and every resource must be repo-relative paths without \
                 '..' or absolute prefixes, and the product name must be non-empty; check the \
                 graph builder that assembled the plan",
                detail.clone(),
            ),
            BundleError::MissingInfoPlistKeys { keys } => (
                codes::MISSING_INFO_PLIST_KEYS,
                format!("Info.plist is missing required keys: {}", keys.join(", ")),
                "add the listed keys to the target's Info.plist inputs (INFOPLIST_KEY_* build \
                 settings or an explicit entry map); synthesis fills CFBundleExecutable, \
                 CFBundleName and CFBundlePackageType from the target, the identifier and \
                 versions come from settings",
                keys.join(", "),
            ),
            BundleError::AssembleFailed { path, detail } => (
                codes::ASSEMBLE_FAILED,
                format!("bundle assembly failed at {path}: {detail}"),
                "check that the source executable and resources exist and are readable; the \
                 copies ride the hbr-fs materialization seam (in-process reflink with a std::fs::copy fallback since HM-05, \
                 §5.2)",
                format!("{path}: {detail}"),
            ),
            BundleError::ProductNotBundle { product } => (
                codes::PRODUCT_NOT_BUNDLE,
                format!("product {product} is not assembled as a bundle in phase 1"),
                "phase 1 assembles Application, Framework, Bundle, AppExtension and TestBundle \
                 products (a Contents layout); static and dynamic libraries are single files \
                 and skip bundle assembly (§5.6, HM-11)",
                product.clone(),
            ),
            BundleError::TreeUnreadable { path, detail } => (
                codes::TREE_UNREADABLE,
                format!("bundle tree is unreadable at {path}: {detail}"),
                "the assembled tree must exist and be readable; re-run the build to re-assemble \
                 the bundle before digesting it",
                format!("{path}: {detail}"),
            ),
            BundleError::KeyInvalid { detail } => (
                codes::KEY_INVALID,
                format!("bundle state key is invalid: {detail}"),
                "the key preimage must be buildable from domain, fingerprints, sorted input \
                 digests and key-affecting settings only; check for absolute paths or \
                 non-whitelisted inputs (§5.2)",
                detail.clone(),
            ),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-bundle")
            .with_context("detail", detail)
    }
}

/// Convenience alias for `hbr-bundle` results.
pub type BundleResult<T> = Result<T, BundleError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                BundleError::PlanInvalid {
                    detail: "absolute path".to_owned(),
                },
                "HBR-0801",
            ),
            (
                BundleError::MissingInfoPlistKeys {
                    keys: vec!["CFBundleName".to_owned()],
                },
                "HBR-0802",
            ),
            (
                BundleError::AssembleFailed {
                    path: "Contents/Info.plist".to_owned(),
                    detail: "no space".to_owned(),
                },
                "HBR-0803",
            ),
            (
                BundleError::ProductNotBundle {
                    product: "StaticLib".to_owned(),
                },
                "HBR-0804",
            ),
            (
                BundleError::TreeUnreadable {
                    path: "build/HelloApp.app".to_owned(),
                    detail: "missing".to_owned(),
                },
                "HBR-0805",
            ),
            (
                BundleError::KeyInvalid {
                    detail: "absolute argv".to_owned(),
                },
                "HBR-0806",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
        // A2: the missing-keys diagnostic lists every key in one message.
        let missing = BundleError::MissingInfoPlistKeys {
            keys: vec!["CFBundleName".to_owned(), "CFBundleVersion".to_owned()],
        };
        let message = missing.diagnostic().message().to_owned();
        assert!(message.contains("CFBundleName") && message.contains("CFBundleVersion"));
    }
}
