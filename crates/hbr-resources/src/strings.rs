//! The `.strings` compiler (HM-72 scope: ".strings and .stringsdict"):
//! the old-style `.strings` reader (quoted keys and values, `//` and
//! `/* */` comments, C-style escapes) and the deterministic binary
//! compile — every compiled `.strings` file is a `bplist00` dictionary
//! of string keys to string values, exactly the shape Xcode's
//! `CopyStringsFile` emits, with sorted keys so equal inputs compile to
//! equal bytes (A2). `InfoPlist.strings` rides the same compiler: it is
//! a `.strings` file whose keys are Info.plist keys (HM-29 owns the
//! plist side of that pairing).
//!
//! Engine identity: [`STRINGS_ENGINE_VERSION`] rides the resource action
//! key, so a compiler change recompiles.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{ResourceError, ResourceResult};
use crate::plist::{PLIST_ENGINE_VERSION, write_binary_plist};
use crate::value::PlistValue;

/// The `.strings` engine's version: rides the action state key, so a
/// compiler change recompiles every strings-derived output.
pub const STRINGS_ENGINE_VERSION: &str = "1";

/// The `.stringsdict` engine's version: rides the action state key.
pub const STRINGSDICT_ENGINE_VERSION: &str = "1";

/// Parses an old-style `.strings` source into its `(key, value)` pairs in
/// source order (duplicate keys refuse — the compile is deterministic,
/// and a silent last-wins would hide a real defect).
///
/// The subset: quoted strings only (a bare identifier refuses), the
/// escapes `\n`, `\t`, `\r`, `\a`, `\b`, `\f`, `\v`, `\\`, `\"`, `\'`,
/// one-to-three octal digits and `\UXXXX` code points, `//` line
/// comments and `/* */` block comments, and `;` entry separators.
///
/// # Errors
///
/// [`ResourceError::StringsInvalid`] carrying the 1-based line of the
/// first syntax error.
pub fn parse_strings(source: &str, path: &Path) -> ResourceResult<Vec<(String, String)>> {
    parse_strings_inner(source).map_err(|(line, detail)| ResourceError::StringsInvalid {
        path: path.display().to_string(),
        line,
        detail,
    })
}

/// Compiles an old-style `.strings` source to the deterministic binary
/// form: a `bplist00` dictionary with sorted keys (A2). The compiled
/// bytes parse back through [`crate::parse_binary_plist`].
///
/// # Errors
///
/// [`ResourceError::StringsInvalid`] on a syntax error or a duplicate
/// key; [`ResourceError::PlistCompileFailed`] never for a valid pair
/// list (all keys and values are strings by construction).
pub fn compile_strings(source: &str, path: &Path) -> ResourceResult<Vec<u8>> {
    let pairs = parse_strings(source, path)?;
    let mut table = BTreeMap::new();
    for (key, value) in pairs {
        if table.insert(key.clone(), value).is_some() {
            return Err(ResourceError::StringsInvalid {
                path: path.display().to_string(),
                line: 0,
                detail: format!("duplicate key: {key:?}"),
            });
        }
    }
    let dictionary = table
        .into_iter()
        .map(|(key, value)| (key, PlistValue::String(value)))
        .collect();
    write_binary_plist(&PlistValue::Dictionary(dictionary))
}

/// Compiles a `.stringsdict` source (an XML plist of plural-entry
/// dictionaries) to the deterministic binary form, validating every
/// plural entry: an `NSStringFormatSpecTypeKey` of
/// `NSStringPluralRuleType` requires the `NSStringLocalizedFormatKey`,
/// the `NSStringFormatValueTypeKey` and at least one plural category
/// (`zero`, `one`, `two`, `few`, `many`, `other`) with string values.
///
/// # Errors
///
/// [`ResourceError::PlistInvalid`] when the XML fails the subset reader;
/// [`ResourceError::StringsdictInvalid`] on a structural refusal;
/// [`ResourceError::PlistCompileFailed`] when the writer refuses the
/// tree.
pub fn compile_stringsdict(source: &str, path: &Path) -> ResourceResult<Vec<u8>> {
    let value = crate::plist::parse_xml_plist(source, path)?;
    let PlistValue::Dictionary(entries) = &value else {
        return Err(ResourceError::StringsdictInvalid {
            path: path.display().to_string(),
            detail: "the top level is not a dictionary".to_owned(),
        });
    };
    for (key, entry) in entries {
        validate_plural_entry(entry).map_err(|detail| ResourceError::StringsdictInvalid {
            path: path.display().to_string(),
            detail: format!("{key}: {detail}"),
        })?;
    }
    // The stringsdict compile rides the plist engine (the file IS a
    // plist) plus the stringsdict validation pass — both versions ride
    // the key.
    let _ = PLIST_ENGINE_VERSION;
    write_binary_plist(&value)
}

/// The accepted plural categories (CLDR), in their canonical order.
pub(crate) const PLURAL_CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// Validates one stringsdict entry. The Xcode shape: the entry carries
/// the `NSStringLocalizedFormatKey` and nests one dictionary per variable
/// table; a table declares `NSStringFormatSpecTypeKey` (only the
/// `NSStringPluralRuleType` kind is accepted) with the value-type key and
/// at least one plural category. A flat entry — the table and the
/// localized key in one dictionary — validates the same fields directly.
fn validate_plural_entry(entry: &PlistValue) -> Result<(), String> {
    let PlistValue::Dictionary(dict) = entry else {
        return Err("the entry is not a dictionary".to_owned());
    };
    if let Some(PlistValue::String(spec)) = dict.get("NSStringFormatSpecTypeKey") {
        if spec != "NSStringPluralRuleType" {
            return Err(format!(
                "the NSStringFormatSpecTypeKey {spec:?} is not NSStringPluralRuleType"
            ));
        }
        match dict.get("NSStringFormatValueTypeKey") {
            Some(PlistValue::String(_)) => {}
            _ => {
                return Err("the NSStringFormatValueTypeKey is missing or not a string".to_owned());
            }
        }
        validate_categories(dict)?;
        return Ok(());
    }
    if let Some(PlistValue::String(_)) = dict.get("NSStringLocalizedFormatKey") {
        for value in dict.values() {
            if matches!(value, PlistValue::Dictionary(_)) {
                validate_plural_entry(value)?;
            }
        }
        return Ok(());
    }
    // Neither key: a plain (non-plural) stringsdict table; nested
    // dictionaries still validate.
    for value in dict.values() {
        if matches!(value, PlistValue::Dictionary(_)) {
            validate_plural_entry(value)?;
        }
    }
    Ok(())
}

/// The plural categories of one table: at least one accepted category
/// with a string value; `NSString*` reserved keys are skipped.
fn validate_categories(
    dict: &std::collections::BTreeMap<String, PlistValue>,
) -> Result<(), String> {
    let mut categories = 0usize;
    for (name, value) in dict {
        if name.starts_with("NSString") {
            continue;
        }
        if !PLURAL_CATEGORIES.contains(&name.as_str()) {
            return Err(format!("the category {name:?} is not a plural category"));
        }
        if !matches!(value, PlistValue::String(_)) {
            return Err(format!("the category {name:?} value is not a string"));
        }
        categories += 1;
    }
    if categories == 0 {
        return Err("the plural table carries no category".to_owned());
    }
    Ok(())
}

/// The parsing state: the reader plus the current 1-based line.
struct StringsReader {
    chars: Vec<(usize, char)>,
    pos: usize,
}

/// The inner parser: returns `(line, detail)` on refusal.
fn parse_strings_inner(source: &str) -> Result<Vec<(String, String)>, (usize, String)> {
    let chars: Vec<(usize, char)> = source.char_indices().collect();
    let mut reader = StringsReader { chars, pos: 0 };
    let mut pairs = Vec::new();
    loop {
        reader.skip_noise()?;
        if reader.pos >= reader.chars.len() {
            return Ok(pairs);
        }
        let key = reader.quoted_string()?;
        reader.skip_noise()?;
        if !reader.take_if('=') {
            return Err(reader.refusal("expected '=' between the key and the value"));
        }
        reader.skip_noise()?;
        let value = reader.quoted_string()?;
        reader.skip_noise()?;
        if !reader.take_if(';') {
            return Err(reader.refusal("expected ';' after the entry"));
        }
        pairs.push((key, value));
    }
}

impl StringsReader {
    /// The position-bearing refusal with the current line.
    fn refusal(&self, detail: &str) -> (usize, String) {
        (self.line(), detail.to_owned())
    }

    /// The 1-based line of the current position.
    fn line(&self) -> usize {
        let mut line = 1usize;
        for (index, c) in &self.chars[..self.pos.min(self.chars.len())] {
            if *c == '\n' && *index < self.pos {
                line += 1;
            }
        }
        line
    }

    /// Skips whitespace and both comment forms.
    fn skip_noise(&mut self) -> Result<(), (usize, String)> {
        loop {
            if self.pos >= self.chars.len() {
                return Ok(());
            }
            let c = self.chars[self.pos].1;
            if c.is_whitespace() {
                self.pos += 1;
            } else if c == '/' && self.peek(1) == Some('/') {
                while self.pos < self.chars.len() && self.chars[self.pos].1 != '\n' {
                    self.pos += 1;
                }
            } else if c == '/' && self.peek(1) == Some('*') {
                let start = self.pos;
                self.pos += 2;
                loop {
                    if self.pos + 1 >= self.chars.len() {
                        return Err(self.line_refusal(start, "the /* comment is unterminated"));
                    }
                    if self.chars[self.pos].1 == '*' && self.peek(1) == Some('/') {
                        self.pos += 2;
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                return Ok(());
            }
        }
    }

    /// A line-bearing refusal anchored at `anchor`.
    fn line_refusal(&self, anchor: usize, detail: &str) -> (usize, String) {
        let mut line = 1usize;
        for (_, c) in &self.chars[..anchor.min(self.chars.len())] {
            if *c == '\n' {
                line += 1;
            }
        }
        (line, detail.to_owned())
    }

    /// The character `ahead` positions after the cursor.
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.pos + ahead).map(|(_, c)| *c)
    }

    /// Consumes `expected` when it is the current character.
    fn take_if(&mut self, expected: char) -> bool {
        if self.peek(0) == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Reads one quoted string with its escapes.
    fn quoted_string(&mut self) -> Result<String, (usize, String)> {
        if !self.take_if('"') {
            return Err(self.refusal(
                "expected a quoted string (the subset reads quoted \
                                     keys and values only)",
            ));
        }
        let mut out = String::new();
        loop {
            let Some((index, c)) = self.chars.get(self.pos).copied() else {
                return Err(self.refusal("the quoted string is unterminated"));
            };
            self.pos += 1;
            match c {
                '"' => return Ok(out),
                '\n' => {
                    return Err(self.line_refusal(
                        index,
                        "the quoted string crosses a line break without an escape",
                    ));
                }
                '\\' => out.push_str(&self.escape()?),
                _ => out.push(c),
            }
        }
    }

    /// One escape sequence after the backslash.
    fn escape(&mut self) -> Result<String, (usize, String)> {
        let Some((_, c)) = self.chars.get(self.pos).copied() else {
            return Err(self.refusal("the escape is unterminated"));
        };
        self.pos += 1;
        let decoded = match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'a' => '\u{07}',
            'b' => '\u{08}',
            'f' => '\u{0C}',
            'v' => '\u{0B}',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            'U' => {
                let mut value = 0u32;
                for _ in 0..4 {
                    let Some((_, digit)) = self.chars.get(self.pos).copied() else {
                        return Err(self.refusal("the \\U escape is truncated"));
                    };
                    let Some(hex) = digit.to_digit(16) else {
                        return Err(self.refusal("the \\U escape carries a non-hex digit"));
                    };
                    value = value * 16 + hex;
                    self.pos += 1;
                }
                char::from_u32(value)
                    .ok_or_else(|| self.refusal("the \\U escape is outside the Unicode range"))?
            }
            '0'..='7' => {
                let mut value = c.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match self.chars.get(self.pos).copied() {
                        Some((_, digit)) if digit.is_ascii_digit() => {
                            value = value.saturating_mul(8) + digit.to_digit(8).unwrap_or(0);
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
                char::from_u32(value)
                    .ok_or_else(|| self.refusal("the octal escape is out of range"))?
            }
            _ => {
                return Err(self.refusal("the escape is not in the supported set"));
            }
        };
        Ok(decoded.to_string())
    }
}
