//! The `SwiftPM` seam for `hobereau` (docs/ARCHITECTURE.md §12, HM-08): the
//! declarative `Package.swift` subset parser that parses with zero
//! subprocess calls (A1), the `swift package dump-package` fallback driven
//! through the [`hbr_toolchain::ToolDriver`] seam with a §6-scrubbed env
//! and BLAKE3 digest keying (A1, "CAS-cached by manifest digest"),
//! `Package.resolved` pin handling where unpinned remote dependencies fail
//! closed (A2), and the lowering of the target graph into
//! [`hbr_model::Target`]s including test targets and resource bundles
//! (A3).
//!
//! The DAG (§3) allows only `hbr-diag`, `hbr-model` and `hbr-toolchain`
//! dependencies; the `ToolDriver` trait reaches this crate through the
//! `hbr-toolchain` re-export.

#![deny(missing_docs)]

mod dump;
mod error;
mod lower;
mod manifest;
mod resolved;

pub use dump::{DumpCache, load_package, manifest_digest};
pub use error::{SwiftpmError, SwiftpmResult};
pub use lower::lower_package;
pub use manifest::{
    DependencyDecl, PackageManifest, PlatformDecl, ProductDecl, ProductKind, ResourceDecl,
    ResourceRule, TargetDecl, TargetDependency, TargetKind, UnsupportedReason, parse_manifest,
};
pub use resolved::{PackageResolved, Pin, identity_for_url};
