//! Native resource compilers for hobereau (HM-72): the data-driven
//! `ResourceRule` registry, the deterministic native compilers for the
//! plist/strings/string-catalog families, the `.lproj` development-region
//! inference and audit, `.xcprivacy` validation and the cached-action
//! consult over the HM-10 action cache.
//!
//! Every native engine is pure Rust over the input bytes: it never spawns
//! a tool (A4 — no `actool`/`ibtool` delegation exists in this crate, and
//! a `Tool`-engine rule asked to compile refuses typed), so every output
//! is byte-identical across runs and checkout roots (A2/R0). Rule engines
//! are keyed by name and version in the action state key
//! (`Domain::Resource`), so a compiler change recompiles.

#![deny(missing_docs)]

mod action;
mod catalog;
mod error;
mod lproj;
mod plist;
mod privacy;
mod rule;
mod strings;
mod value;

pub use action::{
    CachedResources, EngineStamp, ResourceKeyInput, ResourceOutput, compile_resources,
    compile_resources_cached, resource_state_key,
};
pub use catalog::{CatalogCompileOptions, CatalogOutput, compile_catalog};
pub use error::{ResourceError, ResourceResult};
pub use lproj::{audit_development_region, infer_development_region};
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
