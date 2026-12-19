//! Deterministic XML plist fixture builder (§12 HM-08). Dict keys serialize
//! in sorted order with fixed indentation, giving canonical bytes for
//! golden comparisons and bundle digests (HM-11 leans on this).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{FixturesError, FixturesResult};

/// Maximum nesting depth a plist value may reach; deeper trees are a
/// builder-input defect, not a stack-smashing hazard.
const MAX_DEPTH: u32 = 32;

/// A plist value subset: what fixture Info.plists and bundle manifests need
/// (§12 HM-08). Dicts are `BTreeMap`s, so serialization is canonical.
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

    /// Renders the canonical binary plist representation (`bplist00`
    /// subset): one encoded node per value, 1-byte object references while
    /// the tree stays under 256 nodes, byte offsets sized to the file, and
    /// the standard 32-byte trailer. Dicts iterate in sorted key order, so
    /// two runs are byte-identical (HM-08 A1).
    ///
    /// # Errors
    ///
    /// [`FixturesError::InvalidInput`] when a real is not finite or the
    /// tree exceeds `MAX_DEPTH`.
    pub fn to_binary(&self) -> FixturesResult<Vec<u8>> {
        let mut objects: Vec<PlistObject> = Vec::new();
        self.append_object(&mut objects, 0)?;
        let mut body: Vec<u8> = b"bplist00".to_vec();
        let mut offsets: Vec<u64> = Vec::with_capacity(objects.len());
        for object in &objects {
            offsets.push(u64::try_from(body.len()).unwrap_or(u64::MAX));
            object.encode(&mut body, objects.len());
        }
        let offset_table_offset = body.len();
        // The largest offset is the last one; size the offset entries to
        // it (1..=8 bytes, big-endian).
        let offset_size = bytes_needed(offsets.iter().copied().max().unwrap_or(0));
        let ref_size = if objects.len() < 256 { 1 } else { 2 };
        for offset in &offsets {
            write_be(&mut body, *offset, offset_size);
        }
        // Trailer: 6 reserved bytes, offset/ref sizes, then the object
        // count, the root index (0) and the offset-table position as BE u64.
        body.extend_from_slice(&[0u8; 6]);
        body.push(offset_size);
        body.push(ref_size);
        write_be(
            &mut body,
            u64::try_from(objects.len()).unwrap_or(u64::MAX),
            8,
        );
        write_be(&mut body, 0, 8);
        write_be(
            &mut body,
            u64::try_from(offset_table_offset).unwrap_or(u64::MAX),
            8,
        );
        Ok(body)
    }

    /// Appends `self` (and its children) to the object list; returns the
    /// appended object's index (the root is always index 0).
    fn append_object(&self, objects: &mut Vec<PlistObject>, depth: u32) -> FixturesResult<usize> {
        if depth > MAX_DEPTH {
            return Err(FixturesError::InvalidInput {
                detail: format!("plist nesting exceeds {MAX_DEPTH} levels"),
            });
        }
        let object = match self {
            PlistValue::String(text) => {
                if text.is_ascii() {
                    PlistObject::AsciiString(text.clone())
                } else {
                    PlistObject::UnicodeString(text.clone())
                }
            }
            PlistValue::Integer(value) => PlistObject::Integer(*value),
            PlistValue::Real(value) => {
                if !value.is_finite() {
                    return Err(FixturesError::InvalidInput {
                        detail: format!("plist real must be finite, got {value}"),
                    });
                }
                PlistObject::Real(*value)
            }
            PlistValue::Boolean(value) => PlistObject::Boolean(*value),
            PlistValue::Data(bytes) => PlistObject::Data(bytes.clone()),
            PlistValue::Array(items) => {
                objects.push(PlistObject::Boolean(false)); // placeholder slot
                let index = objects.len() - 1;
                let mut refs = Vec::with_capacity(items.len());
                for item in items {
                    let child = item.append_object(objects, depth + 1)?;
                    refs.push(u32::try_from(child).unwrap_or(u32::MAX));
                }
                objects[index] = PlistObject::Array(refs);
                return Ok(index);
            }
            PlistValue::Dict(entries) => {
                objects.push(PlistObject::Boolean(false)); // placeholder slot
                let index = objects.len() - 1;
                let mut key_refs = Vec::with_capacity(entries.len());
                let mut value_refs = Vec::with_capacity(entries.len());
                // BTreeMap iteration is sorted: canonical key order.
                for (key, value) in entries {
                    let key_index =
                        PlistValue::String(key.clone()).append_object(objects, depth + 1)?;
                    key_refs.push(u32::try_from(key_index).unwrap_or(u32::MAX));
                    let value_index = value.append_object(objects, depth + 1)?;
                    value_refs.push(u32::try_from(value_index).unwrap_or(u32::MAX));
                }
                objects[index] = PlistObject::Dict(key_refs, value_refs);
                return Ok(index);
            }
        };
        objects.push(object);
        Ok(objects.len() - 1)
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

/// One flattened binary-plist node: scalars hold their payloads, containers
/// hold reference indices into the object list.
enum PlistObject {
    /// An ASCII string (`0x5?`/`0x7?` marker family is unused; ASCII
    /// strings use `0x6?`-style single-byte encodings with `0x70|len`).
    AsciiString(String),
    /// A UTF-16BE string for non-ASCII text (`0x60|len`).
    UnicodeString(String),
    /// A signed integer in the minimal byte width (negative uses 8).
    Integer(i64),
    /// A big-endian IEEE-754 double.
    Real(f64),
    /// A boolean singleton byte.
    Boolean(bool),
    /// A raw byte blob.
    Data(Vec<u8>),
    /// An array of child references.
    Array(Vec<u32>),
    /// A dictionary: key references then value references.
    Dict(Vec<u32>, Vec<u32>),
}

/// The byte width needed to represent `value` big-endian (1..=8).
fn bytes_needed(value: u64) -> u8 {
    let mut width = 1u8;
    let mut rest = value >> 8;
    while rest > 0 {
        rest >>= 8;
        width += 1;
    }
    width
}

/// Appends the low `width` bytes of `value` big-endian.
fn write_be(out: &mut Vec<u8>, value: u64, width: u8) {
    let bytes = value.to_be_bytes();
    let start = usize::from(8 - width);
    out.extend_from_slice(&bytes[start..]);
}

/// Appends `count` as a marker-scoped length (0..=14 inline, otherwise a
/// minimal-width big-endian integer after the 0xF nibble).
fn write_count(out: &mut Vec<u8>, marker: u8, count: usize) {
    if count < 15 {
        out.push(marker | u8::try_from(count).unwrap_or(14));
    } else {
        out.push(marker | 0x0F);
        let value = u64::try_from(count).unwrap_or(u64::MAX);
        let width = bytes_needed(value);
        out.push(0x10 | (width - 1));
        write_be(out, value, width);
    }
}

impl PlistObject {
    /// Encodes this node (and its payload) into `out`.
    fn encode(&self, out: &mut Vec<u8>, total_objects: usize) {
        let ref_size = if total_objects < 256 { 1 } else { 2 };
        match self {
            PlistObject::AsciiString(text) => {
                write_count(out, 0x50, text.len());
                out.extend_from_slice(text.as_bytes());
            }
            PlistObject::UnicodeString(text) => {
                let units: Vec<u16> = text.encode_utf16().collect();
                write_count(out, 0x60, units.len());
                for unit in units {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
            }
            PlistObject::Integer(value) => {
                if *value >= 0 {
                    let magnitude = u64::try_from(*value).unwrap_or(u64::MAX);
                    let width = bytes_needed(magnitude).max(1);
                    // Apple encodes ints at 1/2/4/8 bytes only.
                    let width = match width {
                        0..=1 => 1usize,
                        2 => 2,
                        3 => 4,
                        _ => 8,
                    };
                    out.push(0x10 | u8::try_from(width.ilog2()).unwrap_or(3));
                    write_be(out, magnitude, u8::try_from(width).unwrap_or(8));
                } else {
                    out.push(0x13);
                    write_be(out, u64::from_be_bytes((*value).to_be_bytes()), 8);
                }
            }
            PlistObject::Real(value) => {
                out.push(0x23);
                out.extend_from_slice(&value.to_be_bytes());
            }
            PlistObject::Boolean(value) => {
                out.push(if *value { 0x09 } else { 0x08 });
            }
            PlistObject::Data(bytes) => {
                write_count(out, 0x40, bytes.len());
                out.extend_from_slice(bytes);
            }
            PlistObject::Array(refs) => {
                write_count(out, 0xA0, refs.len());
                for reference in refs {
                    write_be(out, u64::from(*reference), ref_size);
                }
            }
            PlistObject::Dict(key_refs, value_refs) => {
                write_count(out, 0xD0, key_refs.len());
                for reference in key_refs {
                    write_be(out, u64::from(*reference), ref_size);
                }
                for reference in value_refs {
                    write_be(out, u64::from(*reference), ref_size);
                }
            }
        }
    }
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
