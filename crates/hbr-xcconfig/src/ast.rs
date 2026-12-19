//! The spanned xcconfig AST (HM-34 scope: "spans, golden AST"): one
//! [`ParsedFile`] per source file, one [`Document`] per include-resolved
//! load, and the [`Document::order`] assignment sequence — the exact
//! Swift Build assignment-push order the lowering replays.
//!
//! Everything here serializes with serde so the AST is golden-pinnable
//! (`tests/golden/hm34_ast_v1.json`); spans are the [`hbr_diag::Span`]s
//! (1-based, half-open).

use std::collections::BTreeMap;

use hbr_diag::Span;
use serde::Serialize;

use crate::error::XcconfigError;

/// One parsed condition of a conditional key: the parameter and the
/// `fnmatch()`-style pattern, verbatim as written (no trimming — the
/// Swift Build parser collects both without trimming either).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Condition {
    /// The condition parameter (`"sdk"`, `"arch"`, … — verbatim).
    pub param: String,
    /// The pattern the bound value must match (`"macosx"`, `"iphoneos*"`,
    /// `*`, … — verbatim, possibly empty).
    pub pattern: String,
}

impl Condition {
    /// Renders the condition back into its bracket form (`[param=pattern]`).
    #[must_use]
    pub fn to_bracket(&self) -> String {
        format!("[{}={}]", self.param, self.pattern)
    }
}

/// One entry of a parsed file: an assignment or an include directive.
/// The two syntax shapes are the grammar's only productions (Swift Build
/// `MacroConfigFileParser` grammar: `line ::= "" | "#" directive |
/// assignment ';'`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Entry {
    /// `KEY[cond=…] = value` — the value is the raw text after `=` with
    /// trailing whitespace and one trailing `;` trimmed, `//` comments
    /// removed, and backslash continuations joined with a single space.
    /// Expansion (`$(VAR)`, `$(inherited)`) happens at evaluation time in
    /// `hbr-model`, never at parse time.
    Assignment {
        /// The plain macro name (no bracket conditions).
        key: String,
        /// The parsed conditions, in written order (empty for a plain key).
        conditions: Vec<Condition>,
        /// The value text (possibly empty).
        value: String,
        /// The span from the macro-name start to the value end (exclusive).
        span: Span,
    },
    /// `#include "path"` or `#include? "path"` — the optional form skips a
    /// missing file silently. Resolution happens in the loader.
    Include {
        /// The quoted request as written (`"base.xcconfig"`,
        /// `"<DEVELOPER_DIR>/usr/local/share/x.xcconfig"`).
        request: String,
        /// Whether the directive was the `#include?` form.
        optional: bool,
        /// The span of the whole directive line.
        span: Span,
    },
}

/// One parsed source file: the entries in written order plus the syntax
/// diagnostics discovered while parsing (the parser recovers at the next
/// line, so a file parses and can still carry diagnostics).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ParsedFile {
    /// The display path the file was parsed under (as given — repo-relative
    /// callers keep relative spans).
    pub path: String,
    /// The entries in written order.
    pub entries: Vec<Entry>,
    /// The syntax diagnostics, in line order.
    pub diagnostics: Vec<XcconfigError>,
}

/// One assignment of a [`Document`], addressed by file and entry index.
/// The sequence of these references is the assignment-push order the
/// Swift Build loader produces (an included file's assignments land at
/// the include point; the includer's own assignments land around it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AssignmentRef {
    /// The display path of the file holding the assignment.
    pub file: String,
    /// The index of the assignment within that file's [`ParsedFile::entries`].
    pub entry: usize,
}

/// The include-resolved document: every file reached from the root, the
/// assignment-push order over all of them, and the loader diagnostics.
///
/// `diagnostics` order: the root file's syntax diagnostics first, then —
/// in resolution order — the include-level diagnostics (missing files,
/// cycles, unreadable files) and the included files' syntax diagnostics.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Document {
    /// The display path of the root file.
    pub root: String,
    /// Every parsed file, keyed by display path (sorted, so renders are
    /// golden-stable).
    pub files: BTreeMap<String, ParsedFile>,
    /// The assignment-push order over all files (the lowering replays
    /// this sequence).
    pub order: Vec<AssignmentRef>,
    /// The loader and syntax diagnostics, in discovery order.
    pub diagnostics: Vec<XcconfigError>,
}

impl Document {
    /// A document holding exactly one parsed file (the same-file lowering
    /// tests and single-file consumers).
    #[must_use]
    pub fn single(parsed: ParsedFile) -> Self {
        let path = parsed.path.clone();
        let order = assignment_refs(&parsed, &path);
        Document {
            root: path.clone(),
            files: BTreeMap::from([(path, parsed)]),
            order,
            diagnostics: Vec::new(),
        }
    }

    /// Registers a parsed file in the files map (loader-internal).
    /// Assignment refs are NOT appended here: the loader's
    /// [`crate::loader`] walk appends them at their push positions —
    /// an included file's assignments land at its include directive, the
    /// includer's own around it (the Swift Build push order).
    pub(crate) fn push_file(&mut self, parsed: ParsedFile) {
        self.files.insert(parsed.path.clone(), parsed);
    }

    /// The parsed file for a display path, if the document holds it.
    #[must_use]
    pub fn file(&self, path: &str) -> Option<&ParsedFile> {
        self.files.get(path)
    }
}

/// The assignment refs of one parsed file, in entry order.
fn assignment_refs(parsed: &ParsedFile, path: &str) -> Vec<AssignmentRef> {
    parsed
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches!(entry, Entry::Assignment { .. }))
        .map(|(index, _)| AssignmentRef {
            file: path.to_owned(),
            entry: index,
        })
        .collect()
}
