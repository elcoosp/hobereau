//! Deterministic XML plist fixture builder (§12 HM-05). Dict keys serialize
//! in sorted order with fixed indentation, giving canonical bytes for
//! golden comparisons and bundle digests (HM-11 leans on this).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{FixturesError, FixturesResult};

/// Maximum nesting depth a plist value may reach; deeper trees are a
/// builder-input defect, not a stack-smashing hazard.
const MAX_DEPTH: u32 = 32;

/// A plist value subset: what fixture Info.plists and bundle manifests need
/// (§12 HM-05). Dicts are `BTreeMap`s, so serialization is canonical.
#[derive(Clone, Debug, PartialEq)]
pub enum PlistValue {
    /// A string value.
    String(String),
    /// A signed integer value.
    Integer(i64),
    /// A finite floating-point value.
    Real(f64),
    /// A boolean value.
    Boolean(bool),
    /// Raw bytes, base64-encoded on output.
    Data(Vec<u8>),
    /// An ordered array.
    Array(Vec<PlistValue>),
    /// A key-sorted dictionary.
    Dict(BTreeMap<String, PlistValue>),
}

impl PlistValue {
    /// Builds a [`PlistValue::Dict`] from `(key, value)` pairs.
    #[must_use]
    pub fn dict<K: Into<String>, I: IntoIterator<Item = (K, PlistValue)>>(entries: I) -> Self {
        PlistValue::Dict(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }

    /// Renders the canonical XML plist representation (Apple's
    /// `PropertyList-1.0.dtd` subset), with a trailing newline.
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when a real is not finite or the
    /// tree exceeds `MAX_DEPTH`.
    pub fn to_xml(&self) -> FixturesResult<String> {
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n",
        );
        self.write_xml(&mut out, 0)?;
        out.push_str("</plist>\n");
        Ok(out)
    }

    fn write_xml(&self, out: &mut String, depth: u32) -> FixturesResult<()> {
        if depth > MAX_DEPTH {
            return Err(FixturesError::InvalidInput {
                detail: format!("plist nesting exceeds {MAX_DEPTH} levels"),
            });
        }
        match self {
            PlistValue::String(text) => {
                indent(out, depth);
                write_tag(out, "string", &xml_escape(text));
            }
            PlistValue::Integer(value) => {
                indent(out, depth);
                write_tag(out, "integer", &value.to_string());
            }
            PlistValue::Real(value) => {
                if !value.is_finite() {
                    return Err(FixturesError::InvalidInput {
                        detail: format!("plist real must be finite, got {value}"),
                    });
                }
                indent(out, depth);
                write_tag(out, "real", &rust_float(*value));
            }
            PlistValue::Boolean(value) => {
                indent(out, depth);
                let _ = writeln!(out, "<{}/>", if *value { "true" } else { "false" });
            }
            PlistValue::Data(bytes) => {
                indent(out, depth);
                write_tag(out, "data", &base64(bytes));
            }
            PlistValue::Array(items) => {
                indent(out, depth);
                if items.is_empty() {
                    out.push_str("<array/>\n");
                    return Ok(());
                }
                out.push_str("<array>\n");
                for item in items {
                    item.write_xml(out, depth + 1)?;
                }
                indent(out, depth);
                out.push_str("</array>\n");
            }
            PlistValue::Dict(entries) => {
                indent(out, depth);
                if entries.is_empty() {
                    out.push_str("<dict/>\n");
                    return Ok(());
                }
                out.push_str("<dict>\n");
                // BTreeMap iteration is sorted: canonical key order.
                for (key, value) in entries {
                    indent(out, depth + 1);
                    write_tag(out, "key", &xml_escape(key));
                    value.write_xml(out, depth + 1)?;
                }
                indent(out, depth);
                out.push_str("</dict>\n");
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

/// Writes `<tag>body</tag>` on its own line.
fn write_tag(out: &mut String, tag: &str, body: &str) {
    let _ = writeln!(out, "<{tag}>{body}</{tag}>");
}

/// Escapes the five XML special characters.
fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Renders a finite `f64` with Rust's shortest round-trip formatting; the
/// `.0` suffix keeps integral floats unambiguous (`2` vs `2.0`).
fn rust_float(value: f64) -> String {
    let rendered = value.to_string();
    if rendered.contains(['.', 'e', 'E']) {
        rendered
    } else {
        format!("{rendered}.0")
    }
}

/// Standard base64 with padding (hand-rolled: no `base64` crate on the
/// approved dependency list).
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(triple >> 18) as usize & 63] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(triple >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[triple as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_standard_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0x00, 0xff, 0x10, 0x7f, 0x80]), "AP8Qf4A=");
    }

    #[test]
    fn dict_keys_serialize_sorted_and_escaped() {
        let value = PlistValue::dict([
            ("Zebra", PlistValue::String("late".into())),
            ("Alpha & <Beta>", PlistValue::String("a&b<c>".into())),
        ]);
        let xml = value.to_xml().expect("serializes");
        let alpha = xml
            .find("<key>Alpha &amp; &lt;Beta&gt;</key>")
            .expect("escaped key");
        let zebra = xml.find("<key>Zebra</key>").expect("plain key");
        assert!(alpha < zebra, "keys render sorted: {xml}");
    }

    #[test]
    fn real_rejects_non_finite_values() {
        let error = PlistValue::Real(f64::NAN)
            .to_xml()
            .expect_err("NaN rejected");
        assert!(
            error.to_string().contains("must be finite"),
            "named defect: {error}"
        );
    }
}
