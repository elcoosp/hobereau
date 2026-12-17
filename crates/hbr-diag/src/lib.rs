//! Stable HBR-xxxx diagnostic codes, typed diagnostics, severity levels,
//! source spans and multi-format rendering for hobereau. This is the
//! workspace-wide observability seam: every crate's errors map into
//! [`Diagnostic`], and every diagnostic renders to human text (with source
//! snippets), the golden-stable JSON schema v1, SARIF 2.1.0 or LSP/BSP
//! JSON (docs/ARCHITECTURE.md A.10; milestones/HM-06.md).
//!
//! The append-only code registry lives in `crates/hbr-diag/registry.toml` and
//! is embedded into the crate at compile time ([`registry()`]). Codes are never
//! reused or renumbered (§8); validation rejects duplicates, gaps in the
//! ascending order, and codes outside their owner crate's declared
//! `[[block]]` ranges. The code constants every crate consumes are generated
//! from that registry into [`codes`] (regenerate with `cargo xtask codegen`).

#![deny(missing_docs)]

mod code;
pub mod codegen;
pub mod codes;
mod diagnostic;
mod error;
pub mod registry;
mod render;
mod report;
pub mod severity;
pub mod source;
pub mod span;

pub mod compiler;
pub use code::Code;
pub use codegen::generate_codes;
pub use compiler::{
    UndefinedSymbol, UndefinedSymbols, parse_text_diagnostics, parse_undefined_symbols,
};
pub use diagnostic::Diagnostic;
pub use error::DiagError;
pub use registry::{Block, Registry, RegistryEntry, registry};
pub use render::{
    render_human, render_human_colored, render_human_with, render_json, render_lsp,
    render_report_human, render_report_json, render_sarif,
};
pub use report::Report;
pub use severity::Severity;
pub use source::SourceMap;
pub use span::{Fix, Label, Position, Span, TextEdit};
