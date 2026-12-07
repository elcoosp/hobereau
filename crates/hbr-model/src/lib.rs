//! The canonical build IR for `hobereau` (HM-18; A.5 row `hbr-model`):
//! the [`Workspace`] → [`Project`] → [`Target`] tree with typed
//! [`Dependency`] edges and ordered build phases, the `non_exhaustive`
//! nine-kind [`Product`] set, [`ImportProvenance`] with spans for
//! diagnostics, validation (dependency cycles with their path, duplicate
//! names, missing sources) and the schema-versioned deterministic dump
//! (`Workspace::dump_json`).
//!
//! Importers lower INTO this model; the graph, compile, link and bundle
//! crates consume ONLY it, so no importer types leak past `hbr-model`
//! (HM-18 A1, enforced by a dependency-DAG test). Unknown product types
//! and platforms fail closed with registered HBR diagnostics (HM-18 A2),
//! never a silent skip. The `hobereau.toml` [`Manifest`] loader (A.11,
//! HM-20 grows it) and the [`SettingsStack`] with `$(VAR)` /
//! `$(VAR:identifier)` expansion remain part of the crate.

#![deny(missing_docs)]

mod dependency;
mod error;
mod manifest;
mod product;
mod project;
mod provenance;
mod settings;
mod target;
mod workspace;

pub use dependency::{Dependency, DependencyKind};
pub use error::{ModelError, ModelResult};
pub use manifest::{
    BuildSection, CacheSection, LinkBackend, LinkSection, Manifest, ProjectSection,
    ToolchainSection,
};
pub use product::{Platform, Product};
pub use project::Project;
pub use provenance::{ImportProvenance, Importer, Span};
pub use settings::{SettingsLayer, SettingsStack};
pub use target::{BuildPhase, PhaseKind, Target};
pub use workspace::{WORKSPACE_SCHEMA, Workspace};
