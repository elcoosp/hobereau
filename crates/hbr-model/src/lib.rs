//! The canonical build IR for `hobereau` (HM-18; A.5 row `hbr-model`):
//! the [`Workspace`] → [`Project`] → [`Target`] tree with typed
//! [`Dependency`] edges (HM-66 adds the per-edge platform filter) and
//! ordered build phases, the `non_exhaustive` nine-kind [`Product`] set,
//! [`ImportProvenance`] with spans for diagnostics, validation
//! (dependency cycles with their path, duplicate names, missing sources)
//! and the schema-versioned deterministic dump (`Workspace::dump_json`).
//!
//! Importers lower INTO this model; the graph, compile, link and bundle
//! crates consume ONLY it, so no importer types leak past `hbr-model`
//! (HM-18 A1, enforced by a dependency-DAG test). Unknown product types
//! and platforms fail closed with registered HBR diagnostics (HM-18 A2),
//! never a silent skip. HM-66 lifts the phase-1 macOS-arm64 fence into
//! the first-class platform model ([`Platform`], [`Environment`],
//! [`Arch`], [`Destination`]): the triple, the SDK name, the linker
//! `-platform_version` name and the deployment-target setting derive
//! from one value (ADR-0008 — the model is data; the non-macOS build
//! paths stay release-fenced per release train). The layered build settings (HM-19) — the
//! [`SettingsStack`] with full macro expansion and modifiers, conditional
//! settings, the hermetic builtins under `.hobereau/build` and the
//! attributed [`SettingsCatalog`] — compose [`Project::settings`] /
//! [`Target::settings`] into a target's effective settings; the
//! `hobereau.toml` [`Manifest`] loader (A.11) remains part of the crate
//! and grows into the layered configuration with HM-20. HM-37 adds the
//! typed phase payloads ([`PhasePayload`], [`FileSettings`],
//! [`CopyDestination`], [`ScriptPhase`], [`ScriptRule`]) and the typed
//! linker flags ([`LinkFlags`]); script records never execute until the
//! HM-52 trust model clears them. HM-38 adds the typed scheme records
//! ([`Scheme`], [`BuildableRef`], [`TestAction`], [`LaunchAction`],
//! [`ArchiveAction`]) and the [`DestinationSpec`]; the parsers ride the
//! importers, the records stay data.

#![deny(missing_docs)]

mod config;
mod credential;
mod dependency;
mod error;
mod linkflags;
mod manifest;
mod phase;
mod platform;
mod product;
mod product_type;
mod project;
mod provenance;
pub mod scale;
mod scheme;
pub mod secret;
mod settings;
mod target;
mod workspace;

pub use config::config_layers;
pub use config::{
    CONFIG_SCHEMA_VERSION, ChangeKind, ConfigKind, ConfigOrigin, ConfigResolution, ConfigValue,
    EffectiveConfig, EffectiveEntry, LayeredConfig, MigrationChange, MigrationReport,
    MigrationStep, RESERVED_TABLES, config_json_schema, migrate_config, schema_config_keys,
};
pub use credential::{CredentialSource, SigningCredential, read_credential_file};
pub use dependency::{Dependency, DependencyKind};
pub use error::{ModelError, ModelResult};
pub use linkflags::{LinkFlag, LinkFlags, LinkFlagsRefusal};
pub use manifest::{
    BuildSection, CacheSection, CompileSection, LinkBackend, LinkSection, MacrosSection, Manifest,
    ProjectSection, ReservedTable, ScriptsSection, SwiftCompileSection, SwiftIncrementalMode,
    ToolchainSection,
};
pub use phase::{
    CopyDestination, CopyToken, FileSettings, HeaderVisibility, Linkage, PhasePayload, ScriptPhase,
    ScriptRule,
};
pub use platform::{Arch, CatalystVersionMap, Destination, Environment, Platform};
pub use product::Product;
pub use product_type::{
    MachOType, ProductTypeSpec, SUPPORTED, UNIVERSAL_BUNDLE_PLIST_KEYS, UNSUPPORTED,
    UnsupportedProductType, from_product_type, spec,
};
pub use project::Project;
pub use provenance::{ImportProvenance, Importer, Span};
pub use scale::{
    ClosureSelection, LoadReport, declared_edges, dependents_edges, select_closure, touched_set,
};
pub use scheme::{
    ArchiveAction, BuildAction, BuildFor, BuildableRef, CommandLineArgument, DestinationSpec,
    EnvironmentVariable, LaunchAction, SanitizerKind, Sanitizers, Scheme, SchemeAction,
    SchemeBuildEntry, TestAction, Testable,
};
pub use secret::Secret;
pub use settings::{
    CANONICAL_LAYERS, SettingSpec, SettingType, SettingsCatalog, SettingsContext, SettingsLayer,
    SettingsStack, layer_names, resolved_settings, swift_module_name, target_settings_stack,
};
pub use target::{BuildPhase, PhaseKind, Target};
pub use workspace::{WORKSPACE_SCHEMA, Workspace};
