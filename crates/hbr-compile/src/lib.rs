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
//! scanner-recorded command line replayed). FENCE (HM-24): the clang TU
//! factory still maps `CLANG_ENABLE_MODULES` onto the single `-fmodules`
//! flag only — TU-level PCM consumption is HM-42 slice 3. FENCE (HM-25):
//! no macros or file-level incrementality (HM-44/46).

#![deny(missing_docs)]

mod actions;
mod clang;
mod depfile;
mod diagnostics;
mod error;
mod filemap;
mod scan;
mod swift;
mod target;

pub use actions::{
    ClangAction, ClangPcmAction, ClangUnit, CompileConfig, ModuleBuildAction, PchAction, PchInput,
    PchUnit, ScanAction, SwiftModuleAction, SwiftUnit, SwiftcAction, clang_action, module_actions,
    pch_action, scan_action, swift_module_actions, swiftc_action,
};
pub use clang::{ClangCompilePlan, CompileCommandFragment, clang_compile_argv, source_language};
pub use depfile::normalize_depfile;
pub use diagnostics::parse_tool_diagnostics;
pub use error::{CompileError, CompileResult};
pub use filemap::{module_map_file, output_file_map};
pub use scan::{ModuleScanGraph, ModuleScanNode, ScanModuleKind, parse_scan_dependencies};
pub use swift::{
    ModuleProduct, SwiftCompilePlan, module_cache_path, parse_as_library, swift_compile_argv,
};
pub use target::{ObjectArtifact, TargetCompilePlan, target_compile_actions, target_compile_plan};
