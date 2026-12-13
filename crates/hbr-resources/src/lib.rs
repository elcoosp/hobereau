//! The resource compilers for hobereau: the HM-72 data-driven
//! `ResourceRule` registry, the deterministic native compilers for the
//! plist/strings/string-catalog families, the `.lproj` development-region
//! inference and audit, `.xcprivacy` validation, the cached-action
//! consult over the HM-10 action cache, the HM-73 actool
//! asset-catalog delegation, the HM-75 ibtool storyboard/xib
//! delegation, the HM-76 metal shader delegation and the HM-77 Core
//! Data / App Intents / privacy-aggregation delegation — all through the
//! [`hbr_toolchain::ToolDriver`]
//! seam (argv shapes, XML diagnostics, cached consults).
//!
//! The native engines are pure Rust over the input bytes: they never
//! spawn a tool, so every output is byte-identical across runs and
//! checkout roots (A2/R0). The delegated asset/IB/metal compiles are the
//! spawn paths: they ride the caller-supplied
//! [`hbr_toolchain::ToolDriver`]
//! only, and refuse
//! typed (`HBR-1318`/`HBR-1323`/`HBR-1327`) on hosts without the tool.

#![deny(missing_docs)]

mod action;
mod assets;
mod catalog;
mod error;
mod ib;
mod lproj;
mod metal;
mod models;
mod plist;
mod privacy;
mod rule;
mod strings;
mod value;

pub use action::{
    CachedResources, EngineStamp, ResourceKeyInput, ResourceOutput, compile_resources,
    compile_resources_cached, compile_resources_with_driver, resource_state_key,
};
pub use assets::{
    ACTOOL_PARTIAL_INFO_PLIST, ACTOOL_TOOL, AssetCatalogOutput, AssetDiagnosticSeverity,
    AssetToolDiagnostic, AssetsCompileOptions, CachedAssetCatalog, MergeReport, ResourceCache,
    actool_argv, actool_platform_name, assets_state_key, compile_asset_catalog,
    compile_asset_catalog_cached, merge_partial_info_plist, validate_catalog_contents,
};
pub use catalog::{CatalogCompileOptions, CatalogOutput, compile_catalog};
pub use error::{ResourceError, ResourceResult};
pub use ib::{
    CachedIb, IB_INTERMEDIATE_DIR, IBTOOL_PARTIAL_INFO_PLIST, IBTOOL_TOOL, IbAction, IbActionKind,
    IbCompileOptions, IbOutput, IbToolDiagnostic, compile_ib_catalogs, compile_ib_catalogs_cached,
    ib_actions, ib_compile_argv, ib_link_argv,
};
pub use lproj::{audit_development_region, infer_development_region};
pub use metal::{
    CachedMetal, METAL_DEFAULT_LIB, METAL_INTERMEDIATE_DIR, METAL_TOOL, MetalAction,
    MetalActionKind, MetalCompileOptions, MetalDebugInfo, MetalOutput, compile_metal_shaders,
    compile_metal_shaders_cached, metal_actions, metal_compile_argv, metal_link_argv,
    mtl_settings_flags,
};
pub use models::{
    APPINTENTS_TOOL, CachedModels, MAPC_TOOL, MOMC_TOOL, ModelsAction, ModelsActionKind,
    ModelsCompileOptions, ModelsOutput, PrivacyAggregate, aggregate_privacy_manifests,
    app_intents_argv, compile_models, compile_models_cached, discover_privacy_manifests,
    mapc_compile_argv, model_actions, momc_compile_argv,
};
pub use plist::{
    PLIST_ENGINE_VERSION, compile_plist, parse_binary_plist, parse_xml_plist, write_binary_plist,
};
pub use privacy::{
    AccessedApiType, CollectedDataType, PRIVACY_ENGINE_VERSION, PrivacyReport,
    REQUIRED_REASON_SETS, validate_xcprivacy,
};
pub use rule::{
    Engine, NativeEngine, ResourceOutputPlan, ResourceRule, ResourceRuleSet, ToolEngine,
};
pub use strings::{
    STRINGS_ENGINE_VERSION, STRINGSDICT_ENGINE_VERSION, compile_strings, compile_stringsdict,
    parse_strings,
};
pub use value::{PlistValue, parse_apple_date};
