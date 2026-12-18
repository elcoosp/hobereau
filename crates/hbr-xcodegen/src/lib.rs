//! hbr-xcodegen — Xcode project generation and lossless editing
//! (HM-110).
//!
//! The crate turns a canonical [`hbr_model::Project`] into a
//! deterministic, objectVersion-77 `.xcodeproj` (A1: the generated
//! `project.pbxproj` lowers through the real `hbr-pbxproj` import stack
//! back to the source model) and edits existing pbxproj documents
//! through the lossless CST without disturbing unrelated bytes (A3).
//!
//! The generation shape is deliberately narrow and honest:
//!
//! - **Synchronized folders** (`PBXFileSystemSynchronizedRootGroup`,
//!   objectVersion 77): every target's files are disk-backed — the
//!   generator plans each folder with the SAME `hbr_pbxproj::sync`
//!   enumeration the importer runs, so files on disk that the model does
//!   not claim become typed membership exceptions, and a model file that
//!   is not on disk refuses (`HBR-2501`). Synchronized membership is
//!   Xcode's own v16+ shape: the navigator shows the real directory.
//! - **Script-driven targets**: Xcode builds nothing itself. Every
//!   target carries one `PBXShellScriptBuildPhase` invoking `hobereau
//!   build` (the external-build posture of the scope; `alwaysOutOfDate`
//!   = YES because freshness is hobereau's decision). A `PBXLegacyTarget`
//!   is never emitted — the real lowering refuses it (`HBR-0420`,
//!   ADR-0017 decision 4), so the external build target is a
//!   `PBXAggregateTarget` ("Hobereau") plus the per-target script phases.
//! - **Deterministic object ids** (A2): every id is the BLAKE3 digest of
//!   the object's semantic identity (`isa|name|role`), so two runs — and
//!   two checkouts — emit byte-identical documents, and an unrelated
//!   edit never renames an object.
//! - **Schemes**: one shared `.xcscheme` per native target, parseable by
//!   the real `hbr_pbxproj::import_scheme` reader (A4: `xcodebuild
//!   -list` shows the expected schemes — the T3 lane runs that on macOS
//!   CI).
//!
//! Round-trip contract (A1): [`generate_project`] refuses a model it
//! cannot represent (typed `HBR-2501`), normalizes what import defines
//! (target order is the imported name-sorted order, paths carry the
//! `@repo/` anchor import renders, `MACOSX_DEPLOYMENT_TARGET`/`SDKROOT`
//! ride the settings import reads them from) and exposes the normalized
//! form as [`canonicalize`] — `generate → import` equals the canonical
//! model exactly, and the report records every normalization applied.

pub mod canonical;
pub mod compat;
pub mod edit;
pub mod error;
pub mod generate;
pub mod ids;

pub use canonical::{CanonicalModel, CanonicalTarget, SyncGroupPlan, canonicalize};
pub use compat::{
    Action, Invocation, ListDocument, Query, SettingsDocument, parse_invocation, render_list_json,
    render_list_text, render_settings_json, render_settings_text,
};
pub use edit::{EditReport, Splice, set_project_build_setting, set_target_build_setting};
pub use error::{XcodegenError, XcodegenResult};
pub use generate::{GenerateOptions, GenerateReport, GeneratedProject, generate_project};
pub use ids::IdAllocator;
