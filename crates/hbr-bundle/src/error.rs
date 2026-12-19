//! The `hbr-bundle` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0801`…`HBR-0816`, docs/ARCHITECTURE.md §A.10, HM-29 + HM-47).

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
    /// `HBR-0811`: an Info.plist input (`INFOPLIST_FILE` or the phase-1
    /// reader input) is missing, unparsable or outside the subset.
    pub const PLIST_FILE_INVALID: u16 = 811;
    /// `HBR-0812`: the cached bundle (action manifest or its blobs) is
    /// unusable and the consult cannot proceed.
    pub const CACHE_UNUSABLE: u16 = 812;
    /// `HBR-0813`: an embed's recorded install name is not
    /// `@rpath`-prefixed or does not resolve against the installed
    /// layout (HM-47).
    pub const EMBED_INSTALL_NAME_UNRESOLVED: u16 = 813;
    /// `HBR-0814`: the embed source framework tree is missing or
    /// unreadable (HM-47).
    pub const EMBED_SOURCE_UNREADABLE: u16 = 814;
    /// `HBR-0815`: the swift-stdlib policy consult is invalid — an
    /// unknown platform or an unparsable deployment target (HM-47).
    pub const STDLIB_POLICY_INVALID: u16 = 815;
    /// `HBR-0816`: a `SwiftPM` resource-bundle directory is not a
    /// repo-relative `.bundle` token (HM-47).
    pub const RESOURCE_BUNDLE_INVALID: u16 = 816;
    /// `HBR-0817`: a watch companion bundle is invalid — the wrong host
    /// platform, product or nesting (HM-67).
    pub const COMPANION_INVALID: u16 = 817;
    /// `HBR-0818`: a `TARGETED_DEVICE_FAMILY` value is not a
    /// comma-separated integer list (HM-67).
    pub const DEVICE_FAMILY_INVALID: u16 = 818;
    /// `HBR-0819`: a back-deployment dylib path is not a repo-relative
    /// `.dylib` token (HM-67).
    pub const BACKDEPLOY_DYLIB_INVALID: u16 = 819;
    /// `HBR-0828`: two per-platform bundle plans collide on the same
    /// output location (HM-71 A2).
    pub const PLATFORM_PLAN_COLLISION: u16 = 828;
    /// `HBR-0829`: the Catalyst version map is incomplete — no SDK-data
    /// row for the target's iOS deployment minimum (HM-71 A3).
    pub const CATALYST_VERSION_MAP_INCOMPLETE: u16 = 829;
    /// `HBR-0820`: an embedded extension bundle is invalid — the wrong
    /// host or extension product, a platform mismatch or a nested embed
    /// (HM-68).
    pub const EXTENSION_INVALID: u16 = 820;
    /// `HBR-0821`: an extension point is not in the catalog (the HM-68
    /// canary — unknown points refuse, never guess).
    pub const EXTENSION_POINT_UNKNOWN: u16 = 821;
    /// `HBR-0822`: an embedded bundle's `CFBundleIdentifier` is not
    /// prefixed by the host's (HM-68 A2).
    pub const IDENTIFIER_PREFIX_INVALID: u16 = 822;
    /// `HBR-0823`: an embedded App Clip is invalid — the wrong host
    /// platform, product, or a second App Clip slot (HM-68).
    pub const APP_CLIP_INVALID: u16 = 823;
    /// `HBR-0824`: an embedded XPC service is invalid — the wrong host
    /// platform or product (HM-68).
    pub const XPC_SERVICE_INVALID: u16 = 824;
    /// `HBR-0825`: an `XCFramework` plan is structurally invalid — an
    /// empty name, a non-token library path, an unknown platform or a
    /// duplicate (platform, variant) slot (HM-69).
    pub const XCFRAMEWORK_INVALID: u16 = 825;
    /// `HBR-0826`: a declared `swiftinterface` is missing, unreadable or
    /// marker-less — the library-evolution verify failed (HM-69 A2).
    pub const SWIFT_INTERFACE_INVALID: u16 = 826;
    /// `HBR-0827`: no xcframework slice matches the requested
    /// platform/arch/variant (HM-69 A4).
    pub const SLICE_NOT_FOUND: u16 = 827;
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
    /// The bundle state key could not be built (§A.6 preimage violation).
    #[error("bundle state key is invalid: {detail}")]
    KeyInvalid {
        /// Why the key preimage was rejected.
        detail: String,
    },
    /// An Info.plist input is missing, unparsable or outside the phase-1
    /// subset (`INFOPLIST_FILE` handling).
    #[error("the Info.plist input is invalid: {detail}")]
    PlistFileInvalid {
        /// The repo-relative file the input was read from (or the
        /// reader-internal attribution when the caller has no path).
        path: String,
        /// What is wrong with the file.
        detail: String,
    },
    /// The cached bundle is unusable: the stored action manifest or one
    /// of its content blobs failed to read back.
    #[error("the cached bundle is unusable: {detail}")]
    CacheUnusable {
        /// The underlying cache/read failure text.
        detail: String,
    },
    /// An embed's recorded install name is not `@rpath`-prefixed or does
    /// not resolve against the installed layout (HM-47, fail-closed: the
    /// synthesized rpath would leave the dylib unresolved at load time).
    #[error("embed install name is unresolved: {detail}")]
    EmbedInstallNameUnresolved {
        /// What is wrong with the install name.
        detail: String,
    },
    /// The embed source framework tree is missing or unreadable (HM-47).
    #[error("the embed source framework is unreadable: {detail}")]
    EmbedSourceUnreadable {
        /// The repo-relative source token that could not be read.
        path: String,
        /// What is wrong with the source tree.
        detail: String,
    },
    /// The swift-stdlib policy consult is invalid: an unknown platform
    /// or an unparsable deployment target (HM-47, fail-closed).
    #[error("the swift-stdlib policy is invalid: {detail}")]
    StdlibPolicyInvalid {
        /// What the policy consult rejected.
        detail: String,
    },
    /// A `SwiftPM` resource-bundle directory is not a repo-relative
    /// `.bundle` token (HM-47).
    #[error("the SwiftPM resource bundle is invalid: {detail}")]
    ResourceBundleInvalid {
        /// What is wrong with the bundle directory.
        detail: String,
    },
    /// A watch companion bundle is invalid: the wrong host platform, the
    /// wrong companion platform/product, or a nested companion (HM-67,
    /// fail-closed).
    #[error("the watch companion bundle is invalid: {detail}")]
    CompanionInvalid {
        /// What is wrong with the companion plan.
        detail: String,
    },
    /// A `TARGETED_DEVICE_FAMILY` value is not a comma-separated integer
    /// list (HM-67, fail-closed).
    #[error("TARGETED_DEVICE_FAMILY is invalid: {detail}")]
    DeviceFamilyInvalid {
        /// What is wrong with the setting value.
        detail: String,
    },
    /// A back-deployment dylib path is not a repo-relative `.dylib`
    /// token (HM-67, fail-closed).
    #[error("the back-deployment dylib is invalid: {detail}")]
    BackdeployDylibInvalid {
        /// What is wrong with the dylib path.
        detail: String,
    },
    /// An embedded extension bundle is invalid: the wrong host or
    /// extension product, a platform mismatch, or a nested embed (HM-68,
    /// fail-closed).
    #[error("the embedded extension bundle is invalid: {detail}")]
    ExtensionInvalid {
        /// What is wrong with the embed.
        detail: String,
    },
    /// An extension point is not in the catalog (HM-68 canary,
    /// fail-closed: unknown points never guess).
    #[error("the extension point is unknown: {detail}")]
    ExtensionPointUnknown {
        /// The identifier the catalog refused.
        detail: String,
    },
    /// An embedded bundle's `CFBundleIdentifier` is not prefixed by the
    /// host's (HM-68 A2, fail-closed).
    #[error("the embedded bundle identifier is not prefixed by the host's: {detail}")]
    IdentifierPrefixInvalid {
        /// What is wrong with the identifier pair.
        detail: String,
    },
    /// An embedded App Clip is invalid: the wrong host platform or
    /// product, or a second App Clip slot (HM-68, fail-closed).
    #[error("the embedded App Clip is invalid: {detail}")]
    AppClipInvalid {
        /// What is wrong with the clip embed.
        detail: String,
    },
    /// An embedded XPC service is invalid: the wrong host platform or
    /// product (HM-68, fail-closed).
    #[error("the embedded XPC service is invalid: {detail}")]
    XpcServiceInvalid {
        /// What is wrong with the service embed.
        detail: String,
    },
    /// An `XCFramework` plan is structurally invalid (HM-69, fail-closed).
    #[error("the XCFramework plan is invalid: {detail}")]
    XcFrameworkInvalid {
        /// What is wrong with the plan.
        detail: String,
    },
    /// A declared `swiftinterface` is missing, unreadable or marker-less
    /// (HM-69 A2, fail-closed).
    #[error("the swiftinterface is invalid: {detail}")]
    SwiftInterfaceInvalid {
        /// What the evolution verify rejected.
        detail: String,
    },
    /// No xcframework slice matches the requested platform/arch/variant
    /// (HM-69 A4, fail-closed).
    #[error("no xcframework slice matches the request: {detail}")]
    SliceNotFound {
        /// What the selection consult could not resolve.
        detail: String,
    },
    /// `HBR-0828`: two per-platform bundle plans derive the same output
    /// location — a collision the multi-platform planner refuses (HM-71
    /// A2; fail closed, never a merged guess).
    #[error("the per-platform bundle plan collides: {detail}")]
    PlatformPlanCollision {
        /// What collided (the plans' platforms and the shared location).
        detail: String,
    },
    /// `HBR-0829`: the Catalyst version map is incomplete — no map was
    /// supplied or the SDK-supplied map carries no row for the target's
    /// iOS deployment minimum, so the plan's `LSMinimumSystemVersion`
    /// has no SDK-data answer (HM-71 A3; fail closed, never a constant).
    #[error("the Catalyst version map is incomplete: {detail}")]
    CatalystVersionMapIncomplete {
        /// What the consult could not resolve.
        detail: String,
    },
}

impl BundleError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0801` invalid plan, `HBR-0802` missing required Info.plist
    /// keys, `HBR-0803` assembly failure, `HBR-0804` product not
    /// bundle-shaped, `HBR-0805` unreadable tree, `HBR-0806` invalid key,
    /// `HBR-0811` invalid Info.plist input, `HBR-0812` unusable cache,
    /// `HBR-0813` unresolved embed install name, `HBR-0814` unreadable
    /// embed source, `HBR-0815` invalid stdlib policy, `HBR-0816`
    /// invalid resource bundle.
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
                 and skip bundle assembly (HM-29)",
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
                 non-whitelisted inputs (A.6)",
                detail.clone(),
            ),
            BundleError::PlistFileInvalid { path, detail } => (
                codes::PLIST_FILE_INVALID,
                format!("the Info.plist input is invalid: {detail}"),
                "INFOPLIST_FILE must be a repo-relative plist carrying the phase-1 subset (a \
                 top-level dict of string, integer, boolean, string-array, integer-array and \
                 dict values); data, dates and reals are refused until their owning milestone \
                 teaches the reader; check the file exists at the workspace root",
                format!("{path}: {detail}"),
            ),
            BundleError::CacheUnusable { detail } => (
                codes::CACHE_UNUSABLE,
                format!("the cached bundle is unusable: {detail}"),
                "the stored action manifest or its content blobs failed to read back \
                 (HBR-0110/0111/0109/0103); re-run the build — the bundle consult misses and \
                 re-assembles, and the unusable entry is replaced on the next store",
                detail.clone(),
            ),
            other => {
                return Self::hm47_diagnostic(other)
                    .or_else(|| Self::hm67_diagnostic(other))
                    .or_else(|| Self::hm68_diagnostic(other))
                    .or_else(|| Self::hm69_diagnostic(other))
                    .or_else(|| Self::hm71_diagnostic(other))
                    .map_or_else(
                        || unreachable!("every variant maps to a registered code"),
                        |(code, message, remediation, detail)| {
                            Diagnostic::new(Code::new(code), message, remediation)
                                .with_context("origin", "hbr-bundle")
                                .with_context("detail", detail)
                        },
                    );
            }
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-bundle")
            .with_context("detail", detail)
    }

    /// The HM-47 embed/stdlib/resource-bundle arms of the diagnostic
    /// mapping (split out of [`BundleError::diagnostic`] to keep every
    /// mapping function readable).
    fn hm47_diagnostic(error: &BundleError) -> Option<(u16, String, &'static str, String)> {
        let (code, message, remediation, detail) = match error {
            BundleError::EmbedInstallNameUnresolved { detail } => (
                codes::EMBED_INSTALL_NAME_UNRESOLVED,
                format!("embed install name is unresolved: {detail}"),
                "the recorded install name must be @rpath-prefixed and its subpath must \
                 match the installed layout (the framework directory name plus the binary's \
                 top-level path) so the synthesized @executable_path rpath resolves it; \
                 record the -install_name the link stage ran with (HM-27)",
                detail.clone(),
            ),
            BundleError::EmbedSourceUnreadable { path, detail } => (
                codes::EMBED_SOURCE_UNREADABLE,
                format!("the embed source framework is unreadable: {detail}"),
                "assemble the framework first (assemble_framework) so it exists at its \
                 repo-relative token under the workspace root; the embed copies the \
                 assembled tree, never the raw product",
                format!("{path}: {detail}"),
            ),
            BundleError::StdlibPolicyInvalid { detail } => (
                codes::STDLIB_POLICY_INVALID,
                format!("the swift-stdlib policy is invalid: {detail}"),
                "the platform must be a canonical Apple platform name (macos, ios, tvos, \
                 watchos, visionos) and the deployment target a dotted numeric version; \
                 extend the policy table through a docs milestone when a new platform \
                 arrives",
                detail.clone(),
            ),
            BundleError::ResourceBundleInvalid { detail } => (
                codes::RESOURCE_BUNDLE_INVALID,
                format!("the SwiftPM resource bundle is invalid: {detail}"),
                "a resource bundle must be a repo-relative directory ending in .bundle (the \
                 <Pkg>_<Target>.bundle SwiftPM record); assemble it before bundling so the \
                 whole directory installs into Contents/Resources",
                detail.clone(),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }

    /// The HM-71 multi-platform arms of the diagnostic mapping (the
    /// per-platform collision refusal and the Catalyst version-map
    /// consult; the registry block continues the bundle allocation at
    /// 0828..0829).
    fn hm71_diagnostic(error: &BundleError) -> Option<(u16, String, &'static str, String)> {
        let (code, message, remediation, detail) = match error {
            BundleError::PlatformPlanCollision { detail } => (
                codes::PLATFORM_PLAN_COLLISION,
                format!("the per-platform bundle plan collides: {detail}"),
                "a multi-platform target plans one bundle per supported platform with \
                 distinct build dirs; check the platforms list and the planner's build-dir \
                 derivation so no two products share a location (HM-71 A2)",
                detail.clone(),
            ),
            BundleError::CatalystVersionMapIncomplete { detail } => (
                codes::CATALYST_VERSION_MAP_INCOMPLETE,
                format!("the Catalyst version map is incomplete: {detail}"),
                "supply the SDK-probed Catalyst version map (the iOS-to-macOS pairs the \
                 SDK records) covering the target's iOS deployment minimum; the plan \
                 never guesses LSMinimumSystemVersion from constants (HM-71 A3)",
                detail.clone(),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }

    /// The HM-67 platform-policy arms of the diagnostic mapping (the
    /// companion, device-family and back-deploy refusals; the registry
    /// block amendment continues the bundle allocation at 0817..0819 —
    /// the HM-07/HM-29 boundary-amendment precedent).
    fn hm67_diagnostic(error: &BundleError) -> Option<(u16, String, &'static str, String)> {
        let (code, message, remediation, detail) = match error {
            BundleError::CompanionInvalid { detail } => (
                codes::COMPANION_INVALID,
                format!("the watch companion bundle is invalid: {detail}"),
                "a watch companion embeds only into an iOS application host, as an \
                 Application-shaped watchOS bundle with no companion of its own; assemble \
                 the watch app as a flat watchOS bundle first (HM-67)",
                detail.clone(),
            ),
            BundleError::DeviceFamilyInvalid { detail } => (
                codes::DEVICE_FAMILY_INVALID,
                format!("TARGETED_DEVICE_FAMILY is invalid: {detail}"),
                "TARGETED_DEVICE_FAMILY must be a comma-separated list of integers (the \
                 Xcode spelling, e.g. \"1,2\"; 1 iPhone, 2 iPad, 3 Apple TV, 4 Apple \
                 Watch, 6 Apple Vision Pro); fix the setting or drop it to use the \
                 platform default",
                detail.clone(),
            ),
            BundleError::BackdeployDylibInvalid { detail } => (
                codes::BACKDEPLOY_DYLIB_INVALID,
                format!("the back-deployment dylib is invalid: {detail}"),
                "a back-deployment Swift library must be a repo-relative .dylib token (the \
                 staged toolchain dylib, e.g. build/libswift_Concurrency.dylib); stage the \
                 dylib into the worktree before planning the bundle (HM-67)",
                detail.clone(),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }

    /// The HM-68 extension arms of the diagnostic mapping (the embed
    /// refusals, the catalog canary and the identifier prefix rule; the
    /// registry block amendment continues the bundle allocation at
    /// 0820..0824 — the HM-07/HM-29/HM-67 boundary-amendment precedent).
    fn hm68_diagnostic(error: &BundleError) -> Option<(u16, String, &'static str, String)> {
        let (code, message, remediation, detail) = match error {
            BundleError::ExtensionInvalid { detail } => (
                codes::EXTENSION_INVALID,
                format!("the embedded extension bundle is invalid: {detail}"),
                "an extension embeds only into an application host on the same platform, as \
                 an AppExtension-shaped .appex bundle carrying no embeds of its own; \
                 assemble the extension plan first and give it an extension point (HM-68)",
                detail.clone(),
            ),
            BundleError::ExtensionPointUnknown { detail } => (
                codes::EXTENSION_POINT_UNKNOWN,
                format!("the extension point is unknown: {detail}"),
                "use one of the catalog's NSExtensionPointIdentifier spellings (see \
                 hbr-bundle's extension module); a new Apple extension point enters the \
                 catalog append-only through a docs milestone, never as a guessed row",
                detail.clone(),
            ),
            BundleError::IdentifierPrefixInvalid { detail } => (
                codes::IDENTIFIER_PREFIX_INVALID,
                format!("the embedded bundle identifier is not prefixed by the host's: {detail}"),
                "give the embedded bundle a CFBundleIdentifier that starts with the \
                 host's identifier plus a dot-separated suffix (the host \
                 dev.example.app embeds dev.example.app.widget); check the \
                 PRODUCT_BUNDLE_IDENTIFIER settings of the host and the embed",
                detail.clone(),
            ),
            BundleError::AppClipInvalid { detail } => (
                codes::APP_CLIP_INVALID,
                format!("the embedded App Clip is invalid: {detail}"),
                "an App Clip embeds only into an iOS application host, as an \
                 Application-shaped iOS bundle carrying no embeds of its own, one slot \
                 per app; plan the clip with its own target and prefix its identifier \
                 with the host's (HM-68)",
                detail.clone(),
            ),
            BundleError::XpcServiceInvalid { detail } => (
                codes::XPC_SERVICE_INVALID,
                format!("the embedded XPC service is invalid: {detail}"),
                "an XPC service embeds only into an application host on the same \
                 platform, as a Bundle-shaped service bundle; plan the service target \
                 first and install it through with_xpc_service (HM-68)",
                detail.clone(),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }

    /// The HM-69 xcframework arms of the diagnostic mapping (the plan
    /// refusals, the evolution verify and the selection consult; the
    /// registry block amendment continues the bundle allocation at
    /// 0825..0827 — the boundary-amendment precedent).
    fn hm69_diagnostic(error: &BundleError) -> Option<(u16, String, &'static str, String)> {
        let (code, message, remediation, detail) = match error {
            BundleError::XcFrameworkInvalid { detail } => (
                codes::XCFRAMEWORK_INVALID,
                format!("the XCFramework plan is invalid: {detail}"),
                "every slice must carry a repo-relative library path, a canonical platform, \
                 at least one architecture and a unique (platform, variant) slot, and the \
                 framework name must be non-empty; assemble each slice's library first \
                 (HM-69)",
                detail.clone(),
            ),
            BundleError::SwiftInterfaceInvalid { detail } => (
                codes::SWIFT_INTERFACE_INVALID,
                format!("the swiftinterface is invalid: {detail}"),
                "a library-evolution slice must declare a swiftinterface the evolution \
                 build emitted (carrying the // swift-module- marker header); re-run the \
                 swift compile with library evolution enabled before the xcframework stage \
                 (HM-69)",
                detail.clone(),
            ),
            BundleError::SliceNotFound { detail } => (
                codes::SLICE_NOT_FOUND,
                format!("no xcframework slice matches the request: {detail}"),
                "consume a platform the xcframework includes (the AvailableLibraries \
                 entries list the SupportedPlatform, SupportedArchitectures and Variant \
                 slots); create the xcframework with the missing platform's slice first \
                 (HM-69)",
                detail.clone(),
            ),
            _ => return None,
        };
        Some((code, message, remediation, detail))
    }
}

/// Convenience alias for `hbr-bundle` results.
pub type BundleResult<T> = Result<T, BundleError>;

#[cfg(test)]
mod tests {
    use super::*;

    /// Asserts every `(error, code)` pair maps through
    /// [`BundleError::diagnostic`] to its registered registry code.
    fn assert_codes(cases: &[(BundleError, &str)]) {
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), *code);
        }
    }

    #[test]
    fn the_phase1_variants_map_to_their_registered_codes() {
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
        assert_codes(&cases);
        // A2: the missing-keys diagnostic lists every key in one message.
        let missing = BundleError::MissingInfoPlistKeys {
            keys: vec!["CFBundleName".to_owned(), "CFBundleVersion".to_owned()],
        };
        let message = missing.diagnostic().message().to_owned();
        assert!(message.contains("CFBundleName") && message.contains("CFBundleVersion"));
    }

    #[test]
    fn the_hm47_and_hm67_variants_map_to_their_registered_codes() {
        let cases = [
            (
                BundleError::PlistFileInvalid {
                    path: "Sources/HelloApp/Info.plist".to_owned(),
                    detail: "nested dicts are outside the phase-1 subset".to_owned(),
                },
                "HBR-0811",
            ),
            (
                BundleError::CacheUnusable {
                    detail: "blob missing".to_owned(),
                },
                "HBR-0812",
            ),
            (
                BundleError::EmbedInstallNameUnresolved {
                    detail: "absolute".to_owned(),
                },
                "HBR-0813",
            ),
            (
                BundleError::EmbedSourceUnreadable {
                    path: "build/FruitKit.framework".to_owned(),
                    detail: "missing".to_owned(),
                },
                "HBR-0814",
            ),
            (
                BundleError::StdlibPolicyInvalid {
                    detail: "unknown platform".to_owned(),
                },
                "HBR-0815",
            ),
            (
                BundleError::ResourceBundleInvalid {
                    detail: "not a .bundle dir".to_owned(),
                },
                "HBR-0816",
            ),
            (
                BundleError::CompanionInvalid {
                    detail: "wrong host".to_owned(),
                },
                "HBR-0817",
            ),
            (
                BundleError::DeviceFamilyInvalid {
                    detail: "not a list".to_owned(),
                },
                "HBR-0818",
            ),
            (
                BundleError::BackdeployDylibInvalid {
                    detail: "absolute".to_owned(),
                },
                "HBR-0819",
            ),
            (
                BundleError::XcFrameworkInvalid {
                    detail: "empty".to_owned(),
                },
                "HBR-0825",
            ),
            (
                BundleError::SwiftInterfaceInvalid {
                    detail: "missing".to_owned(),
                },
                "HBR-0826",
            ),
            (
                BundleError::SliceNotFound {
                    detail: "watchos".to_owned(),
                },
                "HBR-0827",
            ),
            (
                BundleError::PlatformPlanCollision {
                    detail: "build/ios".to_owned(),
                },
                "HBR-0828",
            ),
            (
                BundleError::CatalystVersionMapIncomplete {
                    detail: "14.0".to_owned(),
                },
                "HBR-0829",
            ),
        ];
        assert_codes(&cases);
    }
}
