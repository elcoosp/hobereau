//! Deterministic `.app` assembly for hobereau (HM-29): the canonical
//! `Contents/{MacOS,Resources,Info.plist,PkgInfo}` layout over the
//! canonical [`hbr_model::Target`], Info.plist synthesis and merge
//! (`INFOPLIST_FILE`, `INFOPLIST_KEY_*`, generated keys including
//! `LSMinimumSystemVersion`, and the probe-derived `DT*` identity), the
//! reflink-preferred copies of the executable and resources with
//! normalized modes and the fixed bundle clock (A4), the mode-and-symlink-
//! aware sorted-walk bundle state digest keyed in the CAS `bundle` domain
//! (§A.6), and the cached-action consult over the HM-10 action cache.
//!
//! The crate consumes ONLY the canonical model (§A.6); it never invokes a
//! tool — every file move rides the hbr-fs reflink helper, the one §5.4
//! exemption — so a resource-only edit re-assembles the bundle without
//! re-linking (A3). Assembly is idempotent: the bundle tree is rebuilt
//! from scratch, so stale outputs can never leak into a digest.

#![deny(missing_docs)]

mod assemble;
mod error;
mod plan;
mod plist;

pub use assemble::{
    BUNDLE_MTIME_UNIX, BundleKeyInput, BundleOutput, CachedBundle, assemble, assemble_cached,
    bundle_digest, fixed_mtime, state_key,
};
pub use error::{BundleError, BundleResult};
pub use plan::{BundleIdentity, BundlePlan, InfoPlist, REQUIRED_INFO_PLIST_KEYS};
pub use plist::{PlistEntry, parse_info_plist_xml};
