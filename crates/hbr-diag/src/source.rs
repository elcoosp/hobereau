//! The [`SourceMap`]: lazy line/column resolution and snippet rendering
//! (milestones/HM-06.md scope: "`SourceMap` for lazy line/col and snippet
//! rendering").

use crate::span::Span;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Mutex;

/// One file's source text with per-offset position resolution. Positions
/// are 1-based; byte offsets index into the original text. Line/column
/// results are computed on demand and cached per offset.
#[derive(Debug)]
pub struct SourceMap {
    file: String,
    text: String,
    cache: Mutex<HashMap<usize, (u32, u32)>>,
}

impl SourceMap {
    /// Builds a map for `file` with content `text`.
    #[must_use]
    pub fn new(file: impl Into<String>, text: impl Into<String>) -> Self {
        SourceMap {
            file: file.into(),
            text: text.into(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// The file this map renders.
    #[must_use]
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The full source text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The byte offset where each line starts (line 1 starts at 0).
    fn line_starts(&self) -> Vec<usize> {
        let mut starts = vec![0usize];
        for (index, byte) in self.text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(index + 1);
            }
        }
        starts
    }

    /// The 1-based (line, column) of a byte offset. Offsets past the end
    /// clamp to the last line.
    ///
    /// # Panics
    ///
    /// Panics only if the position cache mutex was poisoned by a panicking
    /// concurrent renderer; single-threaded callers never trip it.
    #[must_use]
    pub fn line_col(&self, offset: usize) -> (u32, u32) {
        if let Some(hit) = self.cache.lock().expect("source map cache").get(&offset) {
            return *hit;
        }
        let result = Self::line_col_in(&self.text, offset);
        self.cache
            .lock()
            .expect("source map cache")
            .insert(offset, result);
        result
    }

    /// The 1-based (line, column) of a byte offset in `text`, as a helper
    /// for callers building spans without keeping a map around.
    #[must_use]
    pub fn line_col_in(text: &str, offset: usize) -> (u32, u32) {
        let mut line = 1u32;
        let mut line_start = 0usize;
        for (index, byte) in text.bytes().enumerate() {
            if index >= offset {
                break;
            }
            if byte == b'\n' {
                line += 1;
                line_start = index + 1;
            }
        }
        let column = text[line_start..offset.min(text.len())].chars().count() + 1;
        (line, u32::try_from(column).unwrap_or(u32::MAX))
    }

    /// Renders the snippet block for one span: the covered source lines
    /// with a numbered gutter, and a caret row underlining the marked
    /// columns of each covered line.
    #[must_use]
    pub fn snippet(&self, span: &Span) -> String {
        let starts = self.line_starts();
        let start_index = (span.start.line as usize).saturating_sub(1);
        let end_index = (span.end.line as usize).saturating_sub(1);
        let mut out = String::new();
        let last_line = end_index.min(starts.len().saturating_sub(1));
        let gutter_width = (last_line + 1).to_string().len();
        for index in start_index..=last_line {
            let Some(line_start) = starts.get(index) else {
                break;
            };
            let line_end = starts
                .get(index + 1)
                .map_or(self.text.len(), |next| next.saturating_sub(1));
            let line_text = self.text[*line_start..line_end].trim_end_matches('\r');
            let number = index + 1;
            let _ = writeln!(out, " {number:>gutter_width$} | {line_text}");

            // The marked columns of this line: the span's own columns on its
            // start line, everything up to the end on continuation lines.
            let on_start_line = index == start_index && span.start.line == span.end.line;
            let on_end_line = index == end_index;
            let start_col = if on_start_line {
                span.start.column.max(1)
            } else {
                1
            };
            let end_col = if on_end_line && span.end.line == span.start.line {
                span.end.column.max(start_col + 1)
            } else {
                u32::try_from(line_text.chars().count() + 1)
                    .unwrap_or(u32::MAX)
                    .max(start_col + 1)
            };
            let leading = usize::try_from(start_col.saturating_sub(1)).unwrap_or(0);
            let width =
                usize::try_from(end_col.saturating_sub(start_col).max(1)).unwrap_or(1);
            let mut carets = " ".repeat(leading);
            for _ in 0..width {
                carets.push('^');
            }
            let _ = writeln!(out, " {:>gutter_width$} | {carets}", "");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_resolves_offsets() {
        let text = "func main() {\n    let app = App()\n}\n";
        let map = SourceMap::new("src/app.swift", text);
        let offset = text.find("app").expect("needle");
        assert_eq!(map.line_col(offset), (2, 9));
        // Repeat reads hit the cache and stay identical.
        assert_eq!(map.line_col(offset), (2, 9));
    }

    #[test]
    fn line_col_in_matches_the_map() {
        let text = "a\nbb\nccc\n";
        assert_eq!(SourceMap::line_col_in(text, 0), (1, 1));
        assert_eq!(SourceMap::line_col_in(text, 2), (2, 1));
        assert_eq!(SourceMap::line_col_in(text, 4), (2, 3));
        assert_eq!(SourceMap::line_col_in(text, 5), (3, 1));
    }

    #[test]
    fn snippet_underlines_the_marked_columns() {
        let text = "func main() {\n    let app = App()\n}\n";
        let map = SourceMap::new("src/app.swift", text);
        let span = Span::new("src/app.swift", 2, 9, 2, 12);
        let snippet = map.snippet(&span);
        assert!(snippet.contains("    let app = App()"), "{snippet:?}");
        let caret_row = snippet
            .lines()
            .find(|line| line.contains('^'))
            .expect("a caret row");
        assert_eq!(caret_row.matches('^').count(), 3, "three chars marked");
    }
}
