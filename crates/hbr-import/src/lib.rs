//! Legacy ecosystem import for hobereau: onboarding detection, the
//! unsupported-feature registry and the deterministic import report
//! (docs/ARCHITECTURE.md A.5/P2/P5, HM-54).
//!
//! Milestone pins, quoted verbatim from `milestones/HM-54.md`:
//!
//! > **A1** "init writes a manifest that validates against the schema and
//! > never overwrites an existing manifest without --force."
//! > **A2** "The import report enumerates each unsupported feature with
//! > its HBR code, planned milestone and workaround; every
//! > known-unsupported fixture is reported."
//! > **A3** "Report output is deterministic."
//!
//! The crate is the data layer behind `hobereau init` and `hobereau
//! import-report` (the CLI wiring lives in `hbr-cli`, HM-54's lane is
//! developer experience):
//!
//! - [`detect`] — the deterministic scan for `Package.swift`, `*.xcodeproj`
//!   and `*.xcworkspace` inputs at one root ([`Detection`]).
//! - [`registry`] — the unsupported-feature registry: one static,
//!   doc-shared table of features, each with its severity, HBR code,
//!   planned milestone and workaround ([`registry::REGISTRY`]; HM-117
//!   generates the docs page from this data via
//!   [`registry::registry_json`]).
//! - [`report`] — the static analysis: lower each detected input through
//!   the real importer seams (`hbr_swiftpm::parse_manifest`,
//!   `hbr_pbxproj::import_project_str`), match it against the registry and
//!   render the human/JSON report with the readiness score
//!   ([`report::ImportReport`]).
//! - [`error`] — the typed error enum mapped to the registry's
//!   `HBR-29xx` block; parser diagnostics ride through with the owning
//!   importer's code ([`error::ImportError`]).
//! - [`pods`] — the `CocoaPods` import (HM-113): the recorded digest table
//!   over the generated `[CP]` script variants and the native lowering;
//!   unknown variants refuse under the real trust model.
//!
//! FENCE (HM-54): no migration of settings into the manifest beyond
//! overrides — the report never edits project files, and implementing an
//! unsupported feature early is a defect, not a finding.
//! HM-113 sharpens the `CocoaPods` leg: the generated `[CP]` scripts no
//! longer ride the unsupported-feature path at all — the recorded
//! variants lower to native copy actions (A1) and the Pods xcconfig
//! layers apply through the real base-configuration import (A2).

#![deny(missing_docs)]

pub mod carthage;
pub mod detect;
pub mod error;
pub mod pods;
pub mod registry;
pub mod report;
pub mod xcodegen;
pub mod yamlish;

pub use carthage::{
    CarthageFramework, apply_carthage_linkage, discover_xcframeworks, refuse_if_tuist,
};

pub use detect::{Detection, ProjectKind};
pub use error::{ImportError, ImportResult};
pub use pods::{KNOWN_PODS_SCRIPTS, KnownPodsScript, PodsScriptKind, PodsScriptReport};
pub use registry::{FeatureEntry, REGISTRY, Severity, registry_json};
pub use report::{DetectionJson, Finding, ImportReport, REPORT_SCHEMA, Readiness, analyze};
pub use xcodegen::{import_xcodegen, import_xcodegen_str};
