//! The Apple toolchain seam for hobereau (docs/ARCHITECTURE.md §12
//! HM-16): the [`probe()`](probe::probe) resolving the developer dir
//! directly from `DEVELOPER_DIR` (never spawning `xcrun`, A1) or via one
//! `xcode-select -p` behind the [`ToolDriver`] seam (which lives in the
//! production crate `hbr-exec`, HM-07/ADR-0001), BLAKE3 tree
//! [`fingerprint()`](fingerprint::fingerprint)s stable across identical
//! layouts (A2), and the per-check [`DoctorReport`](doctor::DoctorReport)
//! (A3).
//!
//! The §6 environment whitelist is [`hbr_exec::EnvPolicy`]: it moved to
//! `hbr-exec` with the spawn seam, and the types are re-exported here for
//! the probe/doctor signatures only.

#![deny(missing_docs)]

pub mod doctor;
mod error;
mod fingerprint;
pub mod probe;

pub use error::{ToolchainError, ToolchainResult};
pub use fingerprint::{Fingerprints, ProbeCache, fingerprint, fingerprint_cached};
pub use probe::{REQUIRED_TOOLS, ToolchainLayout, probe};

// The §5.4 seam types live in hbr-exec (HM-07); the probe and doctor
// signatures surface them, so this crate re-exports the seam types it
// consumes. The v1 hbr-fixtures dependency (audit finding F11) is gone:
// production no longer depends on test support.
pub use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest, ToolResponse};
