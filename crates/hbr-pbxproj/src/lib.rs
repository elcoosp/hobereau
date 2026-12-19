//! The lossless `OpenStep` plist parser for `.pbxproj` documents and the
//! `hbr-model` importer (ROADMAP B.2 HM-35; the v1 subject was
//! docs/ARCHITECTURE.md §12 HM-07).
//!
//! The parser handles comments, nested dicts/arrays, quoted strings and
//! data blobs (A1), matching golden AST JSON for the fixture corpus, and
//! since HM-35 it is **lossless**: [`parse`] returns a [`Cst`] whose
//! [`Cst::print`] re-renders the input bytes identically (A2) — comments,
//! document order and duplicate keys survive — while [`Cst::to_ast`]
//! derives the canonical AST view the importer lowers. Malformed input
//! yields span-labeled diagnostics, never a panic (A3): parse errors
//! carry the offending span, [`ParseLimits`] bound nesting depth
//! (`HBR-3001`) and input size (`HBR-3002`) as typed diagnostics.
//!
//! The importer lowers `PBXNativeTarget` objects into
//! [`hbr_model::Target`]s; unknown product types fail closed with a
//! registered diagnostic instead of a silent skip (A3 of the v1 subject).
//! The DAG (A.5) allows only `hbr-diag`, `hbr-model` and `hbr-xcconfig`
//! dependencies for this crate; object semantics (`isa` graphs,
//! objectVersion checks) are HM-36's scope and stay out of the parser.
//! HM-38 adds the workspace/scheme surface: the `contents.xcworkspacedata`
//! importer ([`import_workspace`], the four `location` kinds of A1), the
//! `.xcscheme` importer ([`import_scheme`], BuildAction/TestAction/
//! LaunchAction/ArchiveAction into the typed `hbr-model::Scheme`), the
//! dependency-graph build plan ([`scheme_build_order`], A2), the Xcode
//! autocreation rules ([`implicit_schemes`], A4) and the
//! `-destination` parser ([`parse_destination`], A3).
//!
//! # Examples
//!
//! Parse a document losslessly and inspect both views:
//!
//! ```
//! let text = "// !$*UTF8*$!\n{ archiveVersion = 1; objectVersion = 77; }";
//! let cst = hbr_pbxproj::parse(text, "project.pbxproj", &Default::default())?;
//!
//! // Lossless: the input bytes come back out (HM-35 A2).
//! assert_eq!(cst.print(), text);
//!
//! // Header summary (HM-35 scope: objectVersion 46-77).
//! let header = cst.header();
//! assert_eq!(header.object_version.as_deref(), Some("77"));
//!
//! // Canonical AST view (sorted keys, what the importer lowers).
//! let ast = cst.to_ast();
//! assert_eq!(ast.as_dict().expect("root dict").len(), 2);
//! # Ok::<(), hbr_pbxproj::PbxprojError>(())
//! ```

#![deny(missing_docs)]

mod cst;
mod destination;
mod error;
mod graph;
mod import;
mod lower;
mod parser;
mod plist;
mod scheme_doc;
mod sourcetree;
mod sync;
mod workspace_doc;
mod xml;

pub use cst::{Cst, CstNode, Header, NodeKind, decode_string};
pub use destination::parse_destination;
pub use error::{ParseLimits, PbxprojError, PbxprojResult};
pub use graph::{ObjectGraph, PbxObject};
pub use import::{import_targets, import_targets_from_ast};
pub use lower::{
    LoweringReport, PackageRef, PackageRequirement, import_project, import_project_ast,
    import_project_ast_report, import_project_report, import_project_str,
};
pub use parser::parse;
// HM-118: the `plists` fuzz target (and the corpus replay) exercise the
// OpenStep plist value reader through the public surface.
pub use plist::{PlistValue, parse_document, parse_value};
pub use scheme_doc::{
    SchemeReport, implicit_schemes, import_scheme, import_scheme_file, import_schemes_in,
    scheme_build_order,
};
pub use sourcetree::ResolvedPath;
pub use sync::{EnumeratedFile, SyncExceptions, SyncFileKind, classify, enumerate};
pub use workspace_doc::{WorkspaceDocument, WorkspaceFileRef, WorkspaceLocation, import_workspace};
