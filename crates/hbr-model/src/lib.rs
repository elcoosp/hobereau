//! The canonical build IR for `hobereau` (docs/ARCHITECTURE.md §5.6, §12
//! HM-07): the closed [`Product`] and [`Platform`] sets, the [`Target`]
//! record, the ordered [`SettingsStack`] with `$(VAR)` / `$(VAR:identifier)`
//! expansion and the `hobereau.toml` [`Manifest`] loader (§7).
//!
//! Importers lower INTO this model; the graph, compile, link and bundle
//! crates consume ONLY it, so no importer types leak past `hbr-model`.
//! Unknown product types and platforms fail closed with registered HBR
//! diagnostics (HM-07 A3), never a silent skip.

#![deny(missing_docs)]

mod error;
mod manifest;
mod product;
mod settings;
mod target;

pub use error::{ModelError, ModelResult};
pub use manifest::{
    BuildSection, CacheSection, LinkBackend, LinkSection, Manifest, Project, ToolchainSection,
};
pub use product::{Platform, Product};
pub use settings::{SettingsLayer, SettingsStack};
pub use target::Target;
