//! The `SwiftPM` seam for `hobereau` (milestones/HM-21.md,
//! milestones/HM-22.md, milestones/HM-23.md, milestones/HM-50.md,
//! docs/ARCHITECTURE.md §A.5 importer lane): the declarative
//! `Package.swift` subset parser that parses with zero subprocess calls
//! (HM-21 A1), the `swift package dump-package` fallback driven through
//! the [`hbr_exec::ToolDriver`] seam with a scrubbed env and cached by
//! (manifest digest, toolchain fingerprint) (HM-21 A2), unsupported
//! constructs named with their [`hbr_diag::Span`] (HM-21 A3), the typed
//! [`PackageDescription`] serde model for the dumped JSON, the lowering
//! of the target graph into [`hbr_model::Target`]s, the HM-22 resolution
//! seam: `Package.resolved` v1/v2/v3 pins in one model, git fetch
//! through the [`hbr_exec::ToolDriver`] seam into `<cache>/repos`, the
//! verified checkout revision (A1) and the digest-keyed fetch skip (A3),
//! the HM-23 lowering: on-disk source discovery (A2), resource bundles
//! with `Bundle.module` accessors (A1), synthesized C module maps (A3)
//! and the settings lowering under the tools-version gates (A4), and the
//! HM-50 binary lane: remote `.binaryTarget` archives verified against
//! their declared SHA-256 checksum before use and cached in
//! [`hbr_cas::CasStore`], `XCFramework` `Info.plist` slice selection by
//! platform, arch and simulator/catalyst variant, and the package-traits
//! activation (SE-0450) that enables and disables dependencies, and the
//! HM-53 plugin lane: the typed `PluginInput`/`PluginOutput` wire
//! protocol with its unsupported-API-version gate (A3), the sandboxed
//! build-tool plugin run under the HM-52 trust model (A2) and the
//! digest-keyed plugin action cache (A4).
//!
//! The DAG (§A.5) gives this crate `hbr-diag`, `hbr-model`,
//! `hbr-toolchain`, `hbr-cas` and `hbr-exec`; the `ToolDriver` trait
//! lives in `hbr-exec`, and the toolchain fingerprint that completes the
//! cache key comes from `hbr-toolchain` (HM-16). The HM-53 plugin run
//! adds `hbr-trust`: the sandbox policy and violation scan are HM-52's
//! declared-mode machinery, and the edge is reported in the PR drift
//! section (§A.5 lists no hbr-swiftpm → hbr-trust edge; the docs
//! milestone is the follow-up).

#![deny(missing_docs)]

mod binary;
mod config;
mod discover;
mod dump;
mod error;
mod fetch;
mod load;
mod lower;
mod manifest;
mod plugin;
mod resolve;
mod resolved;
mod tools_version;
mod traits;
mod version;
mod xcframework;

pub use binary::{
    ArtifactLedger, ArtifactRecord, ArtifactResolution, BinaryArtifact, binary_artifact_digest,
    locate_xcframework, resolve_binary_artifacts,
};
pub use config::{
    MirrorRule, MirrorsConfig, Netrc, NetrcCredential, host_of, registry_identity,
    registry_listing_url,
};
pub use discover::DiscoveredResource;
pub use dump::{
    DescriptionCondition, DescriptionDependency, DescriptionDependencyEntry, DescriptionPlatform,
    DescriptionProduct, DescriptionProductType, DescriptionResource, DescriptionSetting,
    DescriptionTarget, DescriptionToolsVersion, DumpCache, DumpCacheKey, PackageDescription,
    load_package, manifest_digest,
};
pub use error::{SwiftpmError, SwiftpmResult};
pub use fetch::{
    CheckoutLedger, CheckoutRecord, Resolution, ResolvedDependency, checkout_digest,
    resolve_checkouts, resolve_transitive_checkouts,
};
pub use load::{LoadedManifest, ManifestSource, load_manifest};
pub use lower::{
    ClangResourceAccessor, LoweredPackage, ModuleMap, ResourceBundle, clang_resource_accessor,
    lower_package, lower_package_at, resource_accessor, synthesized_module_map,
};
pub use manifest::{
    BinaryLocation, DependencyCondition, DependencyDecl, DependencyRequirementKind, MANIFEST_FILE,
    PackageManifest, PlatformDecl, PluginCapability, PluginUsage, ProductDecl, ProductKind,
    ResourceDecl, ResourceRule, SettingEntry, TargetDecl, TargetDependency, TargetKind, TraitDecl,
    TraitSelection, UnsupportedReason, parse_manifest,
};
pub use plugin::{
    PLUGIN_API_VERSION, PluginBuildCommand, PluginCommandRecord, PluginDiagnostic,
    PluginDiagnosticSeverity, PluginExecutable, PluginInput, PluginOutput, PluginPhasePlan,
    PluginRunOutcome, PluginRunRecord, PluginRunSpec, compile_plugin_script, parse_plugin_output,
    plugin_input_json, plugin_phase, plugin_sandbox_policy, run_build_tool_plugin,
};
pub use resolve::{
    ConflictDerivation, ConflictLink, ConstraintSource, DependencyRequest, Interval, PackageIndex,
    PackageSelection, RegistryRelease, ResolutionPlan, ResolveOptions, VersionRequirement,
    parse_ls_remote_branch, parse_ls_remote_tags, registry_release_listing, resolve_package_graph,
    resolve_versions,
};
pub use resolved::{PackageResolved, Pin, PinKind, ResolvedVersion, identity_for_url, origin_hash};
pub use traits::{
    DisabledDependency, EnabledDependency, TraitActivation, TraitRequest,
    resolve_trait_gated_dependencies,
};
pub use version::{PrereleaseToken, SemVer};
pub use xcframework::{AvailableLibrary, SliceDestination, XcFramework, XcVariant};
