//! Deterministic `.app` assembly for hobereau (docs/ARCHITECTURE.md §12
//! HM-11): Info.plist synthesis/merge over the canonical [`hbr_model::Target`],
//! reflink-preferred copies of the executable and resources into the
//! `Contents/{MacOS,Resources}` layout, and the sorted-walk bundle state
//! digest keyed in the CAS `bundle` domain (§5.2).
//!
//! The crate consumes ONLY the canonical model (§5.6); it never invokes a
//! tool — every file move rides the hbr-fs reflink helper, the one §5.4
//! exemption — so a resource-only edit re-assembles the bundle without
//! re-linking (A3). Assembly is idempotent: the bundle tree is rebuilt
//! from scratch, so stale outputs can never leak into a digest.

#![deny(missing_docs)]

mod assemble;
mod error;
mod plan;
mod plist;

pub use assemble::{BundleKeyInput, BundleOutput, assemble, bundle_digest, state_key};
pub use error::{BundleError, BundleResult};
pub use plan::{BundlePlan, InfoPlist, REQUIRED_INFO_PLIST_KEYS};
pub use plist::PlistEntry;
