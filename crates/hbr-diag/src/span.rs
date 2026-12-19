//! Source spans, labels and fix-its (milestones/HM-06.md scope: "Diagnostic
//! gains labels (span+message, primary flag), notes, optional Fix (text
//! edits), related").
//!
//! Positions are 1-based (line 1, column 1 is the first character), spans
//! are half-open (`end` is exclusive), so SARIF regions map 1:1 and LSP/BSP
//! ranges subtract one. Files are rendered as given — hermetic callers pass
//! repo-relative paths.

use serde::{Deserialize, Serialize};
use std::fmt;

/// One 1-based position in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Position {
    /// The 1-based line.
    pub line: u32,
    /// The 1-based column.
    pub column: u32,
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// A half-open source range in one file: `start` inclusive, `end`
/// exclusive, positions 1-based.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Span {
    /// The file the span points into (rendered as given).
    pub file: String,
    /// First position (inclusive).
    pub start: Position,
    /// Last position (exclusive).
    pub end: Position,
}

impl Span {
    /// A span from 1-based `(start_line, start_column)` to 1-based
    /// `(end_line, end_column)` (end exclusive).
    #[must_use]
    pub fn new(
        file: impl Into<String>,
        start_line: u32,
        start_column: u32,
        end_line: u32,
        end_column: u32,
    ) -> Self {
        Span {
            file: file.into(),
            start: Position {
                line: start_line,
                column: start_column,
            },
            end: Position {
                line: end_line,
                column: end_column,
            },
        }
    }

    /// The `file:start` rendering used by human output.
    #[must_use]
    pub fn location(&self) -> String {
        format!("{}:{}", self.file, self.start)
    }
}

/// One labeled region of the source: a span plus why it matters. Exactly
/// one label per diagnostic should be `primary`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    /// The labeled range.
    pub span: Span,
    /// Why this region matters.
    pub message: String,
    /// Whether this is the primary label (the one underlined in snippets).
    pub primary: bool,
}

/// One replacement inside one span (a fix is a set of these).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    /// The range to replace.
    pub span: Span,
    /// The replacement text (empty to delete).
    pub replacement: String,
}

/// An optional suggested fix: a title plus the text edits that apply it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    /// What the fix does, one line.
    pub title: String,
    /// The edits to apply, in order.
    pub edits: Vec<TextEdit>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_location_renders_file_start() {
        let span = Span::new("src/app.swift", 2, 9, 2, 12);
        assert_eq!(span.location(), "src/app.swift:2:9");
    }

    #[test]
    fn spans_order_by_file_then_position() {
        let a = Span::new("src/a.swift", 1, 1, 1, 2);
        let b = Span::new("src/b.swift", 1, 1, 1, 2);
        let c = Span::new("src/b.swift", 2, 1, 2, 2);
        assert!(a < b && b < c);
    }
}
