//! Deterministic fixtures and the testability seam for hobereau
//! (docs/ARCHITECTURE.md §5.4, §12 HM-08): tiny Mach-O/plist (XML and
//! binary)/pbxproj builders whose two runs are byte-identical, the
//! [`FixtureTree`] two-roots builder with the Info.plist, xcodeproj and
//! `SwiftPM` package trees, the script-driven [`FakeDriver`] over the
//! `hbr-exec` seam, the golden harness gated by `HBR_UPDATE_GOLDENS=1`,
//! and the proptest strategies for tokens, settings and argv.
//!
//! Every crate's tool invocations ride the `ToolDriver` trait that lives
//! in the production crate `hbr-exec` (HM-07, ADR-0001); T2 tests (§10)
//! drive [`FakeDriver`] against a recorded script and never spawn a real
//! tool; unmatched argv fails with `HBR-0301` and an argv diff. This crate
//! is test support: it is never a production dependency (HM-08).

#![deny(missing_docs)]

mod driver;
mod error;
mod fixtureset;
mod golden;
mod macho;
mod pbxproj;
mod plist;
pub mod strategies;
pub mod toolchain;
mod trees;
pub mod xip;

pub use driver::{FakeDriver, ScriptStep};
pub use error::{FixturesError, FixturesResult};
pub use fixtureset::{FixtureSet, probe_libsystem_tbd};
pub use golden::{GoldenMode, golden_check_pretty_json, golden_check_str, golden_check_str_with};
pub use macho::{
    macho_dylib_with_rpaths, macho_dylib_with_uuid, macho_object, macho_object_with_linker_options,
    macho_object_with_symbols, thin_archive,
};
pub use pbxproj::{OsValue, PbxprojDoc};
pub use plist::PlistValue;
pub use strategies::{strategy_argv, strategy_settings, strategy_token};
pub use toolchain::{FakeToolchain, fake_sdk, fake_toolchain};
pub use trees::{FixtureTree, info_plist};
pub use xip::{
    XipEntry, cpio as xip_cpio, iphoneos_sdk_tree, pbzx as xip_pbzx, write_sdk_xip,
    xip as xip_archive,
};
