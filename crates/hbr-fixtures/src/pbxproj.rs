//! Deterministic ``OpenStep``-plist fixture builder for `.pbxproj` documents
//! (§12 HM-08). Documents serialize with sorted keys, fixed indentation and
//! quoted strings, so two runs are byte-identical (A1) and HM-07's parser
//! has a stable corpus to pin against.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{FixturesError, FixturesResult};

/// Maximum nesting depth an ``OpenStep`` value may reach.
const MAX_DEPTH: u32 = 32;

/// An ``OpenStep`` plist value: the subset a `.pbxproj` fixture needs.
#[derive(Clone, Debug, PartialEq)]
pub enum OsValue {
    /// A quoted string.
    Str(String),
    /// An ordered array.
    Array(Vec<OsValue>),
    /// A key-sorted dictionary.
    Dict(BTreeMap<String, OsValue>),
    /// Raw bytes, rendered as the ``OpenStep`` `<AABB…>` hex literal.
    Data(Vec<u8>),
}

impl OsValue {
    /// Builds an [`OsValue::Str`].
    #[must_use]
    pub fn str(text: impl Into<String>) -> Self {
        OsValue::Str(text.into())
    }

    /// Builds an [`OsValue::Dict`] from `(key, value)` pairs.
    #[must_use]
    pub fn dict<K: Into<String>, I: IntoIterator<Item = (K, OsValue)>>(entries: I) -> Self {
        OsValue::Dict(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    /// Quotes and escapes a string the way canonical ``OpenStep`` expects:
    /// always quoted, `\` `"` and control characters escaped.
    fn write_quoted(out: &mut String, text: &str) {
        out.push('"');
        for ch in text.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                ch if ch.is_control() => {
                    let _ = write!(out, "\\U{:04x}", ch as u32);
                }
                ch => out.push(ch),
            }
        }
        out.push('"');
    }

    fn write(&self, out: &mut String, depth: u32) -> FixturesResult<()> {
        if depth > MAX_DEPTH {
            return Err(FixturesError::InvalidInput {
                detail: format!("pbxproj nesting exceeds {MAX_DEPTH} levels"),
            });
        }
        match self {
            OsValue::Str(text) => Self::write_quoted(out, text),
            OsValue::Data(bytes) => {
                out.push('<');
                for byte in bytes {
                    let _ = write!(out, "{byte:02X}");
                }
                out.push('>');
            }
            OsValue::Array(items) => {
                out.push_str("(\n");
                for (index, item) in items.iter().enumerate() {
                    indent(out, depth + 1);
                    item.write(out, depth + 1)?;
                    if index + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                indent(out, depth);
                out.push(')');
            }
            OsValue::Dict(entries) => {
                out.push_str("{\n");
                // BTreeMap iteration is sorted: canonical key order.
                for (key, value) in entries {
                    indent(out, depth + 1);
                    Self::write_quoted(out, key);
                    out.push_str(" = ");
                    value.write(out, depth + 1)?;
                    out.push_str(";\n");
                }
                indent(out, depth);
                out.push('}');
            }
        }
        Ok(())
    }
}

/// Two-space indentation per depth level.
fn indent(out: &mut String, depth: u32) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// A `.pbxproj` fixture document: the `// !$*UTF8*$!` prologue plus a root
/// ``OpenStep`` dictionary.
#[derive(Clone, Debug)]
pub struct PbxprojDoc {
    root: OsValue,
}

impl PbxprojDoc {
    /// Builds a document with the given root dictionary (the raw escape
    /// hatch; use [`PbxprojDoc::from_entries`] for the common
    /// `archiveVersion/objectVersion/objects` shape).
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when the root is not a dictionary.
    pub fn new(root: OsValue) -> FixturesResult<Self> {
        if !matches!(root, OsValue::Dict(_)) {
            return Err(FixturesError::InvalidInput {
                detail: "pbxproj root must be a dictionary".to_owned(),
            });
        }
        Ok(PbxprojDoc { root })
    }

    /// Builds the common fixture shape: `archiveVersion`, `objectVersion`,
    /// an empty `classes` array and an `objects` dictionary from the given
    /// `(object-id, value)` entries.
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when an object id is not a 24-char
    /// hex key or the same id appears twice (a silent overwrite would break
    /// determinism and honesty of the fixture).
    pub fn from_entries<K: AsRef<str>, I: IntoIterator<Item = (K, OsValue)>>(
        entries: I,
    ) -> FixturesResult<Self> {
        let mut objects = BTreeMap::new();
        for (id, value) in entries {
            let id = id.as_ref();
            if !is_object_id(id) {
                return Err(FixturesError::InvalidInput {
                    detail: format!("pbxproj object id {id:?} is not a 24-char hex key"),
                });
            }
            if objects.contains_key(id) {
                return Err(FixturesError::InvalidInput {
                    detail: format!("pbxproj object id {id:?} appears twice"),
                });
            }
            objects.insert(id.to_owned(), value);
        }
        let root = OsValue::dict([
            ("archiveVersion", OsValue::str("1")),
            ("objectVersion", OsValue::str("56")),
            ("classes", OsValue::Array(Vec::new())),
            ("objects", OsValue::Dict(objects)),
        ]);
        Ok(PbxprojDoc { root })
    }

    /// Renders the document: prologue, root dictionary, trailing newline.
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when the tree exceeds `MAX_DEPTH`.
    pub fn to_text(&self) -> FixturesResult<String> {
        let mut out = String::from("// !$*UTF8*$!\n");
        self.root.write(&mut out, 0)?;
        out.push('\n');
        Ok(out)
    }
}

/// Whether `id` is a 24-character hexadecimal Xcode-style object key.
fn is_object_id(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_ids_must_be_24_hex_chars() {
        assert!(is_object_id("1A00000000000000000000AA"));
        assert!(!is_object_id("too-short"));
        assert!(!is_object_id("1A00000000000000000000ZZ"));
    }

    #[test]
    fn non_dict_root_is_rejected() {
        let error =
            PbxprojDoc::new(OsValue::str("not a dict")).expect_err("non-dict root rejected");
        assert!(
            error.to_string().contains("must be a dictionary"),
            "named defect: {error}"
        );
    }

    #[test]
    fn strings_always_quote_and_escape() {
        let mut out = String::new();
        OsValue::write_quoted(&mut out, "say \"hi\" \\ now");
        assert_eq!(out, "\"say \\\"hi\\\" \\\\ now\"");
    }
}
