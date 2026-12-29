//! The xcconfig line parser (HM-34): the Swift Build
//! `MacroConfigFileParser` grammar, line-oriented.
//!
//! Grammar (quoted from the open-source Swift Build sources, commit
//! `74f596481b6ee6de2e0c836a8b59d23b5c9a7dfe`,
//! `Sources/SWBMacro/MacroConfigFileParser.swift`):
//!
//! ```text
//! xcconfig:   line*
//! line:       "" | "#" directive | assignment ';'?
//! directive:  "include" '"' string '"' | "include?" '"' string '"'
//! assignment: macro conditions? '=' value
//! conditions: ('[' parameter '=' pattern ']')*
//! comment:    '//' anything-except-newline
//! ```
//!
//! Value semantics pinned to the same source: `//` still starts a comment
//! inside values, trailing whitespace is trimmed, one trailing `;` is
//! trimmed (with the whitespace before it), a value ending in `\`
//! continues on the next line and the chunks join with a single space, an
//! empty `KEY =` yields the empty value, and condition parameters and
//! patterns are kept verbatim (no trimming). Parsing is lenient: a syntax
//! error skips to the next line and the parse continues, so one file can
//! carry several diagnostics — each pinned to a span (HM-34 A3).

use hbr_diag::Span;

use crate::ast::{Condition, Entry, ParsedFile};
use crate::error::XcconfigError;

/// Parses `content` under `path` (the display path recorded in spans —
/// repo-relative callers keep repo-relative spans). Pure: no filesystem
/// access; include resolution lives in [`crate::loader`].
/// The maximum input size the parser accepts (HM-118 A2): a larger file
/// refuses up front with one typed syntax diagnostic carrying the limit,
/// before any scan.
const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;

#[must_use]
pub fn parse_str(content: &str, path: &str) -> ParsedFile {
    if content.len() > MAX_FILE_BYTES {
        return ParsedFile {
            path: path.to_owned(),
            entries: Vec::new(),
            diagnostics: vec![XcconfigError::Syntax {
                message: format!(
                    "the file is {} bytes over the {MAX_FILE_BYTES}-byte parse limit",
                    content.len() - MAX_FILE_BYTES
                ),
                span: Span::new(path, 1, 1, 1, 1),
            }],
        };
    }
    let lines = split_lines(content);
    let mut stream = Stream {
        path,
        lines: &lines,
        index: 0,
    };
    let mut entries = Vec::new();
    let mut diagnostics = Vec::new();
    while stream.index < stream.lines.len() {
        match parse_logical_line(&mut stream) {
            Outcome::Entry(entry, consumed) => {
                entries.push(entry);
                stream.index += consumed.max(1);
            }
            Outcome::Diagnostic(diagnostic) => {
                diagnostics.push(diagnostic);
                stream.index += 1;
            }
            Outcome::Empty => stream.index += 1,
        }
    }
    ParsedFile {
        path: path.to_owned(),
        entries,
        diagnostics,
    }
}

/// One physical line: the text without its terminator.
type Line<'a> = &'a str;

/// Splits into lines on `\n`, `\r\n` and the Unicode line/paragraph
/// separators (the Swift Build end-of-line set).
fn split_lines(content: &str) -> Vec<Line<'_>> {
    let mut lines: Vec<Line<'_>> = Vec::new();
    let mut start = 0;
    let mut chars = content.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        let terminator_length = match character {
            '\n' => 1,
            '\r' => {
                if chars.peek().is_some_and(|&(_, next)| next == '\n') {
                    chars.next();
                    2
                } else {
                    1
                }
            }
            '\u{2028}' | '\u{2029}' => character.len_utf8(),
            _ => continue,
        };
        lines.push(&content[start..index]);
        start = index + terminator_length;
    }
    if start < content.len() {
        lines.push(&content[start..]);
    }
    if lines.is_empty() {
        lines.push("");
    }
    lines
}

/// The result of parsing one logical line.
enum Outcome {
    /// An entry plus the number of physical lines it consumed (more than
    /// one for a continuation).
    Entry(Entry, usize),
    /// A syntax diagnostic; parsing recovers at the next line.
    Diagnostic(XcconfigError),
    /// A blank or comment-only line.
    Empty,
}

/// The ASCII whitespace the grammar skips (space, tab, vertical tab,
/// form feed — the Swift Build `isASCIISpace`).
fn is_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\u{b}' | '\u{c}')
}

/// Trims trailing grammar whitespace in place (the Swift Build value rule
/// trims ASCII spaces, not Unicode whitespace).
fn trim_end_in_place(chunk: &mut String) {
    while chunk.ends_with(is_space) {
        chunk.pop();
    }
}

/// `[A-Za-z_]` — the first character of a macro name.
fn is_name_first(character: char) -> bool {
    character.is_ascii_alphabetic() || character == '_'
}

/// `[A-Za-z0-9_]` — the subsequent characters of a macro name.
fn is_name_rest(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// A cursor over one physical line: character positions (1-based columns,
/// the `hbr_diag::Span` convention).
struct LineCursor<'a> {
    path: &'a str,
    line: u32,
    text: &'a str,
    chars: Vec<(usize, char)>,
    position: usize,
}

impl<'a> LineCursor<'a> {
    /// A cursor over `text` on 1-based line `line`.
    fn new(text: &'a str, path: &'a str, line: u32) -> Self {
        LineCursor {
            path,
            line,
            text,
            chars: text.char_indices().collect(),
            position: 0,
        }
    }

    /// The 1-based column of the cursor.
    fn column(&self) -> u32 {
        u32::try_from(self.position).expect("cursor position fits u32") + 1
    }

    /// The current character, if any.
    fn peek(&self) -> Option<char> {
        self.chars
            .get(self.position)
            .map(|&(_, character)| character)
    }

    /// The character one position ahead, if any.
    fn peek_next(&self) -> Option<char> {
        self.chars
            .get(self.position + 1)
            .map(|&(_, character)| character)
    }

    /// Advances one character.
    fn advance(&mut self) {
        if self.position < self.chars.len() {
            self.position += 1;
        }
    }

    /// Skips spaces, tabs and `//` comments (never past the end of line).
    fn skip_space_and_comments(&mut self) {
        loop {
            match self.peek() {
                Some(character) if is_space(character) => self.advance(),
                Some('/') if self.peek_next() == Some('/') => self.position = self.chars.len(),
                _ => break,
            }
        }
    }

    /// Whether only spaces (and comments) remain — the end of the line.
    fn at_end(&mut self) -> bool {
        self.skip_space_and_comments();
        self.position >= self.chars.len()
    }

    /// A half-open span from `(start_line, start_column)` to the cursor's
    /// position.
    fn span(&self, start_line: u32, start_column: u32) -> Span {
        Span::new(
            self.path,
            start_line,
            start_column,
            self.line,
            self.column(),
        )
    }

    /// Collects characters while `keep` holds, returning the slice.
    fn collect_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let start = self.position;
        while let Some(character) = self.peek() {
            if keep(character) {
                self.advance();
            } else {
                break;
            }
        }
        self.text[self.start_byte(start)..self.start_byte(self.position)].to_owned()
    }

    /// Collects until the end of line or the start of a `//` comment (the
    /// Swift Build value rule: a comment still terminates a value).
    fn collect_until_comment(&mut self) -> String {
        let start = self.position;
        loop {
            match self.peek() {
                Some('/') if self.peek_next() == Some('/') => break,
                Some(_) => self.advance(),
                None => break,
            }
        }
        self.text[self.start_byte(start)..self.start_byte(self.position)].to_owned()
    }

    /// The byte offset of character position `position`.
    fn start_byte(&self, position: usize) -> usize {
        match self.chars.get(position) {
            Some(&(byte, _)) => byte,
            None => self.text.len(),
        }
    }
}

/// The line stream: the physical lines and the index of the line the next
/// logical entry starts at.
struct Stream<'a> {
    path: &'a str,
    lines: &'a [Line<'a>],
    index: usize,
}

/// Parses one logical line (an entry, a directive, a diagnostic or a
/// blank line) starting at `stream.index`.
fn parse_logical_line(stream: &mut Stream<'_>) -> Outcome {
    let line_number = u32::try_from(stream.index).expect("line index fits u32") + 1;
    let text = stream.lines[stream.index];
    let mut cursor = LineCursor::new(text, stream.path, line_number);
    if cursor.at_end() {
        return Outcome::Empty;
    }
    match cursor.peek() {
        Some('#') => parse_directive(&mut cursor),
        Some(character) if is_name_first(character) => {
            parse_assignment(stream, cursor, line_number)
        }
        Some(character) => {
            let column = cursor.column();
            Outcome::Diagnostic(XcconfigError::Syntax {
                message: format!("unexpected character '{character}'"),
                span: Span::new(stream.path, line_number, column, line_number, column + 1),
            })
        }
        None => Outcome::Empty,
    }
}

/// Parses `#include "…"` / `#include? "…"`.
fn parse_directive(cursor: &mut LineCursor<'_>) -> Outcome {
    let start_column = cursor.column();
    cursor.advance(); // the '#'
    cursor.skip_space_and_comments();
    let keyword = cursor.collect_while(|character| !is_space(character));
    let optional = match keyword.as_str() {
        "include" => false,
        "include?" => true,
        "" => {
            return Outcome::Diagnostic(XcconfigError::Syntax {
                message: "unexpected end-of-line after '#'".to_owned(),
                span: cursor.span(cursor.line, start_column),
            });
        }
        other => {
            return Outcome::Diagnostic(XcconfigError::Syntax {
                message: format!("unsupported preprocessor directive '{other}'"),
                span: cursor.span(cursor.line, start_column),
            });
        }
    };
    cursor.skip_space_and_comments();
    if cursor.peek() != Some('"') {
        let column = cursor.column();
        let message = match cursor.peek() {
            Some(character) => format!("unexpected character '{character}'"),
            None => "unterminated file name".to_owned(),
        };
        return Outcome::Diagnostic(XcconfigError::Syntax {
            message,
            span: Span::new(cursor.path, cursor.line, column, cursor.line, column + 1),
        });
    }
    cursor.advance(); // the opening quote
    let request = cursor.collect_while(|character| character != '"');
    if cursor.peek() != Some('"') {
        return Outcome::Diagnostic(XcconfigError::Syntax {
            message: "unterminated file name".to_owned(),
            span: cursor.span(cursor.line, start_column),
        });
    }
    cursor.advance(); // the closing quote
    if !cursor.at_end() {
        let column = cursor.column();
        let character = cursor.peek().unwrap_or('"');
        return Outcome::Diagnostic(XcconfigError::Syntax {
            message: format!("unexpected character at end of line: '{character}'"),
            span: Span::new(cursor.path, cursor.line, column, cursor.line, column + 1),
        });
    }
    Outcome::Entry(
        Entry::Include {
            request,
            optional,
            span: cursor.span(cursor.line, start_column),
        },
        1,
    )
}

/// Parses `NAME[conditions] = value` — value chunks continue across
/// physical lines ending in `\`, joining with single spaces.
fn parse_assignment<'a>(
    stream: &mut Stream<'a>,
    mut cursor: LineCursor<'a>,
    first_line: u32,
) -> Outcome {
    let start_column = cursor.column();
    let key = cursor.collect_while(is_name_rest);
    cursor.skip_space_and_comments();

    let mut conditions = Vec::new();
    while cursor.peek() == Some('[') {
        cursor.advance(); // the '['
        let param = cursor.collect_while(|character| character != '=' && character != ']');
        match cursor.peek() {
            None => {
                return Outcome::Diagnostic(XcconfigError::Syntax {
                    message: "unterminated macro condition".to_owned(),
                    span: cursor.span(first_line, start_column),
                });
            }
            Some(']') => {
                return Outcome::Diagnostic(XcconfigError::Syntax {
                    message: "expected to find '=' in macro condition".to_owned(),
                    span: cursor.span(first_line, start_column),
                });
            }
            Some('=') => cursor.advance(),
            // `collect_while` stopped at '=' or ']' by construction.
            _ => unreachable!("condition parameter scan stopped mid-bracket"),
        }
        let pattern = cursor.collect_while(|character| character != ']');
        if cursor.peek() != Some(']') {
            return Outcome::Diagnostic(XcconfigError::Syntax {
                message: "unterminated macro condition".to_owned(),
                span: cursor.span(first_line, start_column),
            });
        }
        cursor.advance(); // the ']'
        cursor.skip_space_and_comments();
        conditions.push(Condition { param, pattern });
    }

    if cursor.peek() != Some('=') {
        let message = match cursor.peek() {
            Some(character) => format!("expected a '=', but found '{character}'"),
            None => "expected a '=', but found end-of-line".to_owned(),
        };
        return Outcome::Diagnostic(XcconfigError::Syntax {
            message,
            span: cursor.span(first_line, start_column),
        });
    }
    cursor.advance(); // the '='

    // The value: one chunk per physical line; a chunk ending in `\`
    // continues on the next line. Chunks join with a single space.
    let mut chunks: Vec<String> = Vec::new();
    let mut consumed = 1;
    loop {
        cursor.skip_space_and_comments();
        let mut chunk = cursor.collect_until_comment();
        trim_end_in_place(&mut chunk);
        if chunk.ends_with(';') {
            chunk.truncate(chunk.len() - 1);
            trim_end_in_place(&mut chunk);
        }
        if let Some(stripped) = chunk.strip_suffix('\\') {
            let trimmed = stripped.trim_end().to_owned();
            if !trimmed.is_empty() {
                chunks.push(trimmed);
            }
            if stream.index + consumed >= stream.lines.len() {
                break;
            }
            let next_index = stream.index + consumed;
            let next_text = stream.lines[next_index];
            let next_line = u32::try_from(next_index).expect("line index fits u32") + 1;
            let mut next_cursor = LineCursor::new(next_text, stream.path, next_line);
            if next_cursor.at_end() {
                // An empty or comment-only continuation line ends the
                // value (the Swift Build parser stops there too).
                break;
            }
            cursor = next_cursor;
            consumed += 1;
        } else {
            chunks.push(chunk);
            break;
        }
    }
    let value = chunks.join(" ");
    Outcome::Entry(
        Entry::Assignment {
            key,
            conditions,
            value,
            span: cursor.span(first_line, start_column),
        },
        consumed,
    )
}

#[cfg(test)]
mod tests {
    use hbr_diag::Code;

    use super::*;

    #[test]
    fn values_trim_and_strip_one_semicolon() {
        let parsed = parse_str("A =   x  ;;\nB =\t y ;\n", "t.xcconfig");
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let values: Vec<&str> = parsed
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Assignment { value, .. } => Some(value.as_str()),
                Entry::Include { .. } => None,
            })
            .collect();
        // One trailing `;` is trimmed, the second stays (Swift Build
        // keeps the whitespace before it).
        assert_eq!(values, vec!["x  ;", "y"]);
    }

    #[test]
    fn conditions_keep_param_and_pattern_verbatim() {
        let parsed = parse_str(
            "A[sdk=macosx] = v\nB[ sdk=ios ] = w\nC[sdk=] = e\n",
            "t.xcconfig",
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let conditions: Vec<Vec<(String, String)>> = parsed
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Assignment { conditions, .. } => Some(
                    conditions
                        .iter()
                        .map(|condition| (condition.param.clone(), condition.pattern.clone()))
                        .collect(),
                ),
                Entry::Include { .. } => None,
            })
            .collect();
        assert_eq!(
            conditions,
            vec![
                vec![("sdk".to_owned(), "macosx".to_owned())],
                // Verbatim: no trimming inside the brackets.
                vec![(" sdk".to_owned(), "ios ".to_owned())],
                // Patterns may be empty.
                vec![("sdk".to_owned(), String::new())],
            ]
        );
    }

    #[test]
    fn directives_recover_and_report() {
        let parsed = parse_str(
            "#\n#include\n#include \"a\" junk\n#include? \"b\"\n# ifdef X\n#include \"c\"\n",
            "t.xcconfig",
        );
        // `#` alone, the missing quote, junk after the quote and the
        // unknown directive are four diagnostics; the two valid includes
        // parse.
        assert_eq!(parsed.diagnostics.len(), 4, "{:?}", parsed.diagnostics);
        assert_eq!(parsed.entries.len(), 2);
        for error in &parsed.diagnostics {
            let diagnostic = error.diagnostic();
            assert_eq!(diagnostic.code(), Code::new(1201));
        }
    }

    #[test]
    fn unexpected_characters_carry_their_span() {
        let parsed = parse_str("#include \"a\"\n...junk...\n", "t.xcconfig");
        assert_eq!(parsed.diagnostics.len(), 1);
        let XcconfigError::Syntax { span, .. } = &parsed.diagnostics[0] else {
            unreachable!("syntax variant");
        };
        assert_eq!((span.start.line, span.start.column), (2, 1));
        assert_eq!((span.end.line, span.end.column), (2, 2));
    }

    #[test]
    fn continuation_at_end_of_file_keeps_the_stripped_chunk() {
        let parsed = parse_str("A = one \\", "t.xcconfig");
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        match &parsed.entries[0] {
            Entry::Assignment { value, span, .. } => {
                assert_eq!(value, "one");
                assert_eq!(span.end.line, 1);
            }
            Entry::Include { .. } => unreachable!("assignment"),
        }
    }

    #[test]
    fn comment_only_continuation_line_ends_the_value() {
        let parsed = parse_str("A = one \\\n// just a comment\nB = two\n", "t.xcconfig");
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let values: Vec<&str> = parsed
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Assignment { value, .. } => Some(value.as_str()),
                Entry::Include { .. } => None,
            })
            .collect();
        assert_eq!(values, vec!["one", "two"]);
    }

    #[test]
    fn span_covers_the_assignment_through_the_value() {
        let parsed = parse_str(
            "OTHER_CFLAGS[arch=arm64] = $(inherited) -Wall\n",
            "t.xcconfig",
        );
        match &parsed.entries[0] {
            Entry::Assignment { span, .. } => {
                assert_eq!((span.start.line, span.start.column), (1, 1));
                // 45 characters on the line; the end column is exclusive.
                assert_eq!(span.end.column, 46);
            }
            Entry::Include { .. } => unreachable!("assignment"),
        }
    }

    #[test]
    fn missing_equals_reports_the_line() {
        let parsed = parse_str("KEY value\n", "t.xcconfig");
        let XcconfigError::Syntax { message, span } = &parsed.diagnostics[0] else {
            unreachable!("syntax variant");
        };
        assert!(message.contains("expected a '='"), "{message}");
        assert_eq!((span.start.line, span.start.column), (1, 1));
    }

    #[test]
    fn non_ascii_values_and_directives_do_not_split_char_boundaries() {
        let parsed = parse_str(
            "A = café ;\n# include \"日本.xcconfig\"\nB = naïve\n",
            "t.xcconfig",
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.entries.len(), 3);
        match &parsed.entries[0] {
            Entry::Assignment { value, .. } => assert_eq!(value, "café"),
            Entry::Include { .. } => unreachable!("assignment"),
        }
        match &parsed.entries[1] {
            Entry::Include { request, .. } => assert_eq!(request, "日本.xcconfig"),
            Entry::Assignment { .. } => unreachable!("include"),
        }
        match &parsed.entries[2] {
            Entry::Assignment { value, .. } => assert_eq!(value, "naïve"),
            Entry::Include { .. } => unreachable!("assignment"),
        }
    }

    #[test]
    fn carriage_returns_and_unicode_separators_split_lines() {
        let parsed = parse_str("A = 1\r\nB = 2\u{2028}C = 3", "t.xcconfig");
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.entries.len(), 3);
    }
}
