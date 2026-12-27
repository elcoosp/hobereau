//! The canonical AST view ([`PlistValue`]) and the v1-compatibility parse
//! entry points ([`parse_document`], [`parse_value`]).
//!
//! The lossless CST (see [`crate::cst`]) is the primary parse product
//! since HM-35; these wrappers keep the AST-shaped seam the model
//! importer ([`crate::import_targets`]) consumes. The display file name
//! of compat-parsed documents is `<pbxproj>` — callers that own a real
//! file identity should use [`crate::parse`] directly so spans name the
//! file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{ParseLimits, PbxprojError, PbxprojResult};

/// An `OpenStep` plist value: the subset a `.pbxproj` document contains.
///
/// Serialization is the externally tagged JSON used by the golden AST
/// tests (`{"Str": …}`, `{"Data": "HEX"}`, `{"Array": […]}`,
/// `{"Dict": {…}}`); dict keys are a `BTreeMap`, so renders are sorted and
/// golden-stable across runs. Duplicate keys resolve last-wins (the CST
/// keeps every entry; this view is canonical).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PlistValue {
    /// A string — a quoted string or an unquoted atom.
    Str(String),
    /// Raw bytes rendered as the `<AABB…>` hex literal, stored as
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

    /// The variant name used in document-shape error messages.
    const fn kind(&self) -> &'static str {
        match self {
            PlistValue::Str(_) => "a string",
            PlistValue::Data(_) => "a data blob",
            PlistValue::Array(_) => "an array",
            PlistValue::Dict(_) => "a dictionary",
        }
    }
}

/// Lowers one build setting's value into its canonical string form: a
/// string verbatim, or an array of strings joined with single spaces in
/// declaration order (Xcode's list-valued setting rendering — the compile
/// flags split the joined value back into words). Anything else is the
/// refusal reason for `HBR-0407`.
pub(crate) fn setting_string(value: &PlistValue) -> Result<String, &'static str> {
    match value {
        PlistValue::Str(text) => Ok(text.clone()),
        PlistValue::Array(items) => {
            let mut joined = String::new();
            for (index, item) in items.iter().enumerate() {
                let Some(text) = item.as_str() else {
                    return Err("is an array with a non-string entry");
                };
                if index > 0 {
                    joined.push(' ');
                }
                joined.push_str(text);
            }
            Ok(joined)
        }
        _ => Err("is not a string or an array of strings"),
    }
}

/// The display file name compat-parsed documents carry in their spans.
const COMPAT_FILE: &str = "<pbxproj>";

/// Parses one `OpenStep` value spanning the whole input (leading and
/// trailing whitespace/comments are skipped; anything else after the value
/// is a parse error) and returns the canonical AST view.
///
/// For the lossless tree, the header summary and file-named spans use
/// [`crate::parse`].
///
/// # Errors
///
/// [`PbxprojError::Parse`] (`HBR-0405`) with the offending span for any
/// input outside the documented subset; the [`ParseLimits`] defaults
/// apply.
pub fn parse_value(text: &str) -> PbxprojResult<PlistValue> {
    let cst = crate::parser::parse(text, COMPAT_FILE, &ParseLimits::default())?;
    Ok(cst.to_ast())
}

/// Parses a `.pbxproj` document: the whole input must be one root
/// dictionary (the `// !$*UTF8*$!` prologue is a comment and skips as
/// trivia) — the canonical AST view of it.
///
/// # Errors
///
/// [`PbxprojError::Parse`] (`HBR-0405`) for parse-level failures,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_blobs_normalize_to_uppercase_hex() {
        let value = parse_value("<ab Cd01>").expect("parses");
        assert_eq!(value, PlistValue::Data("ABCD01".to_owned()));
    }

    #[test]
    fn compat_document_requires_a_root_dictionary() {
        let error = parse_document("just-an-atom").expect_err("non-dict root");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0406");
    }
}
