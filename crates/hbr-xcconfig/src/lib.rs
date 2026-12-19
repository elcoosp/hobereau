//! The xcconfig parser (milestones/HM-34.md; ROADMAP A.5 `hbr-xcconfig`,
//! diagnostic block `HBR-12xx`): `.xcconfig` files parse into a spanned,
//! golden-stable AST with include chains and conditionals, and lower into
//! [`hbr_model::SettingsStack`] layers with Xcode semantics.
//!
//! # Shape
//!
//! * [`parse_str`] — the pure line parser: `KEY = value`,
//!   `KEY[cond=value] = value`, `#include`/`#include?` directives,
//!   `//` comments, backslash continuations, trailing-`;` trimming.
//!   Syntax errors recover at the next line and land in
//!   [`ParsedFile::diagnostics`], every one carrying a source span
//!   (HM-34 A3).
//! * [`load_file`] — the loader: reads the file, resolves includes
//!   (relative to the includer, `<DEVELOPER_DIR>/...` against the
//!   developer directory, optional `.xcconfig` extension), detects cycles
//!   (`HBR-1203`, a warning naming the cycle path — HM-34 A1) and builds
//!   the [`Document`] with the assignment-push order.
//! * [`lower_into`] — the lowering: one settings layer per assignment in
//!   push order, so the last assignment wins and `$(inherited)` resolves
//!   through the layers below — the Swift Build chain semantics
//!   (HM-34 A2, fixtures).
//!
//! # Semantics source
//!
//! The include precedence, `$(inherited)` reach and chain model are
//! pinned to the open-source Swift Build sources (commit
//! `74f596481b6ee6de2e0c836a8b59d23b5c9a7dfe`,
//! `Sources/SWBMacro/MacroConfigFileParser.swift`,
//! `Sources/SWBMacro/MacroValueAssignmentTable.swift`,
//! `Sources/SWBCore/MacroConfigFileLoader.swift`) — the method of
//! `docs/adr/0016-s9-settings-expansion-semantics.md`. Condition
//! *evaluation* stays with `hbr-model` (fnmatch patterns, `sdk`/`arch`
//! parameters, `HBR-0415` for unknown parameters).
//!
//! # Error mapping
//!
//! Every error maps to a registered diagnostic via
//! [`XcconfigError::diagnostic`] (`HBR-1201` syntax, `HBR-1202` missing
//! include, `HBR-1203` cycle warning, `HBR-1204` unreadable) and carries
//! exactly one primary span label.
//!
//! # Example
//!
//! ```no_run
//! use std::collections::BTreeMap;
//! use std::path::PathBuf;
//!
//! use hbr_model::{Platform, SettingsContext, SettingsStack};
//! use hbr_xcconfig::{LoadOptions, load_file, lower_into};
//!
//! # fn run(root: &std::path::Path) -> Result<(), hbr_xcconfig::XcconfigError> {
//! let document = load_file(root, &LoadOptions::default())?;
//! for error in &document.diagnostics {
//!     let diagnostic = error.diagnostic();
//!     println!("{}: {}", diagnostic.code(), diagnostic.message());
//! }
//! let mut stack = SettingsStack::new();
//! stack.push_layer("project", BTreeMap::new());
//! lower_into(&document, &mut stack, hbr_model::layer_names::PROJECT_XCCONFIG);
//! let context = SettingsContext::new("App", "App", "Debug", Platform::MacOs)
//!     .with_sdk("macosx")
//!     .with_arch("arm64");
//! let flags = stack
//!     .resolve_for("OTHER_CFLAGS", &context)
//!     .expect("expansion succeeds");
//! println!("OTHER_CFLAGS = {flags:?}");
//! # Ok(())
//! # }
//! ```

pub mod ast;
pub mod error;
pub mod loader;
pub mod lower;
pub mod parser;

pub use ast::{AssignmentRef, Condition, Document, Entry, ParsedFile};
pub use error::{XcconfigError, XcconfigResult};
pub use loader::{LoadOptions, load_file};
pub use lower::lower_into;
pub use parser::parse_str;
