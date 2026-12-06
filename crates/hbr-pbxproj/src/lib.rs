//! The  plist parser for `.pbxproj` documents and the `hbr-model`
//! importer (docs/ARCHITECTURE.md §12 HM-07).
//!
//! The parser handles comments, nested dicts/arrays, quoted strings and
//! data blobs (A1), matching golden AST JSON for the embedded fixture
//! corpus. The importer lowers `PBXNativeTarget` objects into
//! [`hbr_model::Target`]s; unknown product types fail closed with a
//! registered diagnostic instead of a silent skip (A3). The DAG (§3)
//! allows only `hbr-diag` and `hbr-model` dependencies for this crate.

#![deny(missing_docs)]

mod error;
mod import;
mod plist;

pub use error::{PbxprojError, PbxprojResult};
pub use import::{import_targets, import_targets_from_ast};
pub use plist::{PlistValue, parse_document, parse_value};
