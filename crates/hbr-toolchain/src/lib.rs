//! The Apple toolchain seam for hobereau (docs/ARCHITECTURE.md §12 HM-06):
//! the [`probe()`](probe::probe) resolving the developer dir directly from
//! `DEVELOPER_DIR` (never spawning `xcrun`, A1) or via one `xcode-select
//! -p` behind the [`ToolDriver`] seam, BLAKE3
//! tree [`fingerprint()`](fingerprint::fingerprint)s stable across
//! identical layouts (A2), the §6 [`ToolEnv`] whitelist scrubber, the
//! [`RealDriver`] (the only `std::process::Command` site besides hbr-fs'
//! reflink helper, §5.4) and the per-check
//! [`DoctorReport`](doctor::DoctorReport) (A3).

#![deny(missing_docs)]

pub mod doctor;
mod driver;
mod env;
mod error;
mod fingerprint;
pub mod probe;

pub use driver::RealDriver;
pub use env::ToolEnv;
pub use error::{ToolchainError, ToolchainResult};
pub use fingerprint::{Fingerprints, fingerprint};
pub use probe::{REQUIRED_TOOLS, ToolchainLayout, probe};

// Downstream crates whose DAG edge points at hbr-toolchain (hbr-swiftpm,
// HM-08, hbr-compile/hbr-link, HM-09/HM-10) reach the §5.4 testability
// seam from here; the trait itself lives in hbr-fixtures, which this
// crate already depends on.
pub use hbr_fixtures::{ToolDriver, ToolRequest, ToolResponse};
// HM-10: the §5.5 probe signature takes a `&FixtureSet`; hbr-link reaches
// it through this re-export so the strict DAG (§3) stays edge-exact.
pub use hbr_fixtures::FixtureSet;
