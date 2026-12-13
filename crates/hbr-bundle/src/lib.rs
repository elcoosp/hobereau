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
//! Framework bundles and embedding (HM-47): the versioned macOS
//! framework layout (`Versions/A`, `Versions/Current`, the top-level
//! symlink web) and the flat iOS-family layout
//! ([`assemble_framework`]), the embed of assembled frameworks into
//! `Contents/{Frameworks,PlugIns,XPCServices,Helpers,Library/LoginItems}`
//! with the `@executable_path` `LC_RPATH` synthesis and the fail-closed
//! install-name resolution check ([`embed`]), the swift-stdlib
//! deployment-target policy ([`stdlib_decision`]) and stdlib embed
//! ([`embed_stdlib`]), and the cached embed consult — the stored
//! manifest carries the regular files while the symlink web rides as
//! plan data ("store symlinks as data"), so re-embedding unchanged
//! frameworks is a cache hit (A4).
//!
//! The crate consumes ONLY the canonical model (§A.6); it never invokes a
//! tool — every file move rides the hbr-fs reflink helper, the one §5.4
//! exemption — so a resource-only edit re-assembles the bundle without
//! re-linking (A3). Assembly is idempotent: the bundle tree is rebuilt
//! from scratch, so stale outputs can never leak into a digest.

#![deny(missing_docs)]

mod assemble;
mod embed;
mod error;
mod extension;
mod framework;
mod plan;
mod platform;
mod plist;
mod product;
mod stdlib;
mod xcframework;

pub use assemble::{
    BUNDLE_MTIME_UNIX, BundleKeyInput, BundleOutput, CachedBundle, CompanionKeyInput,
    EmbeddedKeyInput, assemble, assemble_cached, bundle_digest, fixed_mtime, state_key,
};
pub use embed::{
    CachedEmbed, EmbedDestination, EmbedKeyInput, EmbedOutput, EmbedPlan, StdlibEmbedOutput,
    StdlibEmbedPlan, embed, embed_cached, embed_state_key, embed_stdlib,
};
pub use error::{BundleError, BundleResult};
pub use extension::{
    CATALOG, ExtensionLinkPolicy, ExtensionPoint, extension_link_policy, extension_point,
    nsextension_entries,
};
pub use framework::{FrameworkLayout, FrameworkOutput, FrameworkPlan, assemble_framework};
pub use plan::{
    BundleIdentity, BundlePlan, InfoPlist, PlatformBundlePlan, REQUIRED_INFO_PLIST_KEYS,
    bundle_plans_per_platform,
};
pub use platform::{
    BundleLayout, PlatformBundlePolicy, companion_install_dir, default_targeted_device_family,
    device_capabilities_arch, dt_platform_name, parse_device_family, supported_platforms_key,
};
pub use plist::{PlistEntry, parse_info_plist_xml};
pub use product::{LoadableBundleLink, cli_info_plist_section, loadable_bundle_link};
pub use stdlib::{StdlibDecision, stdlib_decision};
pub use xcframework::{
    XcFrameworkOutput, XcFrameworkPlan, XcSlice, create_xcframework, included_platforms,
    info_plist_xml, select_slice, slice_plist_entry, swiftpm_checksum, verify_swiftinterfaces,
    zip_xcframework,
};
