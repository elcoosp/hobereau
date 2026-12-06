//! The Apple toolchain seam for hobereau (docs/ARCHITECTURE.md §12 HM-06):
//! the [`probe()`](probe::probe) resolving the developer dir directly from
//! `DEVELOPER_DIR` (never spawning `xcrun`, A1) or via one `xcode-select
//! -p` behind the [`ToolDriver`] seam, BLAKE3
//! tree [`fingerprint()`](fingerprint::fingerprint)s stable across
//! identical layouts (A2), the §6 [`ToolEnv`] whitelist scrubber and the
//! per-check [`DoctorReport`](doctor::DoctorReport) (A3).
//!
//! Since HM-07 the spawn seam (the [`ToolDriver`] trait, the
//! [`RealDriver`], request and response types) lives in the production
//! hbr-exec crate — the v1 `RealDriver` here was torn down and this crate
//! no longer depends on hbr-fixtures at all (F11 fixed).

#![deny(missing_docs)]

pub mod doctor;
mod env;
mod error;
mod fingerprint;
pub mod probe;

pub use env::ToolEnv;
pub use error::{ToolchainError, ToolchainResult};
pub use fingerprint::{Fingerprints, fingerprint};
pub use probe::{REQUIRED_TOOLS, ToolchainLayout, probe};

// Downstream crates whose DAG edge points at hbr-toolchain (hbr-swiftpm,
// hbr-compile/hbr-link) reach the §5.4 spawn seam from here; since HM-07
// the trait and both drivers are the hbr-exec types (v2 dependency rule:
// hbr-toolchain <- diag, fs, exec — never fixtures).
pub use hbr_exec::{RealDriver, ToolDriver, ToolRequest, ToolResponse};
