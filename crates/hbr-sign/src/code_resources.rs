//! The `Contents/_CodeSignature/CodeResources` manifest
//! (docs/HM-13-SIGN.md §3.4): the resource-side half of the signature.
//! The legacy `files` dict carries SHA-1 digests (what real `codesign`
//! writes there and verifier tools expect), the authoritative `files2`
//! dict carries SHA-256 plus the `Info.plist` entry. The XML is rendered
//! canonically — sorted keys at every nesting level, RFC 4648 base64, a
//! trailing newline — so identical trees render identically (A1).

use std::collections::BTreeMap;

use crate::error::{SignError, SignResult};

/// One hashed resource of the bundle, keyed by its `Contents`-relative
/// path (`Resources/carrot.txt`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceEntry {
    /// The `Contents`-relative resource path, `/`-separated.
    pub rel: String,
    /// The SHA-1 digest of the file bytes (legacy `files` dict).
    pub sha1: [u8; 20],
    /// The SHA-256 digest of the file bytes (`files2` dict).
    pub sha256: [u8; 32],
}

/// The XML escaping subset a `CodeResources` value needs (`&`, `<`, `>`).
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Encodes `bytes` in RFC 4648 base64 with padding (the plist `<data>`
/// payload encoding). Hand-rolled so the crate adds no dependency for a
/// single fixed encoding.
///
/// # Panics
///
/// Never: every alphabet index is masked to six bits and the alphabet is
/// exactly 64 characters.
#[must_use]
pub fn base64_standard(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first_byte = u32::from(chunk[0]);
        let middle_byte = chunk.get(1).map_or(0, |byte| u32::from(*byte));
        let last_byte = chunk.get(2).map_or(0, |byte| u32::from(*byte));
        let group = (first_byte << 16) | (middle_byte << 8) | last_byte;
        out.push(ALPHABET[(group >> 18) as usize & 0x3F] as char);
        out.push(ALPHABET[(group >> 12) as usize & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(group >> 6) as usize & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[group as usize & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

/// The SHA-1 digest of `bytes` (the legacy `files` dict hash). SHA-1 is
/// required by the Apple format exactly there; the implementation is the
/// FIPS 180-4 compression function, pinned by test vectors below.
///
/// # Panics
///
/// Never: the only `expect` guards a 4-byte word whose existence the
/// preceding 64-byte chunk already proved.
#[must_use]
pub fn sha1(bytes: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut padded = bytes.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks(64) {
        let mut words = [0_u32; 80];
        for (index, word) in block.chunks(4).enumerate() {
            words[index] = u32::from_be_bytes(word.try_into().expect("4-byte word"));
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let mut roll = state;
        for (index, word) in words.iter().enumerate() {
            let (mixer, constant) = match index {
                0..=19 => ((roll[1] & roll[2]) | ((!roll[1]) & roll[3]), 0x5A82_7999),
                20..=39 => (roll[1] ^ roll[2] ^ roll[3], 0x6ED9_EBA1),
                40..=59 => (
                    (roll[1] & roll[2]) | (roll[1] & roll[3]) | (roll[2] & roll[3]),
                    0x8F1B_BCDC,
                ),
                _ => (roll[1] ^ roll[2] ^ roll[3], 0xCA62_C1D6),
            };
            let rotated = roll[0]
                .rotate_left(5)
                .wrapping_add(mixer)
                .wrapping_add(roll[4])
                .wrapping_add(constant)
                .wrapping_add(*word);
            roll[4] = roll[3];
            roll[3] = roll[2];
            roll[2] = roll[1].rotate_left(30);
            roll[1] = roll[0];
            roll[0] = rotated;
        }
        for (lane, rotated) in state.iter_mut().zip(roll) {
            *lane = lane.wrapping_add(rotated);
        }
    }
    let mut digest = [0_u8; 20];
    for (index, lane) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&lane.to_be_bytes());
    }
    digest
}

/// Renders the canonical `CodeResources` XML for `entries` (already
/// excluding `Info.plist`, the executable and `_CodeSignature` itself)
/// plus the `Info.plist` SHA-256 special entry of `files2`.
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] when an entry path is not
/// `Contents`-relative or escapes its dict (a path-coding defect; the
/// walk that produces entries cannot produce one).
pub fn render(entries: &[ResourceEntry], info_plist_sha256: [u8; 32]) -> SignResult<String> {
    let files = nest(entries.iter().map(|entry| {
        (
            entry.rel.as_str(),
            DictValue::Data(base64_standard(&entry.sha1)),
        )
    }))
    .map_err(|error| SignError::InputsUnreadable {
        path: error,
        detail: "resource path is not Contents-relative".to_owned(),
    })?;
    let mut files2_entries: Vec<(&str, DictValue)> = Vec::with_capacity(entries.len() + 1);
    files2_entries.push((
        "Info.plist",
        DictValue::Data(base64_standard(&info_plist_sha256)),
    ));
    for entry in entries {
        files2_entries.push((
            entry.rel.as_str(),
            DictValue::Data(base64_standard(&entry.sha256)),
        ));
    }
    let files2 = nest(files2_entries.into_iter()).map_err(|error| SignError::InputsUnreadable {
        path: error,
        detail: "resource path is not Contents-relative".to_owned(),
    })?;

    let mut out = String::with_capacity(1024 + entries.len() * 128);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ");
    out.push_str("\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    out.push_str("<plist version=\"1.0\">\n");
    let mut top = BTreeMap::new();
    top.insert("files", DictValue::Dict(files));
    top.insert("files2", DictValue::Dict(files2));
    write_dict(&mut out, &top, 1);
    out.push_str("</plist>\n");
    Ok(out)
}

/// One node of the nested resource dict: either a base64 digest payload
/// or a nested directory dict.
enum DictValue {
    /// A `<data>` digest payload.
    Data(String),
    /// A nested directory `<dict>`.
    Dict(BTreeMap<String, DictValue>),
}

/// Nests flat `Contents`-relative paths (`Resources/docs/readme.md`)
/// into the directory-tree dict shape real `codesign` writes
/// (`Resources` → `docs` → `readme.md`).
fn nest<'a, I>(entries: I) -> Result<BTreeMap<String, DictValue>, String>
where
    I: Iterator<Item = (&'a str, DictValue)>,
{
    let mut root = BTreeMap::new();
    for (rel, value) in entries {
        let mut parts: Vec<&str> = rel.split('/').collect();
        let leaf = parts.pop().ok_or_else(|| rel.to_owned())?;
        if parts.iter().any(|part| part.is_empty()) || leaf.is_empty() {
            return Err(rel.to_owned());
        }
        let mut cursor = &mut root;
        for part in parts {
            let entry = cursor
                .entry(part.to_owned())
                .or_insert_with(|| DictValue::Dict(BTreeMap::new()));
            match entry {
                DictValue::Dict(nested) => cursor = nested,
                DictValue::Data(_) => return Err(rel.to_owned()),
            }
        }
        cursor.insert(leaf.to_owned(), value);
    }
    Ok(root)
}

/// Writes one dict node at `depth` with sorted keys (`BTreeMap` order).
fn write_dict<K: std::fmt::Display>(out: &mut String, dict: &BTreeMap<K, DictValue>, depth: u32) {
    let indent = "    ".repeat(depth as usize);
    out.push_str(&indent);
    out.push_str("<dict>\n");
    for (key, value) in dict {
        out.push_str(&indent);
        out.push_str("    <key>");
        out.push_str(&escape(&key.to_string()));
        out.push_str("</key>\n");
        match value {
            DictValue::Data(payload) => {
                out.push_str(&indent);
                out.push_str("    <data>");
                out.push_str(payload);
                out.push_str("</data>\n");
            }
            DictValue::Dict(nested) => write_dict(out, nested, depth + 1),
        }
    }
    out.push_str(&indent);
    out.push_str("</dict>\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_standard(b""), "");
        assert_eq!(base64_standard(b"f"), "Zg==");
        assert_eq!(base64_standard(b"fo"), "Zm8=");
        assert_eq!(base64_standard(b"foo"), "Zm9v");
        assert_eq!(base64_standard(b"foob"), "Zm9vYg==");
        assert_eq!(base64_standard(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_standard(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn sha1_matches_fips_vectors() {
        let as_hex = |digest: [u8; 20]| -> String {
            use std::fmt::Write as _;
            let mut out = String::with_capacity(digest.len() * 2);
            for byte in digest {
                let _ = write!(out, "{byte:02x}");
            }
            out
        };
        assert_eq!(
            as_hex(sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            as_hex(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            as_hex(sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn render_nests_directories_and_sorts_keys() {
        let entries = vec![
            ResourceEntry {
                rel: "Resources/carrot.txt".to_owned(),
                sha1: [0xAA; 20],
                sha256: [0xBB; 32],
            },
            ResourceEntry {
                rel: "Resources/docs/readme.md".to_owned(),
                sha1: [0xCC; 20],
                sha256: [0xDD; 32],
            },
        ];
        let xml = render(&entries, [0x11; 32]).expect("renders");
        // Top-level keys sorted: legacy `files` before the authoritative
        // `files2`; inside `files2` the Info.plist entry sorts first.
        let legacy_at = xml.find("<key>files</key>").expect("files key");
        let authoritative_at = xml.find("<key>files2</key>").expect("files2 key");
        assert!(
            legacy_at < authoritative_at,
            "top-level keys are sorted: {xml}"
        );
        let authoritative_body = &xml[authoritative_at..];
        let info = authoritative_body
            .find("<key>Info.plist</key>")
            .expect("Info.plist key");
        let resources = authoritative_body
            .find("<key>Resources</key>")
            .expect("Resources key");
        assert!(info < resources, "files2 keys are sorted: {xml}");
        let legacy_body = &xml[legacy_at..authoritative_at];
        let docs = legacy_body.find("<key>docs</key>").expect("docs key");
        let carrot = legacy_body
            .find("<key>carrot.txt</key>")
            .expect("carrot key");
        assert!(carrot < docs, "nested keys are sorted: {xml}");
        assert!(xml.ends_with("</plist>\n"));
        let carrot_sha1_payload = base64_standard(&[0xAA; 20]);
        assert!(
            xml.contains(&carrot_sha1_payload),
            "the legacy dict carries the base64 SHA-1"
        );
        let info_payload = base64_standard(&[0x11; 32]);
        assert!(
            xml.contains(&info_payload),
            "files2 carries the Info.plist SHA-256"
        );
    }

    #[test]
    fn render_escapes_xml_significant_characters() {
        let entries = vec![ResourceEntry {
            rel: "Resources/a&b<c>.txt".to_owned(),
            sha1: [0; 20],
            sha256: [0; 32],
        }];
        let xml = render(&entries, [0; 32]).expect("renders");
        assert!(xml.contains("a&amp;b&lt;c&gt;.txt"));
        assert!(!xml.contains("a&b<c>"));
    }
}
