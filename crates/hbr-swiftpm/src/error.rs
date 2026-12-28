//! The `hbr-swiftpm` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0501`…`HBR-0529`, docs/ARCHITECTURE.md §A.10).

use hbr_diag::{Code, Diagnostic};

use crate::manifest::UnsupportedReason;
use crate::plugin::PLUGIN_API_VERSION;

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0501`: `Package.swift` could not be read.
    pub const MANIFEST_UNREADABLE: u16 = 501;
    /// `HBR-0502`: unpinned remote dependency (A2: fail closed).
    pub const UNPINNED_REMOTE: u16 = 502;
    /// `HBR-0503`: `Package.resolved` is invalid.
    pub const RESOLVED_INVALID: u16 = 503;
    /// `HBR-0504`: the `dump-package` subprocess failed.
    pub const DUMP_FAILED: u16 = 504;
    /// `HBR-0505`: the `dump-package` output does not match the schema.
    pub const DUMP_OUTPUT_INVALID: u16 = 505;
    /// `HBR-0506`: the package target graph is invalid.
    pub const TARGET_GRAPH_INVALID: u16 = 506;
    /// `HBR-0507`: the manifest is outside the declarative subset (HM-21
    /// A3: construct + span).
    pub const MANIFEST_UNSUPPORTED: u16 = 507;
    /// `HBR-0508`: a remote dependency has no usable pin during
    /// resolution (HM-22 A2: fail closed, fix names `hobereau resolve`).
    pub const RESOLVE_DEPENDENCY_UNPINNED: u16 = 508;
    /// `HBR-0509`: a registry-backed pin cannot be fetched by git (HM-22
    /// fence: no registry before HM-51).
    pub const REGISTRY_PIN_UNSUPPORTED: u16 = 509;
    /// `HBR-0510`: the git fetch/clone subprocess failed.
    pub const FETCH_FAILED: u16 = 510;
    /// `HBR-0511`: the checkout revision does not equal the pin (HM-22
    /// A1 verification).
    pub const CHECKOUT_REVISION_MISMATCH: u16 = 511;
    /// `HBR-0512`: the `Package.resolved` v3 `originHash` does not match
    /// the manifest dependency set (HM-22 scope: mismatch warns).
    pub const ORIGIN_HASH_MISMATCH: u16 = 512;
    /// `HBR-0513`: source discovery failed — no target sources under the
    /// declared path or a predefined root, or mixed-language sources
    /// (HM-23 A2; mixed-language stays fenced until HM-43).
    pub const SOURCE_DISCOVERY_FAILED: u16 = 513;
    /// `HBR-0514`: a settings member requires a newer tools version than
    /// the manifest declares (HM-23 A4: never silently apply).
    pub const TOOLS_VERSION_GATE: u16 = 514;
    /// `HBR-0515`: a settings member is outside the phase-1 settings
    /// mapping (HM-23 scope: fail closed, never dropped).
    pub const SETTINGS_MEMBER_UNSUPPORTED: u16 = 515;
    /// `HBR-0516`: one file is covered by two resource rules (HM-23 A1:
    /// nested declarations inside a declared directory).
    pub const RESOURCE_RULE_DUPLICATE: u16 = 516;
    /// `HBR-0517`: a downloaded binary target archive does not hash to
    /// its declared SHA-256 checksum (HM-50 A1: refuse, extract nothing).
    pub const BINARY_CHECKSUM_MISMATCH: u16 = 517;
    /// `HBR-0518`: a binary target artifact is unusable — a malformed
    /// checksum, a missing or mis-typed vendored path, or a failed
    /// download/extraction step (HM-50 A1).
    pub const BINARY_ARTIFACT_INVALID: u16 = 518;
    /// `HBR-0519`: an `XCFramework` `Info.plist` is missing, binary-form
    /// or outside the parsed XML-plist subset (HM-50 A2).
    pub const XCFRAMEWORK_PLIST_INVALID: u16 = 519;
    /// `HBR-0520`: no `XCFramework` slice matches the destination's
    /// platform, arch and variant (HM-50 A2).
    pub const XCFRAMEWORK_SLICE_MISSING: u16 = 520;
    /// `HBR-0521`: the traits declaration is invalid — duplicates,
    /// reserved names, or a requested/enabled name with no declaration
    /// (HM-50 A4).
    pub const TRAIT_DECL_INVALID: u16 = 521;
    /// `HBR-0522`: the `enabledTraits` composition graph has a cycle
    /// (HM-50 A4).
    pub const TRAIT_CYCLE: u16 = 522;
    /// `HBR-0523`: version resolution found no satisfying assignment;
    /// the derivation chain names every conflicting requirement (HM-51
    /// A2).
    pub const RESOLUTION_CONFLICT: u16 = 523;
    /// `HBR-0524`: a version requirement is unusable — unparsable
    /// version/range text, an unknown dump requirement kind, an
    /// ambiguous manifest requirement without its kind record, or a
    /// dependency manifest outside the declarative subset (HM-51).
    pub const REQUIREMENT_INVALID: u16 = 524;
    /// `HBR-0525`: the resolve-lane configuration is unusable — a
    /// mirrors.json or netrc file that does not parse, or an unknown
    /// mirrors schema version (HM-51 A4).
    pub const RESOLVE_CONFIG_INVALID: u16 = 525;
    /// `HBR-0526`: the plugin requires an API version outside the
    /// supported `1..=PLUGIN_API_VERSION` range; the diagnostic names
    /// the version the plugin required (HM-53 A3).
    pub const PLUGIN_API_UNSUPPORTED: u16 = 526;
    /// `HBR-0527`: the plugin's `PluginOutput` document does not match
    /// the protocol schema (HM-53).
    pub const PLUGIN_OUTPUT_INVALID: u16 = 527;
    /// `HBR-0528`: a plugin run (or compile) failed with a non-zero
    /// exit; the detail carries the stderr tail (HM-53).
    pub const PLUGIN_RUN_FAILED: u16 = 528;
    /// `HBR-0529`: a verified binary artifact's extracted layout is not
    /// consumable by the phase-1 binary lane — no `.xcframework` at the
    /// archive root, several, both an xcframework and an artifact bundle,
    /// or an artifact bundle (HM-55 `sparkle` corpus entry).
    pub const BINARY_ARTIFACT_LAYOUT_UNSUPPORTED: u16 = 529;
}

/// Errors raised by `hbr-swiftpm` loading and lowering. Every variant maps
/// to a registered HBR code via [`SwiftpmError::diagnostic`] (§8
/// convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SwiftpmError {
    /// `Package.swift` (or the package root) could not be read.
    #[error("Package.swift could not be read: {detail}")]
    ManifestUnreadable {
        /// The path and the underlying problem.
        detail: String,
    },
    /// A remote dependency has no pin in `Package.resolved` — phase 1
    /// fails closed on unpinned remote dependencies (A2).
    #[error("unpinned remote dependency: {detail}")]
    UnpinnedRemote {
        /// The dependency identity that lacks a pin.
        detail: String,
    },
    /// `Package.resolved` does not match the v1/v2 pin schema.
    #[error("Package.resolved is invalid: {detail}")]
    ResolvedInvalid {
        /// What is wrong with the resolved file.
        detail: String,
    },
    /// The `swift package dump-package` subprocess reported failure.
    #[error("dump-package failed: {detail}")]
    DumpFailed {
        /// The exit code and captured stderr.
        detail: String,
    },
    /// The `dump-package` JSON does not match the documented schema.
    #[error("dump-package output is invalid: {detail}")]
    DumpOutputInvalid {
        /// The missing or mis-shaped field.
        detail: String,
    },
    /// The target graph cannot lower: duplicate names, dangling
    /// dependencies, unknown platform tokens.
    #[error("package target graph is invalid: {detail}")]
    TargetGraphInvalid {
        /// The offending target, dependency or token.
        detail: String,
    },
    /// The manifest uses a construct outside the declarative subset —
    /// the construct and its span are named (HM-21 A3). The load path
    /// treats this as the fallback trigger, not a hard failure.
    #[error("Package.swift is outside the declarative subset: {reason}")]
    ManifestUnsupported {
        /// The construct, its span and the why.
        reason: UnsupportedReason,
    },
    /// A remote dependency has no usable pin at resolution time (HM-22
    /// A2): no pin, a pin without a revision, or a version-only pin that
    /// phase 1 cannot resolve (HM-51 owns version solving).
    #[error("dependency is not pinned: {detail}")]
    DependencyUnpinned {
        /// The dependency identity and why its pin is not usable.
        detail: String,
    },
    /// The matching pin is registry-backed: there is no git location to
    /// fetch and the registry lane is fenced until HM-51.
    #[error("registry-backed pin is unsupported: {detail}")]
    RegistryPinUnsupported {
        /// The dependency identity that carries the registry pin.
        detail: String,
    },
    /// The git fetch/clone subprocess failed (HM-22 A3: fetch is the only
    /// network I/O and runs through the
    /// [`ToolDriver`](hbr_exec::ToolDriver) seam).
    #[error("dependency fetch failed: {detail}")]
    FetchFailed {
        /// The failing argv, exit code and captured stderr.
        detail: String,
    },
    /// The verified checkout does not sit at the pinned revision (HM-22
    /// A1): the immutable-checkout contract is broken.
    #[error("checkout revision does not match the pin: {detail}")]
    CheckoutRevisionMismatch {
        /// The pin and the observed checkout revision.
        detail: String,
    },
    /// The `Package.resolved` v3 `originHash` does not match the manifest
    /// dependency set (HM-22 scope: "originHash mismatch warns"). Never
    /// returned on the `Result` path:
    /// [`PackageResolved::check_origin_hash`](crate::resolved::PackageResolved::check_origin_hash)
    /// surfaces it as a warning diagnostic.
    #[error("Package.resolved origin hash does not match the manifest: {detail}")]
    OriginHashMismatch {
        /// The stored and recomputed hashes.
        detail: String,
    },
    /// Source discovery cannot produce a target source list (HM-23 A2): no
    /// sources under the declared path or any predefined root, an invalid
    /// declared path, or mixed Swift and C-family sources (fenced until
    /// HM-43).
    #[error("source discovery failed: {detail}")]
    SourceDiscovery {
        /// The offending target and why discovery stopped.
        detail: String,
    },
    /// A settings member requires a newer tools version than the manifest
    /// declares (HM-23 A4): the setting is diagnosed, never silently
    /// applied.
    #[error("settings member is newer than the declared tools version: {detail}")]
    ToolsVersionGate {
        /// The member, its minimum tools version and the declared one.
        detail: String,
    },
    /// A settings member has no phase-1 mapping into the model settings
    /// (HM-23 scope). Fails closed: unsupported members are never dropped.
    #[error("settings member is outside the phase-1 mapping: {detail}")]
    SettingsMemberUnsupported {
        /// The member and its tool array.
        detail: String,
    },
    /// One file is covered by two resource rules (HM-23): a declaration
    /// nested inside an already-declared directory.
    #[error("duplicate resource rule: {detail}")]
    ResourceRuleDuplicate {
        /// The file and the two rules covering it.
        detail: String,
    },
    /// A downloaded binary target archive does not hash to its declared
    /// SHA-256 checksum (HM-50 A1): the mismatch is refused and nothing
    /// is extracted.
    #[error("binary target checksum mismatch: {detail}")]
    BinaryChecksumMismatch {
        /// The target, its URL, and the declared vs observed digests.
        detail: String,
    },
    /// A binary target artifact is unusable (HM-50 A1): a checksum that
    /// is not 64 hexadecimal SHA-256 characters, a vendored `path:` that
    /// is not an existing `.xcframework`, or a failed download or
    /// extraction step.
    #[error("binary target artifact is invalid: {detail}")]
    BinaryArtifactInvalid {
        /// The target and what failed.
        detail: String,
    },
    /// An `XCFramework` `Info.plist` is missing, the binary-plist form, or
    /// outside the parsed XML-plist subset (HM-50 A2: fail closed).
    #[error("XCFramework Info.plist is invalid: {detail}")]
    XcFrameworkPlistInvalid {
        /// The file and the offending node or shape.
        detail: String,
    },
    /// No `XCFramework` slice matches the destination's platform, arch and
    /// variant (HM-50 A2).
    #[error("no XCFramework slice matches the destination: {detail}")]
    XcFrameworkSliceMissing {
        /// The destination and the available identifiers.
        detail: String,
    },
    /// A verified binary artifact's extracted layout is not consumable by
    /// the phase-1 binary lane (HM-55): no `.xcframework` at the archive
    /// root, several, both an xcframework and an artifact bundle, or an
    /// artifact bundle the lane does not consume yet.
    #[error("binary artifact layout is unsupported: {detail}")]
    BinaryArtifactLayoutUnsupported {
        /// The target and the observed layout.
        detail: String,
    },
    /// The traits declaration is invalid (HM-50 A4): a duplicate name, a
    /// reserved `default`/`defaults` name outside the `.default` member,
    /// or a requested/enabled name with no declaration.
    #[error("package traits declaration is invalid: {detail}")]
    TraitDeclInvalid {
        /// The offending trait name and why.
        detail: String,
    },
    /// The `enabledTraits` composition graph has a cycle (HM-50 A4):
    /// traits compose acyclically, so the cycle is a typed refusal.
    #[error("package trait graph has a cycle: {detail}")]
    TraitCycle {
        /// The cycle path.
        detail: String,
    },
    /// Version resolution found no assignment satisfying every
    /// requirement (HM-51 A2): the detail carries the derivation chain
    /// naming every conflicting requirement.
    #[error("version resolution found a conflict: {detail}")]
    ResolutionConflict {
        /// The rendered derivation chain.
        detail: String,
    },
    /// A version requirement is unusable (HM-51): an unparsable version
    /// or range, an unknown dump requirement kind, an ambiguous manifest
    /// requirement without its kind record, or a dependency manifest
    /// outside the declarative subset that resolution cannot see into.
    #[error("version requirement is invalid: {detail}")]
    RequirementInvalid {
        /// The offending requirement text and why it was refused.
        detail: String,
    },
    /// The resolve-lane configuration is unusable (HM-51 A4): a
    /// mirrors.json or netrc file that does not parse, or an unknown
    /// mirrors schema version.
    #[error("resolve configuration is invalid: {detail}")]
    ResolveConfigInvalid {
        /// The offending file and what is wrong with it.
        detail: String,
    },
    /// The plugin requires an API version outside the supported range —
    /// a newer protocol, or version 0 which is not a protocol (HM-53
    /// A3). The diagnostic names the version the plugin required.
    #[error("plugin API version {version} is unsupported")]
    PluginApiUnsupported {
        /// The API version the plugin required.
        version: u32,
    },
    /// The plugin's `PluginOutput` document does not match the protocol
    /// schema (HM-53): malformed JSON, a missing required field or a
    /// wrong-typed member.
    #[error("plugin output is invalid: {detail}")]
    PluginOutputInvalid {
        /// What does not match the schema.
        detail: String,
    },
    /// A plugin run (or compile) failed with a non-zero exit (HM-53):
    /// the detail carries the stderr tail. A recognizable sandbox
    /// refusal is [`SwiftpmError::PluginViolation`] instead.
    #[error("plugin {plugin} failed with exit {exit}: {detail}")]
    PluginRunFailed {
        /// The plugin target name.
        plugin: String,
        /// The child's exit status (`-1` when it never spawned).
        exit: i32,
        /// The stderr tail (or the spawn diagnostic).
        detail: String,
    },
    /// The plugin's declared sandbox surface is not a policy — an
    /// absolute or escaping path, an unusable work directory (HM-53).
    /// Reuses the trust model's `HBR-2806` (codes are never minted
    /// twice).
    #[error("plugin sandbox profile is refused: {detail}")]
    PluginProfileRefused {
        /// What the profile builder refused.
        detail: String,
    },
    /// A sandboxed plugin touched something undeclared and the run
    /// carries a recognizable sandbox refusal (HM-53). Reuses the trust
    /// model's `HBR-2802` (codes are never minted twice).
    #[error("plugin {plugin} violated the sandbox: {detail}")]
    PluginViolation {
        /// The plugin target name.
        plugin: String,
        /// The violation detail (the denied path where obtainable).
        detail: String,
    },
}

impl SwiftpmError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0501` unreadable manifest, `HBR-0502` unpinned remote,
    /// `HBR-0503` invalid resolved, `HBR-0504` dump failure, `HBR-0505`
    /// invalid dump output, `HBR-0506` invalid target graph, `HBR-0507`
    /// manifest outside the declarative subset (HM-21 A3), `HBR-0508`
    /// dependency not pinned at resolution (HM-22 A2), `HBR-0509`
    /// registry-backed pin unsupported (HM-22 fence), `HBR-0510` fetch
    /// failure, `HBR-0511` checkout revision mismatch (HM-22 A1),
    /// `HBR-0512` origin-hash mismatch (HM-22 scope: warns), `HBR-0513`
    /// source discovery failure (HM-23 A2), `HBR-0514` tools-version gate
    /// (HM-23 A4), `HBR-0515` settings member outside the phase-1 mapping,
    /// `HBR-0516` duplicate resource rule, `HBR-0517` binary checksum
    /// mismatch (HM-50 A1), `HBR-0518` binary artifact invalid (HM-50),
    /// `HBR-0519` `XCFramework` plist invalid (HM-50 A2), `HBR-0520` slice
    /// missing (HM-50 A2), `HBR-0521` traits declaration invalid (HM-50
    /// A4), `HBR-0522` trait cycle (HM-50 A4), `HBR-0523` resolution
    /// conflict (HM-51 A2), `HBR-0524` requirement invalid (HM-51),
    /// `HBR-0525` resolve configuration invalid (HM-51 A4), `HBR-0526`
    /// plugin API version unsupported (HM-53 A3), `HBR-0527` plugin
    /// output invalid (HM-53), `HBR-0528` plugin run failed (HM-53);
    /// the plugin profile/violation arms reuse the trust model's
    /// `HBR-2806`/`HBR-2802` (codes are never minted twice).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        // A3 (HM-53): the version-only variant carries no detail field;
        // the message itself names the version the plugin required.
        if let SwiftpmError::PluginApiUnsupported { version } = self {
            return Diagnostic::new(
                Code::new(codes::PLUGIN_API_UNSUPPORTED),
                format!(
                    "plugin API version {version} is unsupported: this build speaks versions \
                     1..={PLUGIN_API_VERSION}"
                ),
                "rebuild the plugin against the plugin API version this runner supports, or \
                 pin the plugin to a release that speaks it; the diagnostic names the version \
                 the plugin required",
            )
            .with_context("origin", "hbr-swiftpm")
            .with_context("detail", format!("plugin API version {version}"));
        }
        let (code, message, remediation, detail) = match self {
            SwiftpmError::ManifestUnreadable { detail } => (
                codes::MANIFEST_UNREADABLE,
                format!("Package.swift could not be read: {detail}"),
                "check that Package.swift exists at the package root and is readable",
                detail,
            ),
            SwiftpmError::UnpinnedRemote { detail } => (
                codes::UNPINNED_REMOTE,
                format!("unpinned remote dependency: {detail}"),
                "pin the dependency in Package.resolved (swift package resolve); phase 1 fails \
                 closed on unpinned remote dependencies",
                detail,
            ),
            SwiftpmError::ResolvedInvalid { detail } => (
                codes::RESOLVED_INVALID,
                format!("Package.resolved is invalid: {detail}"),
                "regenerate Package.resolved with swift package resolve; the file must be the \
                 v1 object.pins or v2 pins JSON schema",
                detail,
            ),
            SwiftpmError::DumpFailed { detail } => (
                codes::DUMP_FAILED,
                format!("dump-package failed: {detail}"),
                "the dump-package subprocess reported failure; check the manifest for syntax \
                 errors and that swift is on the scrubbed PATH",
                detail,
            ),
            SwiftpmError::DumpOutputInvalid { detail } => (
                codes::DUMP_OUTPUT_INVALID,
                format!("dump-package output is invalid: {detail}"),
                "the dump-package JSON does not match the documented schema; regenerate it \
                 with a current swift toolchain",
                detail,
            ),
            SwiftpmError::TargetGraphInvalid { detail } => (
                codes::TARGET_GRAPH_INVALID,
                format!("package target graph is invalid: {detail}"),
                "check for duplicate target names and dependencies that reference undeclared \
                 targets or products",
                detail,
            ),
            SwiftpmError::ManifestUnsupported { reason } => (
                codes::MANIFEST_UNSUPPORTED,
                format!(
                    "Package.swift is outside the declarative subset: {} ({}..{}): {}",
                    reason.construct, reason.span.start, reason.span.end, reason.detail
                ),
                "move the manifest inside the declarative subset or let the dump-package \
                 fallback take over; the fallback needs a swift toolchain and runs hermetically",
                &reason.detail,
            ),
            variant => hm23_parts(variant),
        };
        let mut diagnostic = Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-swiftpm")
            .with_context("detail", detail.clone());
        match self {
            SwiftpmError::ManifestUnsupported { reason } => {
                diagnostic = diagnostic
                    .with_label(reason.span.clone(), reason.construct.clone(), true)
                    .with_severity(hbr_diag::Severity::Warning);
            }
            // HM-22 scope: "originHash mismatch warns" — the stale lockfile
            // is observable, not fatal.
            SwiftpmError::OriginHashMismatch { .. } => {
                diagnostic = diagnostic.with_severity(hbr_diag::Severity::Warning);
            }
            _ => {}
        }
        diagnostic
    }
}

/// The registered parts of the HM-23 lowering variants (codes, message,
/// remediation and detail): split out of [`SwiftpmError::diagnostic`] to
/// keep each mapping readable.
fn hm23_parts(error: &SwiftpmError) -> (u16, String, &'static str, &String) {
    match error {
        SwiftpmError::SourceDiscovery { detail } => (
            codes::SOURCE_DISCOVERY_FAILED,
            format!("source discovery failed: {detail}"),
            "check that the target's sources sit under the declared path or a predefined root \
             (Sources, Source, src, srcs; Tests for test targets); mixed-language targets are \
             fenced until HM-43",
            detail,
        ),
        SwiftpmError::ToolsVersionGate { detail } => (
            codes::TOOLS_VERSION_GATE,
            format!("settings member is newer than the declared tools version: {detail}"),
            "raise the swift-tools-version header to the member's minimum or drop the setting; \
             a newer feature never silently applies",
            detail,
        ),
        SwiftpmError::SettingsMemberUnsupported { detail } => (
            codes::SETTINGS_MEMBER_UNSUPPORTED,
            format!("settings member is outside the phase-1 mapping: {detail}"),
            "move the manifest to the dump-package fallback or drop the member; unsupported \
             members fail closed instead of being dropped",
            detail,
        ),
        SwiftpmError::ResourceRuleDuplicate { detail } => (
            codes::RESOURCE_RULE_DUPLICATE,
            format!("duplicate resource rule: {detail}"),
            "declare each file under exactly one resource rule; nested declarations inside an \
             already-declared directory are duplicates",
            detail,
        ),
        other => hm22_parts(other),
    }
}

/// The registered parts of the HM-50 binary/XCFramework/traits variants
/// (codes, message, remediation and detail): split out of
/// [`SwiftpmError::diagnostic`] to keep each mapping readable.
fn hm50_parts(error: &SwiftpmError) -> (u16, String, &'static str, &String) {
    match error {
        SwiftpmError::BinaryChecksumMismatch { detail } => (
            codes::BINARY_CHECKSUM_MISMATCH,
            format!("binary target checksum mismatch: {detail}"),
            "verify the artifact source is the one the declared checksum names and re-download; \
             the mismatched archive is refused instead of extracted",
            detail,
        ),
        SwiftpmError::BinaryArtifactInvalid { detail } => (
            codes::BINARY_ARTIFACT_INVALID,
            format!("binary target artifact is invalid: {detail}"),
            "declare a checksum of 64 hexadecimal SHA-256 characters, point path: at an \
             existing .xcframework directory, or re-export and re-upload the archive",
            detail,
        ),
        SwiftpmError::XcFrameworkPlistInvalid { detail } => (
            codes::XCFRAMEWORK_PLIST_INVALID,
            format!("XCFramework Info.plist is invalid: {detail}"),
            "the Info.plist must be the XML plist with an AvailableLibraries array of library \
             dicts; re-export the framework",
            detail,
        ),
        SwiftpmError::XcFrameworkSliceMissing { detail } => (
            codes::XCFRAMEWORK_SLICE_MISSING,
            format!("no XCFramework slice matches the destination: {detail}"),
            "check the destination's platform, arch and variant against the framework's \
             AvailableLibraries; re-export with the missing slice",
            detail,
        ),
        SwiftpmError::BinaryArtifactLayoutUnsupported { detail } => (
            codes::BINARY_ARTIFACT_LAYOUT_UNSUPPORTED,
            format!("binary artifact layout is unsupported: {detail}"),
            "archive the binary target as a zip with one .xcframework directory at its root; \
             an artifact bundle is not consumed by the phase-1 binary lane",
            detail,
        ),
        SwiftpmError::TraitDeclInvalid { detail } => (
            codes::TRAIT_DECL_INVALID,
            format!("package traits declaration is invalid: {detail}"),
            "declare each trait once, keep requested and enabledTraits names declared, and \
             reserve the default and defaults names for the .default member",
            detail,
        ),
        SwiftpmError::TraitCycle { detail } => (
            codes::TRAIT_CYCLE,
            format!("package trait graph has a cycle: {detail}"),
            "break the enabledTraits cycle named in the detail; traits compose acyclically",
            detail,
        ),
        SwiftpmError::ResolveConfigInvalid { detail } => (
            codes::RESOLVE_CONFIG_INVALID,
            format!("resolve configuration is invalid: {detail}"),
            "check the mirrors.json schema version and the netrc block structure; both parse              fail-closed and an unusable file is refused instead of ignored",
            detail,
        ),
        SwiftpmError::PluginOutputInvalid { detail } => (
            codes::PLUGIN_OUTPUT_INVALID,
            format!("plugin output does not match the protocol schema: {detail}"),
            "check the plugin emits a well-formed PluginOutput document on stdout; the \
             protocol schema is versioned and every field is required",
            detail,
        ),
        SwiftpmError::PluginRunFailed {
            plugin,
            exit,
            detail,
        } => (
            codes::PLUGIN_RUN_FAILED,
            format!("plugin {plugin} failed with exit {exit}: {detail}"),
            "run the plugin outside the build to see its full output; a plugin that refuses \
             the declared sandbox surface is reported as the trust model's violation \
             diagnostic instead",
            detail,
        ),
        SwiftpmError::PluginProfileRefused { detail } => (
            hbr_diag::codes::TRUST_PROFILE_REFUSED,
            format!("plugin sandbox profile is refused: {detail}"),
            "declare the plugin surface with repo-relative paths inside the worktree; the \
             sandbox policy refuses absolute, escaping or empty entries",
            detail,
        ),
        SwiftpmError::PluginViolation { plugin, detail } => (
            hbr_diag::codes::TRUST_SCRIPT_VIOLATION,
            format!("plugin {plugin} violated the sandbox: {detail}"),
            "the plugin touched something its declared surface does not allow; widen the \
             declared inputs or fix the plugin — the trust model denies everything else by \
             default",
            detail,
        ),
        other => hm51_parts(other),
    }
}

/// The registered parts of the HM-51 resolution variants (codes,
/// message, remediation and detail): split out of
/// [`SwiftpmError::diagnostic`] to keep each mapping readable.
fn hm51_parts(error: &SwiftpmError) -> (u16, String, &'static str, &String) {
    match error {
        SwiftpmError::ResolutionConflict { detail } => (
            codes::RESOLUTION_CONFLICT,
            format!("version resolution found a conflict: {detail}"),
            "raise or align the requirements the derivation names so one version satisfies \
             every dependent, or pin the graph in Package.resolved; the derivation chain \
             names each conflicting requirement and its requirer",
            detail,
        ),
        SwiftpmError::RequirementInvalid { detail } => (
            codes::REQUIREMENT_INVALID,
            format!("version requirement is invalid: {detail}"),
            "declare the requirement as from:, upToNextMinor, exact, range, branch or \
             revision; a dumped requirement must carry a known kind key and the manifest \
             must stay inside the declarative subset",
            detail,
        ),
        other => unreachable!("hm51_parts is only called for the HM-51 variants: {other:?}"),
    }
}

/// The registered parts of the HM-22 resolution variants (codes, message,
/// remediation and detail): split out of [`SwiftpmError::diagnostic`] to
/// keep each mapping readable.
fn hm22_parts(error: &SwiftpmError) -> (u16, String, &'static str, &String) {
    match error {
        SwiftpmError::DependencyUnpinned { detail } => (
            codes::RESOLVE_DEPENDENCY_UNPINNED,
            format!("dependency is not pinned: {detail}"),
            "run `hobereau resolve` to record pins in Package.resolved; phase 1 fails \
             closed on unpinned remote dependencies and does not version-solve (HM-51)",
            detail,
        ),
        SwiftpmError::RegistryPinUnsupported { detail } => (
            codes::REGISTRY_PIN_UNSUPPORTED,
            format!("registry-backed pin is unsupported: {detail}"),
            "pin the dependency from its source-control URL; registry-backed pins arrive \
             with version resolution (HM-51)",
            detail,
        ),
        SwiftpmError::FetchFailed { detail } => (
            codes::FETCH_FAILED,
            format!("dependency fetch failed: {detail}"),
            "check that git is on the scrubbed PATH and the URL is reachable; fetch is \
             the only network I/O and runs through ToolDriver with a scrubbed environment",
            detail,
        ),
        SwiftpmError::CheckoutRevisionMismatch { detail } => (
            codes::CHECKOUT_REVISION_MISMATCH,
            format!("checkout revision does not match the pin: {detail}"),
            "the checkout must equal the pinned revision; refresh Package.resolved with \
             swift package resolve and clear the fetch ledger",
            detail,
        ),
        SwiftpmError::OriginHashMismatch { detail } => (
            codes::ORIGIN_HASH_MISMATCH,
            format!("Package.resolved origin hash does not match the manifest: {detail}"),
            "the manifest dependency set changed since the lockfile was written; \
             re-resolve to refresh Package.resolved and its origin hash",
            detail,
        ),
        other => hm50_parts(other),
    }
}

/// Convenience alias for `hbr-swiftpm` results.
pub type SwiftpmResult<T> = Result<T, SwiftpmError>;

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                SwiftpmError::ManifestUnreadable {
                    detail: "missing".to_owned(),
                },
                "HBR-0501",
            ),
            (
                SwiftpmError::UnpinnedRemote {
                    detail: "swift-log".to_owned(),
                },
                "HBR-0502",
            ),
            (
                SwiftpmError::ResolvedInvalid {
                    detail: "no pins".to_owned(),
                },
                "HBR-0503",
            ),
            (
                SwiftpmError::DumpFailed {
                    detail: "exit 70".to_owned(),
                },
                "HBR-0504",
            ),
            (
                SwiftpmError::DumpOutputInvalid {
                    detail: "no name".to_owned(),
                },
                "HBR-0505",
            ),
            (
                SwiftpmError::TargetGraphInvalid {
                    detail: "duplicate".to_owned(),
                },
                "HBR-0506",
            ),
            (
                SwiftpmError::ManifestUnsupported {
                    reason: UnsupportedReason {
                        construct: "`#if` compiler directive".to_owned(),
                        detail: "compiler directives make the manifest imperative".to_owned(),
                        span: hbr_diag::Span::new(crate::manifest::MANIFEST_FILE, 2, 1, 2, 4),
                    },
                },
                "HBR-0507",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-swiftpm")
            );
        }
        let unsupported = SwiftpmError::ManifestUnsupported {
            reason: UnsupportedReason {
                construct: "`#if` compiler directive".to_owned(),
                detail: "compiler directives make the manifest imperative".to_owned(),
                span: hbr_diag::Span::new(crate::manifest::MANIFEST_FILE, 2, 1, 2, 4),
            },
        }
        .diagnostic();
        assert!(
            unsupported.message().contains("`#if`"),
            "the message names the construct: {}",
            unsupported.message()
        );
        assert!(
            unsupported.message().contains("2:1"),
            "the message carries the span: {}",
            unsupported.message()
        );
        assert!(
            unsupported.labels().iter().any(|label| label.primary),
            "the span rides as the primary label"
        );
    }

    #[test]
    fn hm23_variants_map_to_their_registered_codes() {
        let cases = [
            (
                SwiftpmError::SourceDiscovery {
                    detail: "Solo has no sources under Sources/Solo".to_owned(),
                },
                "HBR-0513",
            ),
            (
                SwiftpmError::ToolsVersionGate {
                    detail: "enableUpcomingFeature needs 5.8, manifest declares 5.7".to_owned(),
                },
                "HBR-0514",
            ),
            (
                SwiftpmError::SettingsMemberUnsupported {
                    detail: "strictMemorySafety in swiftSettings".to_owned(),
                },
                "HBR-0515",
            ),
            (
                SwiftpmError::ResourceRuleDuplicate {
                    detail: "Assets/Photo.png is covered twice".to_owned(),
                },
                "HBR-0516",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-swiftpm")
            );
        }
    }

    #[test]
    fn hm22_variants_map_to_their_registered_codes() {
        let cases = [
            (
                SwiftpmError::DependencyUnpinned {
                    detail: "swift-log has no usable pin".to_owned(),
                },
                "HBR-0508",
            ),
            (
                SwiftpmError::RegistryPinUnsupported {
                    detail: "swift-log is registry-backed".to_owned(),
                },
                "HBR-0509",
            ),
            (
                SwiftpmError::FetchFailed {
                    detail: "exit 128".to_owned(),
                },
                "HBR-0510",
            ),
            (
                SwiftpmError::CheckoutRevisionMismatch {
                    detail: "HEAD is c8ed, pin is 532d".to_owned(),
                },
                "HBR-0511",
            ),
            (
                SwiftpmError::OriginHashMismatch {
                    detail: "stored 9af6, computed 1b77".to_owned(),
                },
                "HBR-0512",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-swiftpm")
            );
        }
        // HM-22 scope: "originHash mismatch warns" — the diagnostic is a
        // warning, never a hard failure.
        let stale = SwiftpmError::OriginHashMismatch {
            detail: "stored 9af6, computed 1b77".to_owned(),
        }
        .diagnostic();
        assert_eq!(stale.severity(), hbr_diag::Severity::Warning);
    }

    #[test]
    fn hm51_variants_map_to_their_registered_codes() {
        let cases = [
            (
                SwiftpmError::ResolutionConflict {
                    detail: "app-a 1.0.0 depends on swift-shared exact 1.2.0".to_owned(),
                },
                "HBR-0523",
            ),
            (
                SwiftpmError::RequirementInvalid {
                    detail: "\"abc\" is not a semantic version".to_owned(),
                },
                "HBR-0524",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(
                error.diagnostic().code(),
                Code::from_str(code).expect("valid code"),
                "{code} mapping"
            );
            assert_eq!(
                error
                    .diagnostic()
                    .context()
                    .get("origin")
                    .map(String::as_str),
                Some("hbr-swiftpm")
            );
        }
        let conflict = SwiftpmError::ResolutionConflict {
            detail: "the chain".to_owned(),
        }
        .diagnostic();
        assert!(
            conflict.message().contains("the chain"),
            "the derivation chain rides the message: {}",
            conflict.message()
        );
    }
}
