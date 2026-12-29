//! The DER entitlements codec (HM-80 scope: "XML and DER entitlements
//! embedding", pin A2): the `CoreEntitlements` DER-plist encoding real
//! `codesign` writes into the `CodeDirectory`'s DER-entitlements special
//! slot (−7, blob magic `0xfade7172` per Apple's
//! `CSCommonPriv.h`/`cs_blobs.h`).
//!
//! The wire format (recorded against real codesign output and Apple's
//! DER dump of compiled entitlements): the outer container is an
//! APPLICATION-class constructed tag 16 (`0x70`) wrapping the version
//! `INTEGER 1` and the entitlements dictionary; the dictionary is a
//! CONTEXT-constructed tag 16 (`0xB0`) of `SEQUENCE { UTF8String key,
//! value }` entries with keys sorted alphabetically; values are
//! `UTF8String` (`0x0c`), INTEGER (`0x02`), BOOLEAN (`0x01`, true = `0xff`)
//! and SEQUENCE (`0x30`, arrays); nested dictionaries reuse `0xb0`. Data,
//! date and real values are not representable — the real encoder refuses
//! them and so does the XML mapping the A2 pin test drives (typed
//! [`SignError::EntitlementsInvalid`], never a silent skip).
//!
//! The XML form the caller starts from is the repo's plist value tree
//! (`hbr_resources::PlistValue`); the mapping into
//! [`DerPlistValue`] lives with the caller (the bundle/reseal layer owns
//! XML plists) so this codec stays dependency-clean — the A2 pin test
//! proves the two forms agree through both real seams.
use crate::error::{SignError, SignResult};

/// The `der` tag byte of the outer entitlements container (APPLICATION
/// 16, constructed).
const OUTER_TAG: u8 = 0x70;
/// The `der` tag byte of the entitlements dictionary (CONTEXT 16,
/// constructed) — nested dictionaries reuse it.
const DICT_TAG: u8 = 0xB0;
/// The `der` tag byte of a plist array (universal SEQUENCE).
const ARRAY_TAG: u8 = 0x30;
/// The `der` tag byte of a UTF-8 string (universal `UTF8String`).
const STRING_TAG: u8 = 0x0C;
/// The `der` tag byte of an integer (universal INTEGER).
const INTEGER_TAG: u8 = 0x02;
/// The `der` tag byte of a boolean (universal BOOLEAN).
const BOOL_TAG: u8 = 0x01;
/// The version integer the outer container carries (the compiled
/// entitlements format revision real `codesign` emits).
const VERSION: u8 = 1;
/// The value nesting ceiling: a DER entitlements blob past it refuses
/// typed instead of risking the stack (HM-118 A2).
const MAX_VALUE_DEPTH: u32 = 64;

/// A DER-plist value: exactly the entitlements value subset the real
/// encoder supports (string, integer, boolean, array, dictionary).
#[derive(Clone, Debug, PartialEq)]
pub enum DerPlistValue {
    /// An ordered array of values.
    Array(Vec<DerPlistValue>),
    /// A boolean (`<true/>` / `<false/>`).
    Bool(bool),
    /// A dictionary; the encoder sorts the keys alphabetically (the
    /// real encoder's canonical order — equal inputs, equal bytes).
    Dictionary(Vec<(String, DerPlistValue)>),
    /// A signed 64-bit integer.
    Integer(i64),
    /// A Unicode string.
    String(String),
}

/// Encodes the entitlements dictionary into the DER-plist blob the
/// DER-entitlements special slot carries (the bytes inside the
/// `0xfade7172` blob wrapper — the wrapper itself is the slot's framing
/// and is not part of this encoding). The value tree carries only the
/// representable shapes: the XML mapping refuses data, date and real
/// values before they reach this codec.
#[must_use]
pub fn encode_der_entitlements(value: &DerPlistValue) -> Vec<u8> {
    let mut out = Vec::new();
    // The outer container: APPLICATION 16 constructed, wrapping the
    // version INTEGER and the root dictionary.
    let mut body = Vec::new();
    tlv(INTEGER_TAG, &[VERSION], &mut body);
    encode_value(value, &mut body);
    tlv(OUTER_TAG, &body, &mut out);
    out
}

/// Decodes one DER-plist blob back into the value tree (the agreement
/// side of pin A2 and the verification-side reader).
///
/// # Errors
///
/// [`SignError::EntitlementsInvalid`] when the bytes do not parse as the
/// outer container + version + value tree.
pub fn decode_der_entitlements(bytes: &[u8]) -> SignResult<DerPlistValue> {
    let invalid = |detail: String| SignError::EntitlementsInvalid { detail };
    let (tag, content) = read_tlv(bytes).ok_or_else(|| {
        invalid("the DER entitlements blob is shorter than its TLV header".to_owned())
    })?;
    if tag != OUTER_TAG {
        return Err(invalid(format!(
            "the outer entitlements container tag {tag:#04x} is not the APPLICATION-16 \
             constructed container"
        )));
    }
    let (tag, version) = read_tlv(content).ok_or_else(|| {
        invalid("the entitlements container carries no version integer".to_owned())
    })?;
    if tag != INTEGER_TAG || version != [VERSION] {
        return Err(invalid(format!(
            "the entitlements version is not INTEGER {VERSION}"
        )));
    }
    // The root value follows the version TLV.
    decode_value(&content[tlv_len(content)..], 0)
}

/// Encodes one value TLV into `out` (recursively for constructed values).
fn encode_value(value: &DerPlistValue, out: &mut Vec<u8>) {
    match value {
        DerPlistValue::Array(items) => {
            let mut body = Vec::new();
            for item in items {
                encode_value(item, &mut body);
            }
            tlv(ARRAY_TAG, &body, out);
        }
        DerPlistValue::Bool(inner) => {
            tlv(BOOL_TAG, &[if *inner { 0xFF } else { 0x00 }], out);
        }
        DerPlistValue::Dictionary(entries) => {
            // Keys sorted alphabetically — the real encoder's canonical
            // order; equal inputs encode to equal bytes.
            let mut sorted: Vec<&(String, DerPlistValue)> = entries.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            let mut body = Vec::new();
            for (key, inner) in sorted {
                let mut entry = Vec::new();
                tlv(STRING_TAG, key.as_bytes(), &mut entry);
                encode_value(inner, &mut entry);
                tlv(ARRAY_TAG, &entry, &mut body);
            }
            tlv(DICT_TAG, &body, out);
        }
        DerPlistValue::Integer(inner) => {
            tlv(INTEGER_TAG, &signed_be_bytes(*inner), out);
        }
        DerPlistValue::String(inner) => {
            tlv(STRING_TAG, inner.as_bytes(), out);
        }
    }
}

/// Decodes one value TLV from the front of `bytes`.
fn decode_value(bytes: &[u8], depth: u32) -> SignResult<DerPlistValue> {
    let invalid = |detail: String| SignError::EntitlementsInvalid { detail };
    if depth > MAX_VALUE_DEPTH {
        return Err(invalid(format!(
            "the DER value tree nests deeper than the {MAX_VALUE_DEPTH}-level depth limit"
        )));
    }
    let Some((tag, content)) = read_tlv(bytes) else {
        return Err(invalid("the DER value tree is truncated".to_owned()));
    };
    match tag {
        ARRAY_TAG => {
            let mut items = Vec::new();
            let mut body = content;
            while !body.is_empty() {
                let item = decode_value(body, depth + 1)?;
                body = &body[tlv_len(body)..];
                items.push(item);
            }
            Ok(DerPlistValue::Array(items))
        }
        BOOL_TAG => match content {
            [0xFF] => Ok(DerPlistValue::Bool(true)),
            [0x00] => Ok(DerPlistValue::Bool(false)),
            other => Err(invalid(format!(
                "the boolean content {other:02x?} is not the DER true/false form"
            ))),
        },
        DICT_TAG => {
            let mut entries: Vec<(String, DerPlistValue)> = Vec::new();
            let mut body = content;
            while !body.is_empty() {
                let Some((entry_tag, entry_content)) = read_tlv(body) else {
                    return Err(invalid("the dictionary entry is truncated".to_owned()));
                };
                if entry_tag != ARRAY_TAG {
                    return Err(invalid(format!(
                        "the dictionary entry tag {entry_tag:#04x} is not a SEQUENCE"
                    )));
                }
                let entry_len = tlv_len(body);
                let Some((key_tag, key_content)) = read_tlv(entry_content) else {
                    return Err(invalid("the dictionary key is truncated".to_owned()));
                };
                if key_tag != STRING_TAG {
                    return Err(invalid(format!(
                        "the dictionary key tag {key_tag:#04x} is not a UTF8String"
                    )));
                }
                let key = String::from_utf8(key_content.to_vec()).map_err(|error| {
                    invalid(format!("the dictionary key is not UTF-8: {error}"))
                })?;
                let value = decode_value(&entry_content[tlv_len(entry_content)..], depth + 1)?;
                entries.push((key, value));
                body = &body[entry_len..];
            }
            Ok(DerPlistValue::Dictionary(entries))
        }
        INTEGER_TAG => {
            let number = signed_i64(content).ok_or_else(|| {
                invalid("the integer content does not fit the 64-bit range".to_owned())
            })?;
            Ok(DerPlistValue::Integer(number))
        }
        STRING_TAG => {
            let text = String::from_utf8(content.to_vec())
                .map_err(|error| invalid(format!("the string value is not UTF-8: {error}")))?;
            Ok(DerPlistValue::String(text))
        }
        other => Err(invalid(format!(
            "the value tag {other:#04x} is not a DER-plist value"
        ))),
    }
}

/// Reads one TLV header at the front of `bytes`: returns the tag byte and
/// the content slice. `None` when the header or the content is truncated.
fn read_tlv(bytes: &[u8]) -> Option<(u8, &[u8])> {
    if bytes.len() < 2 {
        return None;
    }
    let tag = bytes[0];
    let len_len = length_bytes(bytes[1])?;
    if bytes.len() < 1 + len_len {
        return None;
    }
    let length = content_length(bytes)?;
    let end = 1 + len_len + length;
    if bytes.len() < end {
        return None;
    }
    Some((tag, &bytes[1 + len_len..end]))
}

/// The total TLV length at the front of `bytes` (header + content).
fn tlv_len(bytes: &[u8]) -> usize {
    let len_len = length_bytes(bytes[1]).unwrap_or(1);
    1 + len_len + content_length(bytes).unwrap_or(0)
}

/// The number of bytes the LENGTH FIELD occupies for a first length
/// byte: 1 for the short form, 1 + count for the long form (`0x81` is
/// the marker plus one length byte).
fn length_bytes(first: u8) -> Option<usize> {
    if first < 0x80 {
        Some(1)
    } else {
        let count = usize::from(first & 0x7F);
        (1..=4).contains(&count).then_some(1 + count)
    }
}

/// The content length encoded after the tag byte.
fn content_length(bytes: &[u8]) -> Option<usize> {
    let first = *bytes.get(1)?;
    if first < 0x80 {
        return Some(usize::from(first));
    }
    let count = usize::from(first & 0x7F);
    if count == 0 || count > 4 || bytes.len() < 2 + count {
        return None;
    }
    let mut length = 0_usize;
    for byte in &bytes[2..2 + count] {
        length = (length << 8) | usize::from(*byte);
    }
    Some(length)
}

/// Appends one TLV (tag + minimal DER length + content) to `out`.
fn tlv(tag: u8, content: &[u8], out: &mut Vec<u8>) {
    out.push(tag);
    let length = content.len();
    if length < 0x80 {
        out.push(u8::try_from(length).expect("short-form length fits u8"));
    } else if length <= 0xFF {
        out.extend_from_slice(&[0x81, u8::try_from(length).expect("one-byte length fits u8")]);
    } else if length <= 0xFFFF {
        let bytes = u32::try_from(length)
            .expect("two-byte length fits u32")
            .to_be_bytes();
        out.extend_from_slice(&[0x82, bytes[2], bytes[3]]);
    } else {
        let bytes = u32::try_from(length)
            .expect("three-byte length fits u32")
            .to_be_bytes();
        out.extend_from_slice(&[0x83, bytes[1], bytes[2], bytes[3]]);
    }
    out.extend_from_slice(content);
}

/// The minimal signed big-endian bytes of an i64 (two's complement, no
/// redundant leading bytes; DER INTEGER content).
fn signed_be_bytes(value: i64) -> Vec<u8> {
    let raw = value.to_be_bytes();
    if value >= 0 {
        // Strip redundant leading 0x00 bytes, keeping one when the first
        // significant byte would otherwise read negative.
        let mut start = 0;
        while start < raw.len() - 1 && raw[start] == 0 && raw[start + 1] & 0x80 == 0 {
            start += 1;
        }
        raw[start..].to_vec()
    } else {
        // Strip redundant leading 0xFF bytes, keeping one when the first
        // significant byte would otherwise read positive.
        let mut start = 0;
        while start < raw.len() - 1 && raw[start] == 0xFF && raw[start + 1] & 0x80 != 0 {
            start += 1;
        }
        raw[start..].to_vec()
    }
}

/// The i64 value of DER INTEGER content (two's complement).
fn signed_i64(content: &[u8]) -> Option<i64> {
    if content.is_empty() || content.len() > 8 {
        return None;
    }
    let negative = content[0] & 0x80 != 0;
    let mut buffer = [if negative { 0xFF } else { 0x00 }; 8];
    buffer[8 - content.len()..].copy_from_slice(content);
    Some(i64::from_be_bytes(buffer))
}

#[cfg(test)]
mod t1 {
    use super::*;

    /// T1: the empty entitlements dictionary encodes to the exact bytes
    /// the real encoding records (`0x70 05 02 01 01 b0 00` — the outer
    /// container, the version INTEGER 1, the empty dictionary).
    #[test]
    fn t1_the_empty_dictionary_encodes_to_the_recorded_real_bytes() {
        let empty = DerPlistValue::Dictionary(Vec::new());
        let encoded = encode_der_entitlements(&empty);
        assert_eq!(
            encoded,
            vec![0x70, 0x05, 0x02, 0x01, 0x01, 0xB0, 0x00],
            "the empty dictionary rides the recorded real encoding"
        );
        let decoded = decode_der_entitlements(&encoded).expect("the empty blob decodes");
        assert_eq!(decoded, empty);
    }

    /// T1: strings, integers, booleans and arrays encode and decode
    /// round-trip; keys are sorted alphabetically regardless of input
    /// order (deterministic bytes).
    #[test]
    fn t1_values_round_trip_and_keys_sort() {
        let value = DerPlistValue::Dictionary(vec![
            (
                "com.apple.security.get-task-allow".to_owned(),
                DerPlistValue::Bool(true),
            ),
            (
                "com.apple.security.application-groups".to_owned(),
                DerPlistValue::Array(vec![DerPlistValue::String("team.example".to_owned())]),
            ),
            ("an-integer".to_owned(), DerPlistValue::Integer(-42)),
            (
                "a-string".to_owned(),
                DerPlistValue::String("value".to_owned()),
            ),
        ]);
        let first = encode_der_entitlements(&value);
        let decoded = decode_der_entitlements(&first).expect("round-trips");
        // The decoder returns the keys in the canonical (sorted) order.
        let mut sorted = value.clone();
        if let DerPlistValue::Dictionary(entries) = &mut sorted {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
        }
        assert_eq!(decoded, sorted, "the value tree round-trips");
        // The same tree with the keys inserted in a different order encodes
        // to identical bytes (sorted keys).
        let reordered = match decoded {
            DerPlistValue::Dictionary(entries) => {
                let mut reversed = entries.clone();
                reversed.reverse();
                DerPlistValue::Dictionary(reversed)
            }
            other => other,
        };
        assert_eq!(
            encode_der_entitlements(&reordered),
            first,
            "key order never changes the bytes"
        );
    }
}
