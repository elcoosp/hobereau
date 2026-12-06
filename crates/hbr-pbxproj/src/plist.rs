//! The  plist AST and parser for `.pbxproj` documents (§12 HM-07).
//!
//! The subset (A1): line `//` and block `/* */` comments, nested
//! dictionaries and arrays, quoted strings with `\"` `\\` `\n` `\t` `\r`,
//! `\UXXXX` and octal `\ddd` escapes, unquoted atoms, `<HEX>` data blobs,
//! trailing array commas. Dictionary keys must be strings. Everything else
//! fails closed with `HBR-0405`, carrying the input offset.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{PbxprojError, PbxprojResult};

/// An  plist value: the subset a `.pbxproj` document contains.
///
/// Serialization is the externally tagged JSON used by the golden AST
/// tests (`{"Str": …}`, `{"Data": "HEX"}`, `{"Array": […]}`,
/// `{"Dict": {…}}`); dict keys are a `BTreeMap`, so renders are sorted and
/// golden-stable across runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PlistValue {
    /// A string — a quoted string or an unquoted atom.
    Str(String),
    /// Raw bytes rendered as the  `<AABB…>` hex literal, stored as
    /// uppercase hex.
    Data(String),
    /// An ordered array.
    Array(Vec<PlistValue>),
    /// A dictionary with canonically sorted keys.
    Dict(BTreeMap<String, PlistValue>),
}

impl PlistValue {
    /// The value as a string slice, when it is a [`PlistValue::Str`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PlistValue::Str(text) => Some(text),
            _ => None,
        }
    }

    /// The value as a dictionary, when it is a [`PlistValue::Dict`].
    #[must_use]
    pub fn as_dict(&self) -> Option<&BTreeMap<String, PlistValue>> {
        match self {
            PlistValue::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    /// The value as an array slice, when it is a [`PlistValue::Array`].
    #[must_use]
    pub fn as_array(&self) -> Option<&[PlistValue]> {
        match self {
            PlistValue::Array(items) => Some(items),
            _ => None,
        }
    }

    /// The variant name used in parse-error messages.
    const fn kind(&self) -> &'static str {
        match self {
            PlistValue::Str(_) => "a string",
            PlistValue::Data(_) => "a data blob",
            PlistValue::Array(_) => "an array",
            PlistValue::Dict(_) => "a dictionary",
        }
    }
}

/// The characters that terminate an unquoted atom.
fn is_atom_delimiter(ch: char) -> bool {
    matches!(
        ch,
        '(' | ')' | '{' | '}' | '<' | '>' | ',' | ';' | '=' | '"'
    ) || ch.is_whitespace()
        || ch == '/'
}

/// Parses one  value spanning the whole input (leading and
/// trailing whitespace/comments are skipped; anything else after the value
/// is a parse error).
///
/// # Errors
///
/// [`PbxprojError::Parse`] (`HBR-0405`) with the offending offset for any
/// input outside the documented subset.
pub fn parse_value(text: &str) -> PbxprojResult<PlistValue> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        pos: 0,
    };
    parser.skip_trivia();
    let value = parser.parse_value()?;
    parser.skip_trivia();
    if parser.pos != parser.chars.len() {
        return Err(parser.error("unexpected trailing content"));
    }
    Ok(value)
}

/// Parses a `.pbxproj` document: the whole input must be one root
/// dictionary (the `// !$*UTF8*$!` prologue is a comment and skips as
/// trivia).
///
/// # Errors
///
/// [`PbxprojError::Parse`] (`HBR-0405`) for -level failures,
/// [`PbxprojError::InvalidDocument`] (`HBR-0406`) when the root is not a
/// dictionary.
pub fn parse_document(text: &str) -> PbxprojResult<PlistValue> {
    let value = parse_value(text)?;
    if matches!(value, PlistValue::Dict(_)) {
        Ok(value)
    } else {
        Err(PbxprojError::InvalidDocument {
            detail: format!("the root must be a dictionary, found {}", value.kind()),
        })
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn error(&self, detail: impl std::fmt::Display) -> PbxprojError {
        PbxprojError::Parse {
            detail: format!("{detail} at offset {}", self.pos),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_trivia(&mut self) {
        loop {
            let Some(ch) = self.peek() else { return };
            if ch.is_whitespace() {
                self.pos += 1;
            } else if ch == '/' {
                match self.chars.get(self.pos + 1) {
                    Some('/') => {
                        self.pos += 2;
                        while let Some(ch) = self.peek() {
                            self.pos += 1;
                            if ch == '\n' {
                                break;
                            }
                        }
                    }
                    Some('*') => {
                        self.pos += 2;
                        while let Some(ch) = self.peek() {
                            self.pos += 1;
                            if ch == '*' && self.peek() == Some('/') {
                                self.pos += 1;
                                break;
                            }
                        }
                    }
                    _ => return,
                }
            } else {
                return;
            }
        }
    }

    fn parse_value(&mut self) -> PbxprojResult<PlistValue> {
        let Some(ch) = self.peek() else {
            return Err(self.error("expected a value, found end of input"));
        };
        match ch {
            '{' => self.parse_dict(),
            '(' => self.parse_array(),
            '<' => self.parse_data(),
            '"' => {
                let text = self.parse_quoted()?;
                Ok(PlistValue::Str(text))
            }
            '/' => Err(self.error("expected a value")),
            _ => self.parse_atom(),
        }
    }

    fn parse_quoted(&mut self) -> PbxprojResult<String> {
        debug_assert_eq!(self.peek(), Some('"'));
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.error("unterminated quoted string"));
            };
            self.pos += 1;
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let escaped = self.parse_escape()?;
                    if let Some(escaped) = escaped {
                        out.push(escaped);
                    }
                }
                _ => out.push(ch),
            }
        }
    }

    /// Parses one escape after the backslash; `None` for `\` + newline
    /// line continuations, which contribute nothing.
    fn parse_escape(&mut self) -> PbxprojResult<Option<char>> {
        let Some(ch) = self.peek() else {
            return Err(self.error("unterminated escape sequence"));
        };
        self.pos += 1;
        match ch {
            '"' => Ok(Some('"')),
            '\\' => Ok(Some('\\')),
            'n' => Ok(Some('\n')),
            't' => Ok(Some('\t')),
            'r' => Ok(Some('\r')),
            'U' | 'u' => {
                let mut value: u32 = 0;
                for _ in 0..4 {
                    let Some(digit) = self.peek().and_then(|ch| ch.to_digit(16)) else {
                        return Err(self.error("\\U escape needs exactly four hex digits"));
                    };
                    self.pos += 1;
                    value = value * 16 + digit;
                }
                char::from_u32(value)
                    .map(Some)
                    .ok_or_else(|| self.error("\\U escape is not a Unicode scalar"))
            }
            '0'..='7' => {
                let mut value: u32 = ch.to_digit(8).unwrap_or_default();
                for _ in 0..2 {
                    let Some(digit) = self.peek().and_then(|ch| ch.to_digit(8)) else {
                        break;
                    };
                    self.pos += 1;
                    value = value * 8 + digit;
                }
                char::from_u32(value)
                    .map(Some)
                    .ok_or_else(|| self.error("octal escape is not a Unicode scalar"))
            }
            '\n' => Ok(None),
            other => Err(self.error(format!("unsupported escape \\{other}"))),
        }
    }

    fn parse_atom(&mut self) -> PbxprojResult<PlistValue> {
        let start = self.pos;
        let mut text = String::new();
        while let Some(ch) = self.peek() {
            // Delimiters include `/` (a comment starting mid-atom ends it).
            if is_atom_delimiter(ch) {
                break;
            }
            text.push(ch);
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.error("expected a value"));
        }
        Ok(PlistValue::Str(text))
    }

    fn parse_data(&mut self) -> PbxprojResult<PlistValue> {
        debug_assert_eq!(self.peek(), Some('<'));
        self.pos += 1;
        let mut hex = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.error("unterminated data blob"));
            };
            match ch {
                '>' => {
                    self.pos += 1;
                    return Ok(PlistValue::Data(hex));
                }
                ch if ch.is_whitespace() => self.pos += 1,
                ch if ch.is_ascii_hexdigit() => {
                    hex.push(ch.to_ascii_uppercase());
                    self.pos += 1;
                }
                _ => return Err(self.error(format!("non-hex character {ch:?} in data blob"))),
            }
        }
    }

    fn parse_array(&mut self) -> PbxprojResult<PlistValue> {
        debug_assert_eq!(self.peek(), Some('('));
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_trivia();
            match self.peek() {
                None => return Err(self.error("unterminated array")),
                Some(')') => {
                    self.pos += 1;
                    return Ok(PlistValue::Array(items));
                }
                Some(',') => {
                    self.pos += 1;
                }
                Some(_) => items.push(self.parse_value()?),
            }
        }
    }

    fn parse_dict(&mut self) -> PbxprojResult<PlistValue> {
        debug_assert_eq!(self.peek(), Some('{'));
        self.pos += 1;
        let mut entries = BTreeMap::new();
        loop {
            self.skip_trivia();
            match self.peek() {
                None => return Err(self.error("unterminated dictionary")),
                Some('}') => {
                    self.pos += 1;
                    return Ok(PlistValue::Dict(entries));
                }
                Some(_) => {
                    let key = self.parse_value()?;
                    let Some(key) = key.as_str().map(ToOwned::to_owned) else {
                        return Err(self.error("dictionary keys must be strings"));
                    };
                    self.skip_trivia();
                    if self.peek() != Some('=') {
                        return Err(self.error("expected '=' after dictionary key"));
                    }
                    self.pos += 1;
                    self.skip_trivia();
                    let value = self.parse_value()?;
                    self.skip_trivia();
                    if self.peek() != Some(';') {
                        return Err(self.error("expected ';' after dictionary entry"));
                    }
                    self.pos += 1;
                    entries.insert(key, value);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_blobs_normalize_to_uppercase_hex() {
        let value = parse_value("<ab Cd01>").expect("parses");
        assert_eq!(value, PlistValue::Data("ABCD01".to_owned()));
    }

    #[test]
    fn unterminated_block_comment_fails() {
        let error = parse_value("/* no end").expect_err("unterminated comment");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0405");
    }
}
