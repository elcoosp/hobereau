//! Deterministic fixtures and the testability seam for hobereau
//! (docs/ARCHITECTURE.md §5.4, §12 HM-05): tiny Mach-O/plist/pbxproj
//! builders whose two runs are byte-identical, the [`ToolDriver`] trait
//! with the script-driven [`FakeDriver`], and the golden harness gated by
//! `HBR_UPDATE_GOLDENS=1`.
//!
//! Every crate's tool invocations ride on [`ToolDriver`] (§5.4). T2 tests
//! (§10) drive [`FakeDriver`] against a recorded script and never spawn a
//! real tool; unmatched argv fails with `HBR-0301` and an argv diff. The
//! `RealDriver` implementation arrives with hbr-toolchain (HM-06).

#![deny(missing_docs)]

mod driver;
mod error;
mod fixtureset;
mod golden;
mod macho;
mod pbxproj;
mod plist;

pub use driver::{FakeDriver, ScriptStep, ToolDriver, ToolRequest, ToolResponse};
pub use error::{FixturesError, FixturesResult};
pub use fixtureset::FixtureSet;
pub use golden::{GoldenMode, golden_check_pretty_json, golden_check_str, golden_check_str_with};
pub use macho::{macho_object, thin_archive};
pub use pbxproj::{OsValue, PbxprojDoc};
pub use plist::PlistValue;
