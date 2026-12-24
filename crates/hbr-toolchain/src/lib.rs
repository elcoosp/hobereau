//! The Apple toolchain seam for hobereau (Architecture v2, A.5 row
//! `hbr-toolchain`; HM-16 probe/fingerprint, HM-17 SDK model + doctor):
//! the [`probe()`](probe::probe) resolving the developer dir directly from
//! `DEVELOPER_DIR` (never spawning `xcrun`, HM-16 A1), BLAKE3 tree
//! [`fingerprint()`](fingerprint::fingerprint)s with the stat-guided
//! [`ProbeCache`], the [`crate::sdk`] model over
//! `Platforms/*.platform/Developer/SDKs` with the cheap
//! [`sdk::sdk_fingerprint`] (HM-17 A2), and the
//! per-check [`DoctorReport`](doctor::DoctorReport) with HBR-coded checks
//! (HM-17 A1/A3).
//!
//! The A.13 environment whitelist is [`hbr_exec::EnvPolicy`]: it lives in
//! the production crate `hbr-exec` (HM-07/ADR-0001), and the types are
//! re-exported here for the probe/doctor signatures only.

#![deny(missing_docs)]

pub mod doctor;
mod error;
mod fingerprint;
pub mod linux;
pub mod plist;
pub mod probe;
pub mod sdk;
pub mod version_gate;

pub use error::{ToolchainError, ToolchainResult};
pub use fingerprint::{
    FingerprintMemo, Fingerprints, ProbeCache, fingerprint, fingerprint_cached, layout_stamp,
    load_fingerprint_memo, store_fingerprint_memo,
};
pub use linux::{
    LINUX_PROBE_TOOLS, LinuxProbe, PairVerdict, ToolHit, linux_fingerprint, probe_linux,
    swift_sdk_compatibility,
};
pub use probe::{REQUIRED_TOOLS, ToolchainLayout, probe};
pub use sdk::{
    Sdk, SdkFingerprintDepth, SdkSettings, SdkValue, discover_sdks, resolve_sdk_auto,
    sdk_fingerprint,
};
pub use version_gate::{
    SUPPORTED_MAX_MAJOR, SUPPORTED_MIN_MAJOR, VALIDATED_BEHAVIORS, parse_xcode_version,
};

// The A.6 seam types live in hbr-exec (HM-07); the probe and doctor
// signatures surface them, so this crate re-exports the seam types it
// consumes. The v1 hbr-fixtures dependency (audit finding F11) is gone:
// production no longer depends on test support.
pub use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest, ToolResponse};
