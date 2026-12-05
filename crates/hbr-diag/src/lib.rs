//! Stable HBR-xxxx diagnostic codes, typed diagnostics and human+JSON
//! rendering for hobereau. This is the workspace-wide observability seam:
//! every crate's errors map into [`Diagnostic`], and every diagnostic renders
//! to human text or a golden-stable JSON object (docs/ARCHITECTURE.md §8).
//!
//! The append-only code registry lives in `crates/hbr-diag/registry.toml` and
//! is embedded into the crate at compile time ([`registry`]). Codes are never
//! reused or renumbered (§8); validation rejects duplicates, gaps in the
//! ascending order, and codes outside their owner crate's range.

#![deny(missing_docs)]

mod code;
mod diagnostic;
mod error;
mod registry;
mod render;
mod report;

pub use code::Code;
pub use diagnostic::Diagnostic;
pub use error::DiagError;
pub use registry::{Registry, RegistryEntry, registry};
pub use render::{render_human, render_json, render_report_human, render_report_json};
pub use report::Report;
