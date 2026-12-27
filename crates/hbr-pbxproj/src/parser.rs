//! The lossless `OpenStep` parser (HM-35 scope: "lexer, CST preserving
//! comments and order, AST view"). A recursive-descent scanner over the
//! input that records every byte exactly once: whitespace runs and
//! comments become trivia nodes, structural punctuation becomes
//! [`NodeKind::Punct`] leaves, and values become the remaining leaf and
//! interior kinds. The documented subset (A1) matches the v1 parser this
//! crate shipped with: line `//` and block `/* */` comments, nested
//! dictionaries and arrays, quoted strings with `\"` `\\` `\n` `\t` `\r`,
//! `\UXXXX` and octal `\ddd` escapes and backslash-newline continuations,
//! unquoted atoms, `<HEX>` data blobs, trailing array commas, dictionary
//! keys that must be strings. Everything else fails closed with
//! [`PbxprojError::Parse`] (`HBR-0405`) carrying the offending span.
//!
//! Depth is bounded by [`ParseLimits::max_depth`] (`HBR-3001`) and the
//! input size by [`ParseLimits::max_size`] (`HBR-3002`), so adversarial
//! input can neither overflow the stack nor exhaust memory: the parser
//! returns a typed diagnostic, never a panic (HM-35 A3).

use hbr_diag::Span;

use crate::cst::{Cst, CstNode, NodeKind};
use crate::error::{ParseLimits, PbxprojError, PbxprojResult};

/// Parses one `OpenStep` document into a lossless [`Cst`].
///
/// `file` is the display name diagnostics carry (hermetic callers pass a
/// repo-relative path). The whole input must be one root value surrounded
/// by trivia; anything else after it fails with `HBR-0405`. The root value
/// of a `.pbxproj` document is the dictionary after the `// !$*UTF8*$!`
/// prologue — which the CST preserves verbatim as a comment node.
///
/// # Errors
///
/// [`PbxprojError::Parse`] (`HBR-0405`) for anything outside the
/// documented subset, [`PbxprojError::DepthLimitExceeded`] (`HBR-3001`)
/// past `limits.max_depth`, [`PbxprojError::SizeLimitExceeded`]
/// (`HBR-3002`) past `limits.max_size`.
pub fn parse(text: &str, file: &str, limits: &ParseLimits) -> PbxprojResult<Cst> {
    if text.len() > limits.max_size {
        let end = eof_position(text);
        return Err(PbxprojError::SizeLimitExceeded {
            limit: limits.max_size,
            actual: text.len(),
            span: Span::new(file, 1, 1, end.0, end.1),
        });
    }
    let mut scanner = Scanner::new(text, file, limits);
    let mut leading = Vec::new();
    scanner.skip_trivia(&mut leading)?;
    let root = scanner.parse_value_node(0)?;
    let mut trailing = Vec::new();
    scanner.skip_trivia(&mut trailing)?;
    if scanner.pos < scanner.chars.len() {
        return Err(scanner.error_here("unexpected trailing content"));
    }
    let mut children = leading;
    children.push(root);
    children.extend(trailing);
    let len = text.len();
    Ok(Cst::new(
        file.to_owned(),
        text,
        CstNode {
            kind: NodeKind::Document,
            range: 0..len,
            children,
        },
    ))
}

/// The 1-based end position of a byte-length input (for spans that anchor
/// the whole input before any scan).
fn eof_position(text: &str) -> (u32, u32) {
    let mut line: u32 = 1;
    let mut col: u32 = 1;
    for ch in text.chars() {
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// The recursive-descent scanner. Positions are character indices; byte
/// ranges (what [`CstNode`] stores) map through [`Scanner::char_byte`].
struct Scanner<'a> {
    /// The input as chars (the parser walks scalar boundaries, not bytes).
    chars: Vec<char>,
    /// `char_byte[i]` is the byte offset of `chars[i]`; the last entry is
    /// the input length.
    char_byte: Vec<usize>,
    /// The scan position (character index).
    pos: usize,
    /// The source text, for span position math.
    text: &'a str,
    /// The display file name for spans.
    file: &'a str,
    /// Byte offsets of each line start, for 1-based (line, column) spans.
    line_starts: Vec<usize>,
    /// The caller's limits.
    limits: &'a ParseLimits,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str, file: &'a str, limits: &'a ParseLimits) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let mut char_byte = Vec::with_capacity(chars.len() + 1);
        let mut offset = 0usize;
        for ch in &chars {
            char_byte.push(offset);
            offset += ch.len_utf8();
        }
        char_byte.push(text.len());
        let mut line_starts = vec![0usize];
        for (offset, ch) in text.char_indices() {
            if ch == '\n' {
                line_starts.push(offset + 1);
            }
        }
        Scanner {
            chars,
            char_byte,
            pos: 0,
            text,
            file,
            line_starts,
            limits,
        }
    }

    /// The span of the character range `[start_char, end_char)`.
    fn span(&self, start_char: usize, end_char: usize) -> Span {
        let start = self.position(self.char_byte[start_char.min(self.chars.len())]);
        let end = self.position(self.char_byte[end_char.min(self.chars.len())]);
        Span::new(self.file, start.0, start.1, end.0, end.1)
    }

    /// The 1-based (line, column) of a byte offset.
    fn position(&self, byte_offset: usize) -> (u32, u32) {
        let index = self
            .line_starts
            .partition_point(|&start| start <= byte_offset);
        let line = u32::try_from(index.max(1)).unwrap_or(u32::MAX);
        let line_start = self.line_starts[index.saturating_sub(1)];
        let column = u32::try_from(self.text[line_start..byte_offset].chars().count() + 1)
            .unwrap_or(u32::MAX);
        (line, column)
    }

    /// The span of the single character at the scan position.
    fn span_here(&self) -> Span {
        self.span(self.pos, self.pos + 1)
    }

    /// A parse error anchored at the scan position.
    fn error_here(&self, message: impl std::fmt::Display) -> PbxprojError {
        PbxprojError::Parse {
            message: format!("{message}"),
            span: self.span_here(),
        }
    }

    /// A parse error covering `[start, end of input)` — the shape of every
    /// "unterminated" diagnostic.
    fn error_unterminated(&self, start: usize, message: &str) -> PbxprojError {
        PbxprojError::Parse {
            message: message.to_owned(),
            span: self.span(start, self.chars.len()),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek2(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    /// Consumes whitespace runs and comments into `out`, keeping every
    /// byte accounted for. An unterminated block comment fails at its
    /// opening delimiter.
    fn skip_trivia(&mut self, out: &mut Vec<CstNode>) -> PbxprojResult<()> {
        loop {
            let Some(ch) = self.peek() else {
                return Ok(());
            };
            if ch.is_whitespace() {
                let start = self.pos;
                while self.peek().is_some_and(char::is_whitespace) {
                    self.pos += 1;
                }
                out.push(self.leaf(NodeKind::Whitespace, start));
            } else if ch == '/' && self.peek2() == Some('/') {
                let start = self.pos;
                self.pos += 2;
                while let Some(ch) = self.peek() {
                    self.pos += 1;
                    if ch == '\n' {
                        break;
                    }
                }
                out.push(self.leaf(NodeKind::LineComment, start));
            } else if ch == '/' && self.peek2() == Some('*') {
                let start = self.pos;
                self.pos += 2;
                loop {
                    match self.peek() {
                        None => {
                            return Err(
                                self.error_unterminated(start, "unterminated block comment")
                            );
                        }
                        Some('*') if self.peek2() == Some('/') => {
                            self.pos += 2;
                            break;
                        }
                        Some(_) => self.pos += 1,
                    }
                }
                out.push(self.leaf(NodeKind::BlockComment, start));
            } else {
                return Ok(());
            }
        }
    }

    /// Builds a leaf node spanning `[start, self.pos)`.
    fn leaf(&self, kind: NodeKind, start: usize) -> CstNode {
        CstNode {
            kind,
            range: self.char_byte[start]..self.char_byte[self.pos],
            children: Vec::new(),
        }
    }

    /// Builds a leaf node over the character range `[start, end)`.
    fn leaf_range(&self, kind: NodeKind, start: usize, end: usize) -> CstNode {
        CstNode {
            kind,
            range: self.char_byte[start]..self.char_byte[end],
            children: Vec::new(),
        }
    }

    /// Parses one value node at the current container `depth`.
    fn parse_value_node(&mut self, depth: u32) -> PbxprojResult<CstNode> {
        let Some(ch) = self.peek() else {
            return Err(PbxprojError::Parse {
                message: "expected a value, found end of input".to_owned(),
                span: self.span(self.pos, self.chars.len()),
            });
        };
        match ch {
            '{' => self.parse_dict(depth),
            '(' => self.parse_array(depth),
            '<' => self.parse_data(),
            '"' => Ok(self.parse_quoted()?),
            _ => self.parse_atom(),
        }
    }

    /// Enters a container: the depth check fires before any recursion
    /// happens, so the parser can never overflow the stack (`HBR-3001`).
    fn enter_container(&self, depth: u32) -> PbxprojResult<u32> {
        let next = depth + 1;
        if next > self.limits.max_depth {
            return Err(PbxprojError::DepthLimitExceeded {
                limit: self.limits.max_depth,
                span: self.span_here(),
            });
        }
        Ok(next)
    }

    /// Parses a `{ … }` dictionary into a [`NodeKind::Dict`] node whose
    /// children are trivia and [`NodeKind::DictEntry`] nodes in document
    /// order (duplicates preserved; the AST view resolves them last-wins).
    /// Each [`NodeKind::DictEntry`] child starts at its key node — trivia
    /// before an entry belongs to the [`NodeKind::Dict`] node — so the
    /// key is always `children[0]` and the value the first value-kind
    /// child after it.
    fn parse_dict(&mut self, depth: u32) -> PbxprojResult<CstNode> {
        let inner = self.enter_container(depth)?;
        let start = self.pos;
        let mut children = Vec::new();
        children.push(self.punct(NodeKind::Punct('{')));
        loop {
            self.skip_trivia(&mut children)?;
            match self.peek() {
                None => {
                    return Err(self.error_unterminated(start, "unterminated dictionary"));
                }
                Some('}') => {
                    children.push(self.punct(NodeKind::Punct('}')));
                    return Ok(CstNode {
                        kind: NodeKind::Dict,
                        range: self.char_byte[start]..self.char_byte[self.pos],
                        children,
                    });
                }
                Some(',') => {
                    return Err(self.error_here("expected a dictionary key"));
                }
                Some(_) => {
                    let entry_start = self.pos;
                    let mut entry = Vec::new();
                    let key = self.parse_value_node(inner)?;
                    if !matches!(key.kind, NodeKind::QuotedString | NodeKind::Atom) {
                        return Err(PbxprojError::Parse {
                            message: "dictionary keys must be strings".to_owned(),
                            span: self.span_by_node(&key),
                        });
                    }
                    entry.push(key);
                    self.skip_trivia(&mut entry)?;
                    if self.peek() != Some('=') {
                        return Err(self.error_here("expected '=' after dictionary key"));
                    }
                    entry.push(self.punct(NodeKind::Punct('=')));
                    self.skip_trivia(&mut entry)?;
                    entry.push(self.parse_value_node(inner)?);
                    self.skip_trivia(&mut entry)?;
                    if self.peek() != Some(';') {
                        return Err(self.error_here("expected ';' after dictionary entry"));
                    }
                    entry.push(self.punct(NodeKind::Punct(';')));
                    children.push(CstNode {
                        kind: NodeKind::DictEntry,
                        range: self.char_byte[entry_start]..self.char_byte[self.pos],
                        children: entry,
                    });
                }
            }
        }
    }

    /// Parses a `( … )` array into a [`NodeKind::Array`] node whose
    /// children are trivia and [`NodeKind::ArrayItem`] nodes; trailing
    /// commas are allowed, empty arrays too. Each
    /// [`NodeKind::ArrayItem`] child starts at its value node (trivia
    /// before an item belongs to the [`NodeKind::Array`] node).
    fn parse_array(&mut self, depth: u32) -> PbxprojResult<CstNode> {
        let inner = self.enter_container(depth)?;
        let start = self.pos;
        let mut children = Vec::new();
        children.push(self.punct(NodeKind::Punct('(')));
        loop {
            self.skip_trivia(&mut children)?;
            match self.peek() {
                None => return Err(self.error_unterminated(start, "unterminated array")),
                Some(')') => {
                    children.push(self.punct(NodeKind::Punct(')')));
                    return Ok(CstNode {
                        kind: NodeKind::Array,
                        range: self.char_byte[start]..self.char_byte[self.pos],
                        children,
                    });
                }
                Some(',') => {
                    return Err(self.error_here("expected an array item"));
                }
                Some(_) => {
                    let item_start = self.pos;
                    let mut item = Vec::new();
                    item.push(self.parse_value_node(inner)?);
                    self.skip_trivia(&mut item)?;
                    if self.peek() == Some(',') {
                        item.push(self.punct(NodeKind::Punct(',')));
                    }
                    children.push(CstNode {
                        kind: NodeKind::ArrayItem,
                        range: self.char_byte[item_start]..self.char_byte[self.pos],
                        children: item,
                    });
                }
            }
        }
    }

    /// The character index of a byte offset (the inverse of
    /// [`Scanner::char_byte`]).
    fn char_index_of(&self, byte_offset: usize) -> usize {
        self.char_byte
            .partition_point(|&offset| offset <= byte_offset)
            .saturating_sub(1)
    }

    /// The span of a node's byte range (for key errors).
    fn span_by_node(&self, node: &CstNode) -> Span {
        let start = self.char_index_of(node.range.start);
        let end = self.char_index_of(node.range.end);
        self.span(start, end)
    }

    /// Consumes one punctuation character into a leaf node.
    fn punct(&mut self, kind: NodeKind) -> CstNode {
        self.pos += 1;
        self.leaf_range(kind, self.pos - 1, self.pos)
    }

    /// Parses a `"…"` quoted string (escapes validated in place). The node
    /// is a leaf carrying the verbatim text, delimiters included.
    fn parse_quoted(&mut self) -> PbxprojResult<CstNode> {
        let start = self.pos;
        self.pos += 1;
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.error_unterminated(start, "unterminated quoted string"));
            };
            self.pos += 1;
            match ch {
                '"' => return Ok(self.leaf(NodeKind::QuotedString, start)),
                '\\' => self.parse_escape()?,
                _ => {}
            }
        }
    }

    /// Validates one escape after the backslash (the backslash is already
    /// consumed). Semantics match the documented subset; anything else is
    /// `HBR-0405` at the escape.
    fn parse_escape(&mut self) -> PbxprojResult<()> {
        let backslash = self.pos - 1;
        let Some(escaped) = self.peek() else {
            return Err(self.error_unterminated(backslash, "unterminated escape sequence"));
        };
        self.pos += 1;
        match escaped {
            '"' | '\\' | 'n' | 't' | 'r' | '\n' => Ok(()),
            'U' | 'u' => {
                let mut value: u32 = 0;
                for _ in 0..4 {
                    let Some(digit) = self.peek().and_then(|ch| ch.to_digit(16)) else {
                        return Err(self.error_here("\\U escape needs exactly four hex digits"));
                    };
                    self.pos += 1;
                    value = value * 16 + digit;
                }
                if char::from_u32(value).is_none() {
                    return Err(
                        self.error_unterminated(backslash, "\\U escape is not a Unicode scalar")
                    );
                }
                Ok(())
            }
            '0'..='7' => {
                let mut value: u32 = escaped.to_digit(8).unwrap_or_default();
                for _ in 0..2 {
                    let Some(digit) = self.peek().and_then(|ch| ch.to_digit(8)) else {
                        break;
                    };
                    self.pos += 1;
                    value = value * 8 + digit;
                }
                if char::from_u32(value).is_none() {
                    return Err(
                        self.error_unterminated(backslash, "octal escape is not a Unicode scalar")
                    );
                }
                Ok(())
            }
            other => Err(self.error_here(format!("unsupported escape \\{other}"))),
        }
    }

    /// Parses an unquoted atom: everything up to the next delimiter.
    /// A `/` is an ordinary atom character (real `.pbxproj` files carry
    /// unquoted absolute paths like `/bin/sh`) except when it opens a
    /// `//` or `/*` comment, which ends the atom.
    fn parse_atom(&mut self) -> PbxprojResult<CstNode> {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if is_atom_delimiter(ch) || (ch == '/' && matches!(self.peek2(), Some('/' | '*'))) {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.error_here("expected a value"));
        }
        Ok(self.leaf(NodeKind::Atom, start))
    }

    /// Parses a `<hex>` data blob (interior whitespace allowed). The node
    /// is a leaf carrying the verbatim text; the AST view normalizes it.
    fn parse_data(&mut self) -> PbxprojResult<CstNode> {
        let start = self.pos;
        self.pos += 1;
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.error_unterminated(start, "unterminated data blob"));
            };
            match ch {
                '>' => {
                    self.pos += 1;
                    return Ok(self.leaf(NodeKind::Data, start));
                }
                ch if ch.is_whitespace() => self.pos += 1,
                ch if ch.is_ascii_hexdigit() => self.pos += 1,
                _ => {
                    return Err(self.error_here(format!("non-hex character {ch:?} in data blob")));
                }
            }
        }
    }
}

/// The characters that terminate an unquoted atom.
fn is_atom_delimiter(ch: char) -> bool {
    matches!(
        ch,
        '(' | ')' | '{' | '}' | '<' | '>' | ',' | ';' | '=' | '"'
    ) || ch.is_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unterminated_block_comment_fails_at_its_open() {
        let error = parse("/* no end", "t.pbxproj", &ParseLimits::default())
            .expect_err("unterminated comment");
        let PbxprojError::Parse { message, span } = error else {
            panic!("parse error");
        };
        assert_eq!(message, "unterminated block comment");
        assert_eq!((span.start.line, span.start.column), (1, 1));
        assert_eq!(span.file, "t.pbxproj");
    }

    #[test]
    fn spans_count_lines_and_columns_in_unicode() {
        let text = "{ \u{e9} = \"v\"; }";
        let cst = parse(text, "u.pbxproj", &ParseLimits::default()).expect("parses");
        assert_eq!(cst.print(), text);
        // A trailing-content error on line 2 reports line 2 (columns count
        // chars, not bytes).
        let error = parse(
            "{ \u{e9} = 1; }\nbroken",
            "u.pbxproj",
            &ParseLimits::default(),
        )
        .expect_err("trailing content");
        let PbxprojError::Parse { span, .. } = error else {
            panic!("parse error");
        };
        assert_eq!(span.start.line, 2, "the span points at line 2");
        assert_eq!(span.start.column, 1);
    }
}
