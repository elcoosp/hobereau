//! The `hbr-compile` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0601`…`HBR-0619`, docs/ARCHITECTURE.md A.10; the swiftc factory
//! is HM-25, the explicit-module scan HM-42, the mixed-target lowering
//! HM-43).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-0601`: a compile input (source or header) could not be read.
    pub const SOURCE_UNREADABLE: u16 = 601;
    /// `HBR-0602`: a tool-emitted dependency file is not a GCC-style `.d`.
    pub const DEPFILE_INVALID: u16 = 602;
    /// `HBR-0603`: a dependency path is outside the worktree root.
    pub const DEP_PATH_OUTSIDE: u16 = 603;
    /// `HBR-0604`: the scan-dependencies output does not match the schema.
    pub const SCAN_OUTPUT_INVALID: u16 = 604;
    /// `HBR-0605`: the module scan graph has a dependency cycle (A2).
    pub const SCAN_CYCLE: u16 = 605;
    /// `HBR-0606`: the compile tool invocation reported failure.
    pub const TOOL_FAILED: u16 = 606;
    /// `HBR-0607`: the compile output is missing or unreadable.
    pub const OUTPUT_INVALID: u16 = 607;
    /// `HBR-0608`: the compile action key could not be built.
    pub const KEY_INVALID: u16 = 608;
    /// `HBR-0609`: the source file type is unsupported (fail closed).
    pub const SOURCE_UNSUPPORTED: u16 = 609;
    /// `HBR-0610`: a build setting failed to expand before argv synthesis.
    pub const SETTING_UNRESOLVED: u16 = 610;
    /// `HBR-0611`: a tool-emitted diagnostic parsed from stderr with its
    /// span (HM-24; produced by the parser, not an error variant).
    pub const TOOL_DIAGNOSTIC: u16 = 611;
    /// `HBR-0612`: a swift build setting carries a value outside its
    /// documented set (HM-25; fail closed before argv synthesis).
    pub const SWIFT_SETTING_INVALID: u16 = 612;
    /// `HBR-0613`: a module product bundle is not a well-formed encoding
    /// v1 payload (HM-25; a lying or poisoned payload never decodes).
    pub const MODULE_PRODUCT_INVALID: u16 = 613;
    /// `HBR-0614`: the swift-only module builder met a module kind it
    /// cannot build (HM-42; build mixed graphs with `module_actions`).
    pub const MODULE_BUILDER_KIND_UNSUPPORTED: u16 = 614;
    /// `HBR-0615`: the scan module-kind label is unknown (HM-42; fail
    /// closed — the accepted labels are the plan's five kinds).
    pub const SCAN_KIND_UNKNOWN: u16 = 615;
    /// `HBR-0616`: two targets define the same module name differently
    /// (HM-42; the module table builds one action per module name).
    pub const MODULE_DEFINITION_CONFLICT: u16 = 616;
    /// `HBR-0617`: a clang module scan entry carries no recorded command
    /// line to replay (HM-42; the PCM argv is the scanner's recording).
    pub const PCM_COMMAND_LINE_MISSING: u16 = 617;
    /// `HBR-0618`: an SDK-external module the `@sdk` seam cannot cover
    /// (HM-42 slice 2; fail closed when no identity covers the module).
    pub const SDK_EXTERNAL_UNRESOLVED: u16 = 618;
    /// `HBR-0619`: a mixed ObjC/Swift target the mixed lowering cannot
    /// plan honestly (HM-43; fail closed — e.g. a bridging header without
    /// swift sources).
    pub const MIXED_TARGET_INVALID: u16 = 619;
    /// `HBR-0620`: a build setting carries a value outside its documented
    /// set (HM-45; the flags catalog validates every mapped value).
    pub const SETTING_VALUE_INVALID: u16 = 620;
    /// `HBR-0621`: a build setting affects compilation but has no flags
    /// table mapping (HM-45 A2; the not-supported notice).
    pub const SETTING_NOT_SUPPORTED: u16 = 621;
    /// `HBR-0622`: the selected link backend does not support LTO
    /// (HM-45 A3; peregrine rejects LTO today).
    pub const LTO_BACKEND_UNSUPPORTED: u16 = 622;
    /// `HBR-0623`: a sanitizer runtime library could not be resolved
    /// through the toolchain's clang resource dir (HM-45 A4; fail closed).
    pub const SANITIZER_RUNTIME_UNRESOLVED: u16 = 623;
    /// `HBR-0624`: `compile.swift.incremental = primary-files` is closed
    /// by ADR-0020 (HM-46; refused, never silently downgraded).
    pub const SWIFT_INCREMENTAL_PRIMARY_FILES_UNSUPPORTED: u16 = 624;
    /// `HBR-0625`: a prior `.swiftdeps` state file fails the container
    /// stamp (HM-46 A3; the graph-read failure fallback).
    pub const SWIFT_INCREMENTAL_STATE_UNREADABLE: u16 = 625;
    /// `HBR-0626`: `-incremental` does not mix with whole-module builds
    /// (HM-46/ADR-0020; the job rebuilds whole and journals the reason).
    pub const SWIFT_INCREMENTAL_WMO_CONFLICT: u16 = 626;
    /// `HBR-0627`: the `compile.swift.incremental` value is outside the
    /// documented set (HM-46; fail closed).
    pub const SWIFT_INCREMENTAL_MODE_UNKNOWN: u16 = 627;
    /// `HBR-0628`: the `--profile` value is outside the documented set
    /// (HM-60 A2; the two profiles are `default` and `dev-loop`).
    pub const PROFILE_UNKNOWN: u16 = 628;
    /// `HBR-0629`: compile caching is requested but the capability probe
    /// refused (HM-61 A1; the hard refusal when `--compile-cache required`
    /// — the soft disable path is the journaled `Event::Fallback` reason).
    pub const COMPILE_CACHE_UNAVAILABLE: u16 = 629;
    /// `HBR-0630`: a `-Rcache-compile-job` remark record is malformed
    /// (HM-61 A3; fail closed — a cache-compile-job remark without a File
    /// is never silently dropped).
    pub const COMPILE_CACHE_REMARK_INVALID: u16 = 630;
    /// `HBR-0631`: the compile-cache output store could not be read or
    /// written (HM-61 A2; the cache write/read seam plumbed through the
    /// action — a non-hex key or an IO failure fails closed).
    pub const COMPILE_CACHE_OUTPUT_IO: u16 = 631;
    /// `HBR-0632`: the Swift back-deployment consult is invalid (HM-67).
    pub const BACKDEPLOY_TARGET_INVALID: u16 = 632;
    /// `HBR-0633`: the docc toolchain is unavailable (HM-114; the binary
    /// probe found no `docc` on the host).
    pub const COMPILE_DOCC_UNAVAILABLE: u16 = 633;
    /// `HBR-0634`: a `.docc` catalog carries no `Info.plist` (HM-114).
    pub const COMPILE_DOCC_CATALOG_INVALID: u16 = 634;
    /// `HBR-0635`: the target declares more than one `.docc` catalog
    /// (HM-114).
    pub const COMPILE_DOCC_CATALOG_AMBIGUOUS: u16 = 635;
    /// `HBR-0636`: the static hosting base path is invalid (HM-114 A2).
    pub const COMPILE_HOSTING_BASE_PATH_INVALID: u16 = 636;
    /// `HBR-0637`: the docc output is missing or unreadable after the tool
    /// exited zero (HM-114).
    pub const COMPILE_DOCC_OUTPUT_MISSING: u16 = 637;
    /// `HBR-0638`: the target has no sources to extract a symbol graph
    /// from (HM-114 A3).
    pub const COMPILE_SYMBOL_GRAPH_SOURCES_EMPTY: u16 = 638;
    /// `HBR-3101`: a macro target's package is not listed in the `[macros]`
    /// `trusted` manifest setting (HM-44 A3; A.13/D11 deny-by-default —
    /// the plan refuses before any action exists).
    pub const MACRO_PACKAGE_UNTRUSTED: u16 = 3101;
    /// `HBR-3102`: the multi-platform compile plan is invalid (HM-71 A2;
    /// no platform declared or colliding per-platform build dirs).
    pub const MULTI_PLATFORM_PLAN_INVALID: u16 = 3102;
}

/// Errors raised by `hbr-compile` while planning and running compile
/// actions. Every variant maps to a registered HBR code via
/// [`CompileError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CompileError {
    /// A compile input (source or header) could not be read for digesting.
    #[error("compile input could not be read: {path}")]
    SourceUnreadable {
        /// The offending path.
        path: String,
        /// The underlying problem.
        detail: String,
    },
    /// A tool-emitted dependency file is not a GCC-style `.d` rule.
    #[error("dependency file is invalid: {detail}")]
    DepfileInvalid {
        /// What is wrong with the file.
        detail: String,
    },
    /// A dependency path is outside the worktree root, so it cannot become
    /// a hermetic `@repo` token (§5.1).
    #[error("dependency path is outside the worktree root: {path}")]
    DepPathOutside {
        /// The offending path.
        path: String,
    },
    /// The scan-dependencies output does not match the documented schema.
    #[error("scan-dependencies output is invalid: {detail}")]
    ScanOutputInvalid {
        /// The missing or mis-shaped field.
        detail: String,
    },
    /// The module scan graph has a dependency cycle (A2: HBR diagnostic).
    #[error("module scan graph has a dependency cycle: {cycle}")]
    ScanCycle {
        /// The rendered cycle path, e.g. `app -> util -> core -> app`.
        cycle: String,
    },
    /// The compile tool invocation reported failure.
    #[error("compile tool invocation failed: {detail}")]
    ToolFailed {
        /// The tool, exit code and captured stderr.
        detail: String,
    },
    /// The compile output is missing or unreadable after a successful run.
    #[error("compile output is missing or unreadable: {path}")]
    OutputInvalid {
        /// The offending output path.
        path: String,
        /// The underlying problem.
        detail: String,
    },
    /// The compile action key could not be built (§5.2 preimage rules).
    #[error("compile action key could not be built: {detail}")]
    KeyInvalid {
        /// The underlying key-building problem.
        detail: String,
    },
    /// The source file type is outside the phase-1 compile set (§1
    /// non-goals: reject with a typed diagnostic, never silently skip).
    #[error("source file type is unsupported: {path}")]
    SourceUnsupported {
        /// The offending path.
        path: String,
    },
    /// A build setting failed to expand before argv synthesis (HM-24; the
    /// typed `hbr-model` expansion failure surfaces its detail).
    #[error("build setting failed to expand: {setting}")]
    SettingUnresolved {
        /// The setting name that failed.
        setting: String,
        /// The underlying expansion problem.
        detail: String,
    },
    /// A swift build setting carries a value outside its documented set
    /// (HM-25; fail closed before argv synthesis — never silently skip).
    #[error("swift build setting carries an unknown value: {setting}={value}")]
    SwiftSettingInvalid {
        /// The setting name that failed validation.
        setting: String,
        /// The offending value.
        value: String,
    },
    /// A module product bundle is not a well-formed encoding v1 payload
    /// (HM-25; the CAS payload of a module compile never decodes partially).
    #[error("module product bundle is invalid: {detail}")]
    ModuleProductInvalid {
        /// What is wrong with the payload.
        detail: String,
    },
    /// The swift-only module builder met a module kind it cannot build
    /// (HM-42; the mixed-kind entry point is [`module_actions`]).
    ///
    /// [`module_actions`]: crate::module_actions
    #[error("the swift-only module builder met a non-swift module: {detail}")]
    ModuleBuilderKindUnsupported {
        /// The offending module name and kind.
        detail: String,
    },
    /// The scan module-kind label is unknown (HM-42; fail closed — the
    /// accepted labels are the plan's five kinds).
    #[error("scan-dependencies module kind is unknown: {detail}")]
    ScanKindUnknown {
        /// The offending label.
        detail: String,
    },
    /// Two targets define the same module name differently (HM-42; the
    /// module table builds one action per module name, so definitions must
    /// agree).
    #[error("two targets define module differently: {detail}")]
    ModuleDefinitionConflict {
        /// The conflicting module name and the difference.
        detail: String,
    },
    /// A clang module scan entry carries no recorded command line to
    /// replay (HM-42; the PCM argv is the scanner's recording, never
    /// synthesized tool behavior).
    #[error("clang module scan entry carries no command line: {detail}")]
    PcmCommandLineMissing {
        /// The offending module name.
        detail: String,
    },
    /// An SDK-external module the `@sdk` seam cannot cover: a recorded
    /// path inside neither the worktree root nor the probed SDK root, or
    /// an unusable probed SDK (HM-42 slice 2; fail closed — no identity
    /// covers the module, so no key or flag is offered).
    #[error("sdk external module is unresolved: {detail}")]
    SdkExternalUnresolved {
        /// The module name and the uncovered path or probe failure.
        detail: String,
    },
    /// A mixed ObjC/Swift target the HM-43 lowering cannot plan honestly:
    /// e.g. a bridging header on a target without swift sources (fail
    /// closed — never a silently unwired noun).
    #[error("mixed target cannot be planned: {detail}")]
    MixedTargetInvalid {
        /// The target and the mismatch.
        detail: String,
    },
    /// A macro target whose package is not listed in the `[macros]`
    /// `trusted` manifest setting (HM-44 A3; A.13/D11 deny-by-default —
    /// the plan refuses before any action exists, never a silent skip).
    #[error("macro package is not trusted: {package}")]
    MacroPackageUntrusted {
        /// The untrusted package name.
        package: String,
    },
    /// A build setting carries a value outside its documented set (HM-45;
    /// the flags catalog validates every mapped value — never a silent
    /// verbatim flag).
    #[error("build setting carries an unknown value: {setting}={value}")]
    SettingValueInvalid {
        /// The setting name that failed validation.
        setting: String,
        /// The offending value.
        value: String,
    },
    /// The selected link backend does not support LTO (HM-45 A3;
    /// peregrine rejects LTO today — the typed refusal cites the upstream
    /// gap, never a silent non-LTO link).
    #[error("LTO is not supported by the {backend} backend: {detail}")]
    LtoBackendUnsupported {
        /// The refusing backend name (`peregrine`).
        backend: String,
        /// The upstream-gap detail.
        detail: String,
    },
    /// A sanitizer runtime library could not be resolved through the
    /// toolchain's clang resource dir (HM-45 A4; fail closed — a product
    /// without its sanitizer runtime crashes at load).
    #[error("sanitizer runtime library is unresolved: {detail}")]
    SanitizerRuntimeUnresolved {
        /// What is missing and where.
        detail: String,
    },
    /// `HBR-0624`: `compile.swift.incremental = primary-files` is closed
    /// by ADR-0020 (spike S11): the `.swiftdeps` container is fragile and
    /// opaque, no upstream task-report API exists, and swift-driver owns
    /// the cascade. P2: refused, never silently accepted or downgraded.
    #[error("compile.swift.incremental = primary-files is unsupported: {detail}")]
    IncrementalPrimaryFilesUnsupported {
        /// Why the mode is closed.
        detail: String,
    },
    /// `HBR-0625`: a prior `.swiftdeps` state file exists but fails the
    /// container stamp — HM-46 A3's graph-read failure; the plan falls
    /// back to a full module rebuild and journals the reason.
    #[error("prior swiftdeps state is unreadable: {detail}")]
    IncrementalStateUnreadable {
        /// The unreadable file and why.
        detail: String,
    },
    /// `HBR-0626`: `-incremental` does not mix with whole-module builds
    /// (swift `docs/Driver.md`; ADR-0020) — the job rebuilds whole and
    /// journals the reason instead of emitting a pair the driver ignores.
    #[error("incremental builds do not mix with whole-module builds: {detail}")]
    IncrementalWmoConflict {
        /// The incompatibility detail.
        detail: String,
    },
    /// `HBR-0627`: the `compile.swift.incremental` value is outside the
    /// documented set (`driver | primary-files`).
    #[error("compile.swift.incremental carries an unknown value: {detail}")]
    IncrementalModeUnknown {
        /// The rejected value.
        detail: String,
    },
    /// `HBR-0628`: the `--profile` value is outside the documented set
    /// (HM-60 A2; the two profiles are `default` and `dev-loop` — unknown
    /// values are rejected before the settings stack resolves).
    #[error("build profile is unknown: {value}")]
    ProfileUnknown {
        /// The rejected `--profile` value.
        value: String,
    },
    /// `HBR-0629`: compile caching is requested but the capability probe
    /// refused (HM-61 A1; the hard refusal when the pipeline demands
    /// caching — the normal disable path is the soft `Event::Fallback`
    /// reason, this surfaces only for a required-caching demand).
    #[error("compiler compile caching is unavailable: {reason}")]
    CompileCacheUnavailable {
        /// The journaled reason the probe refused (lowercase verb, no paths).
        reason: String,
    },
    /// `HBR-0630`: a `-Rcache-compile-job` remark record is malformed
    /// (HM-61 A3; fail closed — a cache-compile-job remark without a File
    /// is never silently dropped from the per-file hit/miss counts).
    #[error("a cache-compile-job remark is malformed: {detail}")]
    CompileCacheRemarkInvalid {
        /// Why the remark is malformed.
        detail: String,
    },
    /// `HBR-0631`: the compile-cache output store could not be read or
    /// written (HM-61 A2; the cache write/read seam plumbed through the
    /// action — a non-hex key or an IO failure fails closed).
    #[error("the compile-cache output store failed: {detail}")]
    CompileCacheOutputIo {
        /// Why the store read or write failed.
        detail: String,
    },
    /// `HBR-0632`: the Swift back-deployment consult is invalid — an
    /// unparsable deployment target or a platform outside the table (Mac
    /// Catalyst included, HM-71) (HM-67).
    #[error("the back-deployment consult is invalid: {detail}")]
    BackdeployTargetInvalid {
        /// What the consult rejected.
        detail: String,
    },
    /// `HBR-3102`: the multi-platform compile plan is invalid — a target
    /// that declares no platform to plan for, or a per-platform plan set
    /// whose build dirs collide (HM-71 A2; fail closed, never a merged
    /// guess).
    #[error("multi-platform compile plan is invalid: {detail}")]
    MultiPlatformPlanInvalid {
        /// What the planner rejected.
        detail: String,
    },
    /// `HBR-0633`: the docc toolchain is unavailable — the binary probe
    /// found no `docc` on the host (HM-114; never a faked convert).
    #[error("the docc toolchain is unavailable: {detail}")]
    DoccUnavailable {
        /// How the probe failed.
        detail: String,
    },
    /// `HBR-0634`: a `.docc` catalog is invalid — the directory carries no
    /// `Info.plist` (HM-114; the real docc refuses it too).
    #[error("the .docc catalog is invalid: {detail}")]
    DoccCatalogInvalid {
        /// What the catalog is missing.
        detail: String,
    },
    /// `HBR-0635`: the target declares more than one `.docc` catalog
    /// (HM-114; one target documents exactly one catalog).
    #[error("the target declares more than one .docc catalog: {detail}")]
    DoccCatalogAmbiguous {
        /// The conflicting catalog paths.
        detail: String,
    },
    /// `HBR-0636`: the static hosting base path is invalid — not a rooted
    /// URL prefix (HM-114 A2; the transform refuses before touching a tree).
    #[error("the static hosting base path is invalid: {detail}")]
    HostingBasePathInvalid {
        /// What the validator rejected.
        detail: String,
    },
    /// `HBR-0637`: the docc output is missing or unreadable after the tool
    /// exited zero (HM-114; fail closed, never an empty cached payload).
    #[error("the docc output is missing or unreadable: {detail}")]
    DoccOutputMissing {
        /// The declared output that could not be read back.
        detail: String,
    },
    /// `HBR-0638`: the target has no compilable sources to extract a
    /// symbol graph from (HM-114 A3; symbol-graph-only docs need a noun).
    #[error("the target has no sources to extract a symbol graph from: {detail}")]
    SymbolGraphSourcesEmpty {
        /// What the planner found instead of sources.
        detail: String,
    },
}

impl CompileError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0601` unreadable input, `HBR-0602` invalid dep file, `HBR-0603`
    /// dep path outside the root, `HBR-0604` invalid scan output, `HBR-0605`
    /// scan cycle, `HBR-0606` tool failure, `HBR-0607` missing output,
    /// `HBR-0608` key failure, `HBR-0609` unsupported source type,
    /// `HBR-0610` unresolved setting, `HBR-0612` invalid swift setting,
    /// `HBR-0613` invalid module product bundle, `HBR-0614` the swift-only
    /// builder met a non-swift module, `HBR-0615` unknown scan kind,
    /// `HBR-0616` conflicting module definitions, `HBR-0617` clang module
    /// without a recorded command line, `HBR-0618` an uncovered SDK
    /// external, `HBR-0619` an unplannable mixed target, `HBR-0624` the
    /// primary-files refusal, `HBR-0625` unreadable prior swiftdeps state,
    /// `HBR-0626` the whole-module conflict, `HBR-0627` an unknown
    /// incremental mode, `HBR-0629` the compile-cache refusal, `HBR-0630` a
    /// malformed compile-cache remark (HM-61), `HBR-0631` a compile-cache
    /// output store read/write failure (HM-61 A2), `HBR-3101` a
    /// macro package outside the `[macros]` `trusted` list, `HBR-0633` the
    /// docc toolchain refusal, `HBR-0634` an invalid `.docc` catalog,
    /// `HBR-0635` an ambiguous catalog, `HBR-0636` an invalid hosting base
    /// path, `HBR-0637` a missing docc output, `HBR-0638` a source-less
    /// symbol-graph request (HM-114).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation, detail) = match self {
            CompileError::ModuleBuilderKindUnsupported { .. }
            | CompileError::ScanKindUnknown { .. }
            | CompileError::ModuleDefinitionConflict { .. }
            | CompileError::PcmCommandLineMissing { .. }
            | CompileError::SdkExternalUnresolved { .. } => hm42_diagnostic(self),
            CompileError::MixedTargetInvalid { .. } => hm43_diagnostic(self),
            CompileError::MacroPackageUntrusted { .. } => hm44_diagnostic(self),
            CompileError::SettingValueInvalid { .. }
            | CompileError::LtoBackendUnsupported { .. }
            | CompileError::SanitizerRuntimeUnresolved { .. } => hm45_diagnostic(self),
            CompileError::IncrementalPrimaryFilesUnsupported { .. }
            | CompileError::IncrementalStateUnreadable { .. }
            | CompileError::IncrementalWmoConflict { .. }
            | CompileError::IncrementalModeUnknown { .. } => hm46_diagnostic(self),
            CompileError::ProfileUnknown { .. } => hm60_diagnostic(self),
            CompileError::CompileCacheUnavailable { .. }
            | CompileError::CompileCacheRemarkInvalid { .. }
            | CompileError::CompileCacheOutputIo { .. } => hm61_diagnostic(self),
            CompileError::BackdeployTargetInvalid { .. } => hm67_diagnostic(self),
            CompileError::MultiPlatformPlanInvalid { .. } => hm71_diagnostic(self),
            CompileError::DoccUnavailable { .. }
            | CompileError::DoccCatalogInvalid { .. }
            | CompileError::DoccCatalogAmbiguous { .. }
            | CompileError::HostingBasePathInvalid { .. }
            | CompileError::DoccOutputMissing { .. }
            | CompileError::SymbolGraphSourcesEmpty { .. } => hm114_diagnostic(self),
            CompileError::KeyInvalid { .. }
            | CompileError::SourceUnsupported { .. }
            | CompileError::SettingUnresolved { .. }
            | CompileError::SwiftSettingInvalid { .. }
            | CompileError::ModuleProductInvalid { .. } => factory_diagnostic(self),
            _ => base_diagnostic(self),
        };
        Diagnostic::new(Code::new(code), message, remediation)
            .with_context("origin", "hbr-compile")
            .with_context("detail", detail)
    }
}

/// The diagnostic tuple of the input/scan/tool variants (registry order,
/// `HBR-0601`..`HBR-0607`).
fn base_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::SourceUnreadable { path, detail } => (
            codes::SOURCE_UNREADABLE,
            format!("compile input could not be read: {path}"),
            "check that the source or header file exists and is readable; digests come from \
             the StatCache at plan time"
                .to_owned(),
            format!("{path}: {detail}"),
        ),
        CompileError::DepfileInvalid { detail } => (
            codes::DEPFILE_INVALID,
            format!("dependency file is invalid: {detail}"),
            "the tool's -MD -MF output must be a GCC-style .d rule; rebuild the action to \
             regenerate it"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::DepPathOutside { path } => (
            codes::DEP_PATH_OUTSIDE,
            format!("dependency path is outside the worktree root: {path}"),
            "compile with repo-relative or root-internal absolute paths; dependencies \
             outside the worktree root cannot become @repo tokens (§5.1)"
                .to_owned(),
            path.clone(),
        ),
        CompileError::ScanOutputInvalid { detail } => (
            codes::SCAN_OUTPUT_INVALID,
            format!("scan-dependencies output is invalid: {detail}"),
            "the swift-frontend -frontend -scan-dependencies JSON must carry a modules \
             array with name, sourceFiles and dependsOn; regenerate it with a current \
             swift toolchain"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::ScanCycle { cycle } => (
            codes::SCAN_CYCLE,
            format!("module scan graph has a dependency cycle: {cycle}"),
            "break the module cycle reported in the detail context; the explicit-module \
             build requires a DAG (HM-09 A2)"
                .to_owned(),
            cycle.clone(),
        ),
        CompileError::ToolFailed { detail } => (
            codes::TOOL_FAILED,
            format!("compile tool invocation failed: {detail}"),
            "check the captured stderr and the compile argv; the tool must exit 0 for the \
             action to produce output"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::OutputInvalid { path, detail } => (
            codes::OUTPUT_INVALID,
            format!("compile output is missing or unreadable: {path}"),
            "the compile argv must -o the declared output path; check the tool script and \
             the output-file-map layout"
                .to_owned(),
            format!("{path}: {detail}"),
        ),
        _ => unreachable!("the factory variants map through factory_diagnostic"),
    }
}

/// The diagnostic tuple of the key/factory variants (registry order,
/// `HBR-0608`..`HBR-0613`).
fn factory_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::KeyInvalid { detail } => (
            codes::KEY_INVALID,
            format!("compile action key could not be built: {detail}"),
            "build keys through hbr_cas::KeyInput; absolute paths outside the worktree \
             root cannot be keyed (§5.2)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::SourceUnsupported { path } => (
            codes::SOURCE_UNSUPPORTED,
            format!("source file type is unsupported: {path}"),
            "phase 1 compiles .swift via swiftc and .c/.cc/.cpp/.m/.mm via clang; other \
             file types are rejected with this diagnostic, never silently skipped (§1 \
             non-goals)"
                .to_owned(),
            path.clone(),
        ),
        CompileError::SettingUnresolved { setting, detail } => (
            codes::SETTING_UNRESOLVED,
            format!("build setting failed to expand: {setting}"),
            "fix the macro reference in the setting; the settings stack must expand before \
             argv synthesis (HM-19)"
                .to_owned(),
            format!("{setting}: {detail}"),
        ),
        CompileError::SwiftSettingInvalid { setting, value } => (
            codes::SWIFT_SETTING_INVALID,
            format!("swift build setting carries an unknown value: {setting}={value}"),
            "set the swift setting to a documented value (swift-version 4/4.2/5/6; \
             strict-concurrency minimal/targeted/complete; optimization -Onone/-O/-Osize/\
             -Ounchecked; compilation mode wholemodule/incremental/singlefile) — unknown \
             values are rejected, never silently skipped (§1 non-goals; HM-25)"
                .to_owned(),
            format!("{setting}={value}"),
        ),
        CompileError::ModuleProductInvalid { detail } => (
            codes::MODULE_PRODUCT_INVALID,
            format!("module product bundle is invalid: {detail}"),
            "the CAS payload of a module compile is the encoding v1 bundle (entry count, \
             then sorted path/content pairs); re-run the action to regenerate it and \
             investigate the cache for poisoning (HM-25)"
                .to_owned(),
            detail.clone(),
        ),
        _ => unreachable!("the HM-42 variants map through hm42_diagnostic"),
    }
}
/// The HM-42 slice-1 diagnostic arms (registry order, HBR-0614..0617).
fn hm42_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::ModuleBuilderKindUnsupported { detail } => (
            codes::MODULE_BUILDER_KIND_UNSUPPORTED,
            format!("the swift-only module builder met a non-swift module: {detail}"),
            "build mixed swift/clang module graphs with module_actions (HM-42); the \
             swift-only surface builds swift modules only"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::ScanKindUnknown { detail } => (
            codes::SCAN_KIND_UNKNOWN,
            format!("scan-dependencies module kind is unknown: {detail}"),
            "the accepted module kinds are swift, swiftPrebuiltExternal, clang, \
             swiftPlaceholder and swiftSource (HM-42); regenerate the scan with a current \
             swift toolchain"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::ModuleDefinitionConflict { detail } => (
            codes::MODULE_DEFINITION_CONFLICT,
            format!("two targets define module differently: {detail}"),
            "rename one target's module or make the scanned sources agree; the module \
             table builds one action per module name (HM-42)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::PcmCommandLineMissing { detail } => (
            codes::PCM_COMMAND_LINE_MISSING,
            format!("clang module scan entry carries no command line: {detail}"),
            "the PCM build replays the scanner-recorded command line (details.clang.\
             commandLine); regenerate the scan with a current swift toolchain (HM-42)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::SdkExternalUnresolved { detail } => (
            codes::SDK_EXTERNAL_UNRESOLVED,
            format!("sdk external module is unresolved: {detail}"),
            "probe the SDK with hbr-toolchain and pass it in the compile config, or \
             regenerate the scan with a current swift toolchain (HM-42); a path covered \
             by neither the worktree root nor the probed SDK root refuses the run"
                .to_owned(),
            detail.clone(),
        ),
        _ => unreachable!("the pre-HM-42 variants map through base/factory_diagnostic"),
    }
}

/// The HM-43 mixed-target diagnostic arm (`HBR-0619`).
fn hm43_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::MixedTargetInvalid { detail } => (
            codes::MIXED_TARGET_INVALID,
            format!("mixed target cannot be planned: {detail}"),
            "make the target's mixed-language nouns agree (a bridging header needs swift \
             sources; framework headers need declared headers) or drop the noun the target \
             cannot carry (HM-43)"
                .to_owned(),
            detail.clone(),
        ),
        _ => unreachable!("the pre-HM-43 variants map through their own diagnostic arms"),
    }
}

/// The HM-44 macro-trust diagnostic arm (`HBR-3101`).
fn hm44_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::MacroPackageUntrusted { package } => (
            codes::MACRO_PACKAGE_UNTRUSTED,
            format!(
                "macro package {package} is not listed in the [macros] trusted setting; \
                 macro targets are deny-by-default and fail closed"
            ),
            "add the package name to the [macros] trusted list in hobereau.toml; macro \
             executables load as compiler plugins and need the explicit trust setting (HM-44 \
             A3, A.13/D11)"
                .to_owned(),
            package.clone(),
        ),
        _ => unreachable!("the pre-HM-44 variants map through their own diagnostic arms"),
    }
}

/// The HM-45 settings-catalog diagnostic arms (`HBR-0620`..`HBR-0623`).
fn hm45_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::SettingValueInvalid { setting, value } => (
            codes::SETTING_VALUE_INVALID,
            format!("build setting carries an unknown value: {setting}={value}"),
            "use one of the setting's documented values (the flags table maps exactly the \
             Xcode-documented set); verbatim unknown flags ride OTHER_CFLAGS / \
             OTHER_SWIFT_FLAGS (HM-45)"
                .to_owned(),
            format!("{setting}={value}"),
        ),
        CompileError::LtoBackendUnsupported { backend, detail } => (
            codes::LTO_BACKEND_UNSUPPORTED,
            format!("LTO is not supported by the {backend} backend: {detail}"),
            "set link.backend = \"ld64\" to link with LTO, or disable LLVM_LTO; peregrine \
             rejects LTO today and hobereau never patches peregrine (HM-45 A3, ADR-0013)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::SanitizerRuntimeUnresolved { detail } => (
            codes::SANITIZER_RUNTIME_UNRESOLVED,
            format!("sanitizer runtime library is unresolved: {detail}"),
            "probe a toolchain whose clang resource dir carries the sanitizer runtime \
             (usr/lib/clang/<ver>/lib/darwin); a product without its runtime crashes at \
             load, so the plan refuses (HM-45 A4)"
                .to_owned(),
            detail.clone(),
        ),
        _ => unreachable!("the pre-HM-45 variants map through their own diagnostic arms"),
    }
}

/// The HM-46 incremental-mode diagnostic arms (`HBR-0624`..`HBR-0627`).
fn hm46_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::IncrementalPrimaryFilesUnsupported { detail } => (
            codes::SWIFT_INCREMENTAL_PRIMARY_FILES_UNSUPPORTED,
            "compile.swift.incremental = primary-files is unsupported: the .swiftdeps \
             container is fragile and opaque and swift-driver owns the cascade (ADR-0020)"
                .to_owned(),
            "set compile.swift.incremental = \"driver\" — the delegate mode plans \
             -incremental with a hermetic state dir and captures the per-file state to \
             the cas; adr-0020 (spike s11) closed primary-file orchestration (HM-46)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::IncrementalStateUnreadable { detail } => (
            codes::SWIFT_INCREMENTAL_STATE_UNREADABLE,
            format!("prior swiftdeps state is unreadable: {detail}"),
            "clear the module's build directory to start a clean incremental state; the \
             plan falls back to a full module rebuild and journals the reason (HM-46, \
             adr-0020)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::IncrementalWmoConflict { detail } => (
            codes::SWIFT_INCREMENTAL_WMO_CONFLICT,
            format!("incremental builds do not mix with whole-module builds: {detail}"),
            "keep compile.swift.incremental = \"driver\" for non-whole-module compilation \
             modes, or drop the setting for the whole-module job; the plan rebuilds the \
             module whole and journals the reason (HM-46, adr-0020)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::IncrementalModeUnknown { detail } => (
            codes::SWIFT_INCREMENTAL_MODE_UNKNOWN,
            format!("compile.swift.incremental carries an unknown value: {detail}"),
            "set compile.swift.incremental to one of driver | primary-files; primary-files \
             is refused per adr-0020, driver is the shipped delegate mode (HM-46)"
                .to_owned(),
            detail.clone(),
        ),
        _ => unreachable!("the pre-HM-46 variants map through their own diagnostic arms"),
    }
}

/// The HM-60 inner-loop profile diagnostic arm (`HBR-0628`).
fn hm60_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::ProfileUnknown { value } => (
            codes::PROFILE_UNKNOWN,
            format!("build profile is unknown: {value}"),
            "use one of the documented profiles (default, dev-loop); the --profile value \
             drives the settings stack's CLI layer (HM-60 A2)"
                .to_owned(),
            value.clone(),
        ),
        _ => unreachable!("the pre-HM-60 variants map through their own diagnostic arms"),
    }
}

/// The HM-61 compile-cache diagnostic arm (`HBR-0629` unavailable,
/// `HBR-0630` malformed remark, `HBR-0631` output store IO).
/// The HM-67 back-deployment diagnostic arm (`HBR-0632`): the consult
/// refuses an unparsable deployment target or an unowned platform.
fn hm67_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::BackdeployTargetInvalid { detail } => (
            codes::BACKDEPLOY_TARGET_INVALID,
            format!("the back-deployment consult is invalid: {detail}"),
            "the deployment target must be a dotted numeric version (the Xcode spelling, e.g. \
             \"14.0\"); the Swift back-deployment library table refuses unparsable targets \
             instead of guessing which libraries the OS ships (HM-67)"
                .to_owned(),
            detail.clone(),
        ),
        other => unreachable!("hm67_diagnostic is called only on the HM-67 variants: {other:?}"),
    }
}

fn hm71_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::MultiPlatformPlanInvalid { detail } => (
            codes::MULTI_PLATFORM_PLAN_INVALID,
            format!("multi-platform compile plan is invalid: {detail}"),
            "a multi-platform target plans one compile plan per supported platform with \
             distinct build dirs; check the target's platforms list and the planner's \
             build-dir derivation (HM-71 A2)"
                .to_owned(),
            detail.clone(),
        ),
        other => unreachable!("hm71_diagnostic is called only on the HM-71 variants: {other:?}"),
    }
}

/// The diagnostic tuple of the HM-114 `DocC` documentation variants
/// (`HBR-0633`..`HBR-0638`).
fn hm114_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::DoccUnavailable { detail } => (
            codes::COMPILE_DOCC_UNAVAILABLE,
            format!("the docc toolchain is unavailable: {detail}"),
            "doc build and doc preview run the real `docc` binary through the process seam \
             and refuse typed on a host that does not ship it; install Xcode or a standalone \
             docc toolchain, or inspect the planned argv without executing it through the \
             plan surface (HM-114)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::DoccCatalogInvalid { detail } => (
            codes::COMPILE_DOCC_CATALOG_INVALID,
            format!("the .docc catalog is invalid: {detail}"),
            "a documentation catalog is a directory named *.docc carrying an Info.plist with \
             CFBundleIdentifier and CFBundleName; restore the missing Info.plist or point \
             the target at the catalog that has one (HM-114)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::DoccCatalogAmbiguous { detail } => (
            codes::COMPILE_DOCC_CATALOG_AMBIGUOUS,
            format!("the target declares more than one .docc catalog: {detail}"),
            "one target documents exactly one catalog; remove the extra .docc directory \
             from the target's source roots or split the target (HM-114)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::HostingBasePathInvalid { detail } => (
            codes::COMPILE_HOSTING_BASE_PATH_INVALID,
            format!("the static hosting base path is invalid: {detail}"),
            "a hosting base path is a rooted URL prefix: it starts with a single slash, \
             carries no .. segment, no protocol-relative double slash and no trailing \
             slash (e.g. /docs); fix the --base-path value (HM-114)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::DoccOutputMissing { detail } => (
            codes::COMPILE_DOCC_OUTPUT_MISSING,
            format!("the docc output is missing or unreadable: {detail}"),
            "every documentation action reads its declared output back into the content \
             store after the tool exits zero; a missing symbol graph or convert output \
             fails closed instead of caching an empty payload — rerun the build and \
             inspect the tool's stderr for the underlying failure (HM-114)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::SymbolGraphSourcesEmpty { detail } => (
            codes::COMPILE_SYMBOL_GRAPH_SOURCES_EMPTY,
            format!("the target has no sources to extract a symbol graph from: {detail}"),
            "symbol-graph-only documentation needs at least one compilable source; add \
             sources to the target or drop the docs request for it (HM-114)"
                .to_owned(),
            detail.clone(),
        ),
        other => unreachable!("hm114_diagnostic is called only on the HM-114 variants: {other:?}"),
    }
}

fn hm61_diagnostic(error: &CompileError) -> (u16, String, String, String) {
    match error {
        CompileError::CompileCacheUnavailable { reason } => (
            codes::COMPILE_CACHE_UNAVAILABLE,
            format!("compiler compile caching is unavailable: {reason}"),
            "the capability probe refused caching (the toolchain lacks the cache-compile-job \
             flags or explicit modules are off); the normal disable path is a journaled \
             fallback, this surfaces only when caching is required (HM-61 A1)"
                .to_owned(),
            reason.clone(),
        ),
        CompileError::CompileCacheRemarkInvalid { detail } => (
            codes::COMPILE_CACHE_REMARK_INVALID,
            format!("a cache-compile-job remark is malformed: {detail}"),
            "the -Rcache-compile-job remark stream must carry a DebugLoc File on every \
             cache-compile-job record; hobereau never silently drops a per-file hit or miss \
             (HM-61 A3)"
                .to_owned(),
            detail.clone(),
        ),
        CompileError::CompileCacheOutputIo { detail } => (
            codes::COMPILE_CACHE_OUTPUT_IO,
            format!("the compile-cache output store failed: {detail}"),
            "the cache write/read seam plumbed through the action (HM-61 A2) reads and writes \
             one file per compile-cache key under <cas_path>/outputs/<key> through the real \
             atomic-write seam; a non-hex key or an IO failure fails closed rather than \
             trusting a poisoned or unreadable cached output"
                .to_owned(),
            detail.clone(),
        ),
        _ => unreachable!("the pre-HM-61 variants map through their own diagnostic arms"),
    }
}

/// Convenience alias for `hbr-compile` results.
pub type CompileResult<T> = Result<T, CompileError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_maps_to_its_registered_code() {
        let cases = [
            (
                CompileError::SourceUnreadable {
                    path: "src/a.c".to_owned(),
                    detail: "missing".to_owned(),
                },
                "HBR-0601",
            ),
            (
                CompileError::DepfileInvalid {
                    detail: "no rule".to_owned(),
                },
                "HBR-0602",
            ),
            (
                CompileError::DepPathOutside {
                    path: "/etc/passwd".to_owned(),
                },
                "HBR-0603",
            ),
            (
                CompileError::ScanOutputInvalid {
                    detail: "no modules".to_owned(),
                },
                "HBR-0604",
            ),
            (
                CompileError::ScanCycle {
                    cycle: "a -> b -> a".to_owned(),
                },
                "HBR-0605",
            ),
            (
                CompileError::ToolFailed {
                    detail: "clang exited 1".to_owned(),
                },
                "HBR-0606",
            ),
            (
                CompileError::OutputInvalid {
                    path: "build/a.o".to_owned(),
                    detail: "missing".to_owned(),
                },
                "HBR-0607",
            ),
            (
                CompileError::KeyInvalid {
                    detail: "absolute path".to_owned(),
                },
                "HBR-0608",
            ),
            (
                CompileError::SourceUnsupported {
                    path: "r.storyboard".to_owned(),
                },
                "HBR-0609",
            ),
            (
                CompileError::SettingUnresolved {
                    setting: "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
                    detail: "cycle".to_owned(),
                },
                "HBR-0610",
            ),
            (
                CompileError::SwiftSettingInvalid {
                    setting: "SWIFT_VERSION".to_owned(),
                    value: "3.0".to_owned(),
                },
                "HBR-0612",
            ),
            (
                CompileError::ModuleProductInvalid {
                    detail: "truncated".to_owned(),
                },
                "HBR-0613",
            ),
            (
                CompileError::CompileCacheUnavailable {
                    reason: "toolchain lacks compile-cache support".to_owned(),
                },
                "HBR-0629",
            ),
            (
                CompileError::CompileCacheRemarkInvalid {
                    detail: "no DebugLoc File".to_owned(),
                },
                "HBR-0630",
            ),
            (
                CompileError::CompileCacheOutputIo {
                    detail: "non-hex key".to_owned(),
                },
                "HBR-0631",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
    }

    #[test]
    fn hm42_variants_map_to_their_registered_codes() {
        let cases = [
            (
                CompileError::ModuleBuilderKindUnsupported {
                    detail: "shared_core (clang)".to_owned(),
                },
                "HBR-0614",
            ),
            (
                CompileError::ScanKindUnknown {
                    detail: "swiftMacroHost".to_owned(),
                },
                "HBR-0615",
            ),
            (
                CompileError::ModuleDefinitionConflict {
                    detail: "shared_core".to_owned(),
                },
                "HBR-0616",
            ),
            (
                CompileError::PcmCommandLineMissing {
                    detail: "shared_core".to_owned(),
                },
                "HBR-0617",
            ),
            (
                CompileError::MixedTargetInvalid {
                    detail: "PlainKit has no swift sources".to_owned(),
                },
                "HBR-0619",
            ),
            (
                CompileError::MacroPackageUntrusted {
                    package: "UntrustedPkg".to_owned(),
                },
                "HBR-3101",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.diagnostic().code().to_string(), code);
        }
    }
}
