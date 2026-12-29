//! The compile seam for `hobereau` (Architecture v2 A.6 "Tools"; the clang
//! action factory is HM-24, the swiftc module factory HM-25): the
//! settings-driven clang argv synthesis and PCH actions whose
//! [`ActionKey`](hbr_cas) preimages carry the toolchain fingerprint, the
//! normalized argv and the sorted input digests (A1), the repo-relative
//! argv whose checkout path appears only inside the two prefix-map flags
//! (A2), the `.d` dependency-file normalization that feeds header
//! invalidation — a header edit changes exactly the dependent translation
//! units' keys — the prefix-header PCH actions whose dependents invalidate
//! exactly when the prefix header or its includes change (A4), the
//! settings-driven swiftc MODULE factory (HM-25: one batch/WMO invocation
//! per module over an output-file-map carrying object, swiftmodule,
//! swiftdeps, dependencies and diagnostics entries; the language mode and
//! strict concurrency derive from the model; the implicit module cache
//! redirects under the fingerprinted dir; the CAS payload is the canonical
//! [`ModuleProduct`] bundle), the tool-diagnostic parser
//! ([`parse_tool_diagnostics`], spans included), and the
//! `compile_commands.json` fragment emission for HM-106.
//!
//! Every tool invocation rides the [`hbr_toolchain::ToolDriver`] seam with
//! a §6-scrubbed env (`EnvPolicy`, `ZERO_AR_DATE=1` included); actions
//! emit their compile products as CAS payloads. The A.5 dependency rules
//! allow only `hbr-diag`, `hbr-fs`, `hbr-cas`, `hbr-graph`, `hbr-model` and
//! `hbr-toolchain` dependencies; the `ToolDriver` trait reaches this crate
//! through the `hbr-toolchain` re-export. Per the A.5 model rule the
//! factories' consumer entry point takes the canonical
//! [`hbr_model::Target`], never importer types.
//!
//! The explicit-module seam is HM-42: the scan-dependencies JSON (the real
//! swift-frontend serializer schema, kind-id pairs over the plan's five
//! module kinds) parses into [`ModuleScanGraph`]; [`module_actions`] merges
//! several targets' scans into one module table — one action per module
//! name, so two targets importing the same module share one action and key
//! (A3) — schedules it topologically (A2) and lowers swift modules to
//! [`SwiftModuleAction`] and clang modules to [`ClangPcmAction`] (the
//! scanner-recorded command line replayed). Slice 2 adds the `@sdk` seam
//! ([`resolve_sdk_externals`]: SDK-external modules resolve through the
//! probed hbr-toolchain SDK or refuse `HBR-0618`; their argv identity rides
//! the SDK fingerprint, never the preimage) and the HM-41 dynamic
//! expansion ([`WorkspaceScanAction`]: the scan settles, the module batch
//! is absorbed; a no-change rebuild re-derives it with zero executions —
//! the scan is cached by sources, flags and SDK). Slice 3 adds TU-level
//! consumption ([`target_module_inputs`]: clang TUs and swiftc TUs load
//! the built PCM/interface files and carry the module actions' keys — A1's
//! TU half — and explicit-module swiftc argvs reference no implicit
//! module cache, A4's T2 policy). The mixed-target seam is HM-43:
//! [`mixed_target_plan`] lowers a mixed `ObjC`/Swift target into phase-
//! ordered actions (clang modules for Swift first, the swift module
//! emitting the generated `-Swift.h` as a declared action output,
//! dependent `ObjC` TUs carrying the swift action's key — A1/A3), the
//! bridging header rides the swift module's key inputs, framework headers
//! resolve through the deterministic root-independent VFS overlay
//! ([`framework_vfs_overlay`], A2), C++ interop flags propagate through
//! the swiftc synthesis (`-cxx-interoperability-mode` + `-Xcc -std=`,
//! A4), and [`sanitize_module_name`] is the identifier modifier. FENCE
//! (HM-25): no macros or file-level incrementality (HM-44/46).
//!
//! The macro seam is HM-44: [`macro_executable_action`] plans a macro
//! target as a host-platform `swiftc -emit-executable` action (no
//! `-target`, no `-sdk`, no module cache — the host identity rides the
//! toolchain fingerprint) keyed in the A.6 `plugin` domain over the R0
//! host-tool contract (ADR-0019: repo-relative argv, both prefix maps,
//! deterministic output; dependents carry the macro action's KEY, never
//! the binary bytes), the fail-closed [`MacroTrust`] policy parsed from
//! the real `[macros]` `trusted` manifest setting (untrusted packages
//! refuse `HBR-3101` before any action exists), the dependent edge
//! ([`MacroPluginInput`]: `-load-plugin-executable <path>#<module>` with
//! the macro key in the dependent's key), and
//! [`discover_toolchain_plugins`] (A4: toolchain-provided plugins come
//! from the probed [`ToolchainLayout`](hbr_toolchain::ToolchainLayout),
//! their argv paths riding `-external-plugin-path` out of the key side).
//!
//! The settings-to-flags catalog is HM-45: [`FLAGS_TABLE`] is the
//! data-driven mapping from build settings to compiler argv — the REAL
//! syntheses ([`swift_compile_argv`], [`clang_compile_argv`]) lower their
//! catalog settings through it and every value outside its documented set
//! fails closed (`HBR-0620`); settings known to affect compilation but
//! not yet mapped ([`KNOWN_UNMAPPED`] plus unmapped warning families)
//! produce the not-supported [`SettingNotice`] (`HBR-0621`) on
//! [`TargetCompilePlan::notices`] and the doctor's `--settings-coverage`
//! report — never a silent drop (A2); `LLVM_LTO` decides through
//! [`lto_decision`], whose peregrine (and ambiguous-`auto`) refusal cites
//! the upstream gap with `HBR-0622` (A3); sanitizer builds plan
//! [`SanitizerEmbedAction`] runtime-library embeds resolved through the
//! probed toolchain's clang resource dir (A4, `HBR-0623` when absent).
//!
//! The file-granular incremental seam is HM-46: [`SwiftIncremental`] is the
//! `compile.swift.incremental` policy (`driver | primary-files`, `Off` when
//! the key is absent) and the REAL module factory lowers it — `driver`
//! mode (the shipped one, per the spike ADR
//! `docs/adr/0020-s11-swiftdeps-incremental.md`) appends `-incremental` to
//! the module's single driver invocation, declares the output-file-map's
//! per-source `.swiftdeps` state files as action outputs captured into the
//! CAS payload (so the state dir is durable content and the per-file
//! digest delta between builds is measurable without reading the graph),
//! and falls back to the full module rebuild with a journaled
//! `Event::Fallback` when a prior state file fails the [`check_swiftdeps_stamp`]
//! container check (`HBR-0625`) or the whole-module compilation mode makes
//! the pair incoherent (`HBR-0626`); `primary-files` refuses `HBR-0624` —
//! the `.swiftdeps` container is fragile and opaque and swift-driver owns
//! the cascade. The recorded real container flows through the T2 suites
//! from `fixtures/swiftdeps/` (PROVENANCE.md carries the source and the
//! tool version stamp).

#![deny(missing_docs)]

mod actions;
mod backdeploy;
mod clang;
mod compile_cache;
mod depfile;
mod dev_loop;
mod diagnostics;
mod docc;
mod error;
mod filemap;
mod flags;
mod incremental;
mod macros;
mod mixed;
mod scan;
mod sdk;
mod swift;
mod target;
mod workspace;

pub use actions::{
    ClangAction, ClangPcmAction, ClangUnit, CompileConfig, ModuleBuildAction, OverlayFile,
    PchAction, PchInput, PchUnit, SanitizerEmbedAction, ScanAction, SwiftHeaderInput,
    SwiftModuleAction, SwiftUnit, SwiftcAction, TuModuleInput, clang_action, module_actions,
    pch_action, sanitizer_embed_action, scan_action, swift_module_actions, swiftc_action,
    target_module_inputs,
};
pub use backdeploy::backdeploy_swift_libraries;
pub use clang::{ClangCompilePlan, CompileCommandFragment, clang_compile_argv, source_language};
pub use compile_cache::{
    CacheRemark, CacheRemarkKind, CacheVerifyVerdict, CompileCacheCaps, CompileCacheFreshFn,
    CompileCacheLookupOutcome, CompileCacheOutput, CompileCacheProbeFn, CompileCacheProbeInput,
    CompileCacheReason, CompileCacheVerdict, CompileCacheVerifyOutcome, CompileCacheVerifyPolicy,
    DirCompileCacheOutput, cache_remark_counts, cas_path, compile_cache_fallback_event,
    compile_cache_lookup, compile_cache_mismatch_event, compile_cache_probe, compile_cache_verify,
    default_probe, emit_cache_remarks, parse_compile_cache_remarks, require_compile_cache,
    should_sample_verify, verify_cache_hit,
};
pub use depfile::normalize_depfile;
pub use dev_loop::{
    DevLoopFastPathInput, DevLoopVerdict, FastPathReason, Profile, dev_loop_fast_path,
    dev_loop_pairs,
};
pub use diagnostics::parse_tool_diagnostics;
pub use docc::{
    CatalogDetection, DoccConvertAction, DoccOptions, DoccPlan, HostingReport, SymbolGraphAction,
    SymbolGraphTool, SynthesizedCatalog, apply_hosting_transform, detect_catalogs, docc_plan,
    docc_tree_digest, validate_hosting_base_path,
};
pub use error::{CompileError, CompileResult};
pub use filemap::{module_map_file, output_file_map, output_file_map_in};
pub use flags::{
    CompilerFamily, FLAGS_TABLE, FlagEntry, FlagRule, KNOWN_UNMAPPED, LinkBackend, LtoDecision,
    PLUMBING_SETTINGS, Sanitizer, SettingNotice, clang_resource_dir, classify_setting,
    lto_decision, sanitizer_runtime_path, sanitizers_requested, settings_notices,
};
pub use incremental::{
    SwiftIncremental, check_swiftdeps_stamp, swiftdeps_paths, swiftdeps_paths_in,
};
pub use macros::{
    MacroAction, MacroDependency, MacroPluginInput, MacroTrust, MacroUnit, ToolchainPlugin,
    discover_toolchain_plugins, macro_executable_action, macro_target_action, plugin_search_paths,
};
pub use mixed::{
    HeaderArtifact, MixedPhase, MixedPhaseKind, MixedTargetPlan, framework_vfs_overlay,
    mixed_target_plan, sanitize_module_name,
};
pub use scan::{ModuleScanGraph, ModuleScanNode, ScanModuleKind, parse_scan_dependencies};
pub use sdk::{SdkExternal, SdkResolved, resolve_sdk_externals};
pub use swift::{
    ModuleProduct, SwiftCompilePlan, module_cache_path, parse_as_library, parses_as_library,
    swift_compile_argv,
};
pub use target::{
    ObjectArtifact, PlatformCompilePlan, TargetCompilePlan, multi_platform_compile_plans,
    target_compile_actions, target_compile_plan, target_compile_plan_with_plugins,
    target_module_name,
};
pub use workspace::WorkspaceScanAction;
