//! The user-supplied Apple SDK lane for hobereau (HM-101, ADR-0031):
//! `sdk import` takes an `Xcode.xip` or SDK archive the user supplies,
//! decodes the xip container (xar table of contents → pbzx payload →
//! cpio tree) in first-party Rust, and extracts it into a
//! content-fingerprinted cache directory. The archive's own digest names
//! the destination, so the same archive imports exactly once and a
//! re-import is a recorded no-op. There is no export surface, no download
//! path and no bundling — the FENCE line holds ("No SDK bundling or
//! distribution"), and every refusal (a malformed container, an unknown
//! payload encoding, a corrupt chunk, a malformed tree, an unsafe entry
//! path) is a typed [`SdkError`] carrying its stable `HBR-26xx` code.
//!
//! The Linux host probe and the doctor compatibility check ride
//! `hbr-toolchain` (the HM-101 scope line assigns the probe there); this
//! crate owns the archive grammar and the cross-compile lane
//! ([`compile`]: the deterministic `swiftc` plan over the imported SDK,
//! gated on ADR-0031's matrix before any tool runs).

pub mod compile;
pub mod cpio;
pub mod error;
pub mod import;
pub mod pbzx;
pub mod xar;

pub use compile::{
    AppleTarget, CROSS_COMPILE_SCHEMA, CrossCompilePlan, CrossCompileReport, CrossCompileRequest,
    HELLO_WORLD_SWIFT, run as run_cross_compile, sdk_version, write_hello_source,
};
pub use cpio::{CpioEntry, CpioKind, CpioReader};
pub use error::{SdkError, SdkResult};
pub use import::{IMPORT_SCHEMA, ImportReport, import_archive};
pub use xar::{XarArchive, XarEntry};
