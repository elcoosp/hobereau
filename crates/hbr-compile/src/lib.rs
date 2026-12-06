//! The compile seam for `hobereau` (docs/ARCHITECTURE.md §12, HM-09): the
//! swiftc/clang action factories whose [`ActionKey`](hbr_cas) preimages
//! carry the toolchain fingerprint, the normalized argv and the sorted
//! input digests (A3), the `.d` dependency-file normalization that feeds
//! header invalidation — a header edit changes exactly the dependent
//! translation units' keys (A1) — and the explicit-module scan graph
//! (`swift-frontend -frontend -scan-dependencies` JSON → topological
//! waves → `-explicit-swift-module-map-file`, `-Xcc -fmodule-file=`) where
//! cycles fail closed with an HBR diagnostic (A2).
//!
//! Every tool invocation rides the §5.4 [`hbr_toolchain::ToolDriver`]
//! seam with a §6-
//! scrubbed env; actions emit their compile products as CAS payloads.
//! The DAG (§3) allows only `hbr-diag`, `hbr-fs`, `hbr-cas`, `hbr-graph`,
//! `hbr-model` and `hbr-toolchain` dependencies; the `ToolDriver` trait
//! reaches this crate through the `hbr-toolchain` re-export. Per the §5.6
//! rule the factories' consumer entry point takes the canonical
//! [`hbr_model::Target`], never importer types.
//!
//! FENCE (phase 2, not implemented here): Swift ABI-boundary pruning,
//! .swiftdeps tier-2 keying, per-file cross-module pruning.

#![deny(missing_docs)]

mod actions;
mod depfile;
mod error;
mod filemap;
mod scan;
mod target;

pub use actions::{
    ClangAction, ClangUnit, CompileConfig, ScanAction, SwiftModuleAction, SwiftUnit, clang_action,
    scan_action, swift_module_actions, swiftc_action,
};
pub use depfile::normalize_depfile;
pub use error::{CompileError, CompileResult};
pub use filemap::{module_map_file, output_file_map};
pub use scan::{ModuleScanGraph, ModuleScanNode, parse_scan_dependencies};
pub use target::target_compile_actions;
