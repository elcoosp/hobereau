//! The `Contents/_CodeSignature/CodeResources` manifest
//! (docs/HM-13-SIGN.md §3.4): the resource-side half of the signature.
//! The legacy `files` dict carries SHA-1 digests (what real `codesign`
//! writes there and verifier tools expect); the authoritative `files2`
//! dict carries the raw SHA-256 `hash2` of each resource and the
//! `cdhash`/`requirement` pair of each nested code component; the
//! `rules`/`rules2` dictionaries are the exact rule sets real `codesign`
//! emits (HM-82 A2). The XML is rendered canonically — sorted keys at
//! every level (the flat path keys codesign uses), RFC 4648 base64, a
//! trailing newline — so identical trees render identically (A1).

use std::collections::BTreeMap;

use crate::error::SignResult;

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

/// One nested code component (a bundle or a bare dylib) inside the
/// bundle root: its root-relative path and the 20-byte `CDHash` of its
/// sealed `CodeDirectory`, which is what real `codesign` writes into the
/// `files2` dict of the parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedCode {
    /// The root-relative path of the nested component (e.g.
    /// `Frameworks/FruitKit.framework`, `Frameworks/libpeel.dylib`).
    pub rel: String,
    /// The 20-byte `CDHash`: the first 20 bytes of the SHA-256 digest of
    /// the nested component's `CodeDirectory` blob.
    pub cdhash: [u8; 20],
}

/// The `rules` dict real `codesign` emits (the legacy SHA-1 rule set).
fn rules() -> BTreeMap<String, DictValue> {
    let mut dict = BTreeMap::new();
    dict.insert("^Resources/".to_owned(), DictValue::Bool(true));
    dict.insert(
        r"^Resources/.*\.lproj/".to_owned(),
        rule(&[("optional", DictValue::Bool(true)), ("weight", real(1000))]),
    );
    dict.insert(
        r"^Resources/.*\.lproj/locversion.plist$".to_owned(),
        rule(&[("omit", DictValue::Bool(true)), ("weight", real(1100))]),
    );
    dict.insert(
        r"^Resources/Base\.lproj/".to_owned(),
        rule(&[("weight", real(1010))]),
    );
    dict.insert("^version.plist$".to_owned(), DictValue::Bool(true));
    dict
}

/// The `rules2` dict real `codesign` emits (the current rule set,
/// including the nested-code rule that classifies every component under
/// `Frameworks/`, `PlugIns/`, `XPCServices/`, … as nested code).
fn rules2() -> BTreeMap<String, DictValue> {
    let mut dict = BTreeMap::new();
    dict.insert(r".*\.dSYM($|/)".to_owned(), rule(&[("weight", real(11))]));
    dict.insert(
        r"^(.*/)?\.DS_Store$".to_owned(),
        rule(&[("omit", DictValue::Bool(true)), ("weight", real(2000))]),
    );
    dict.insert(
        "^(Frameworks|SharedFrameworks|PlugIns|Plug-ins|XPCServices|Helpers|MacOS|Library/(Automator|Spotlight|LoginItems))/".to_owned(),
        rule(&[("nested", DictValue::Bool(true)), ("weight", real(10))]),
    );
    dict.insert("^.*".to_owned(), DictValue::Bool(true));
    dict.insert(
        r"^Info\.plist$".to_owned(),
        rule(&[("omit", DictValue::Bool(true)), ("weight", real(20))]),
    );
    dict.insert(
        "^PkgInfo$".to_owned(),
        rule(&[("omit", DictValue::Bool(true)), ("weight", real(20))]),
    );
    dict.insert("^Resources/".to_owned(), rule(&[("weight", real(20))]));
    dict.insert(
        r"^Resources/.*\.lproj/".to_owned(),
        rule(&[("optional", DictValue::Bool(true)), ("weight", real(1000))]),
    );
    dict.insert(
        r"^Resources/.*\.lproj/locversion.plist$".to_owned(),
        rule(&[("omit", DictValue::Bool(true)), ("weight", real(1100))]),
    );
    dict.insert(
        r"^Resources/Base\.lproj/".to_owned(),
        rule(&[("weight", real(1010))]),
    );
    dict.insert(
        "^[^/]+$".to_owned(),
        rule(&[("nested", DictValue::Bool(true)), ("weight", real(10))]),
    );
    dict.insert(
        r"^embedded\.provisionprofile$".to_owned(),
        rule(&[("weight", real(20))]),
    );
    dict.insert(
        r"^version\.plist$".to_owned(),
        rule(&[("weight", real(20))]),
    );
    dict
}

/// A `<real>` value of the rule weights.
fn real(value: u32) -> DictValue {
    DictValue::Real(value.to_string())
}

/// Builds a rule dict from key/value pairs (sorted at render time by the
/// `BTreeMap`).
fn rule(pairs: &[(&str, DictValue)]) -> DictValue {
    DictValue::Dict(
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    )
}

/// Renders the canonical `CodeResources` XML in the real `codesign`
/// shape: the legacy `files` dict (SHA-1), the authoritative `files2`
/// dict (SHA-256 `hash2` dicts for resources, `cdhash` + `requirement`
/// dicts for nested code), and the `rules`/`rules2` rule sets.
///
/// # Errors
///
/// [`crate::SignError::InputsUnreadable`] when an entry path escapes its dict
/// (a path-coding defect; the walks that produce entries cannot).
pub fn render(entries: &[ResourceEntry], nested: &[NestedCode]) -> SignResult<String> {
    let mut files: BTreeMap<String, DictValue> = BTreeMap::new();
    for entry in entries {
        files.insert(
            entry.rel.clone(),
            DictValue::Data(base64_standard(&entry.sha1)),
        );
    }
    let mut files2: BTreeMap<String, DictValue> = BTreeMap::new();
    for entry in entries {
        let mut dict = BTreeMap::new();
        dict.insert(
            "hash2".to_owned(),
            DictValue::Data(base64_standard(&entry.sha256)),
        );
        files2.insert(entry.rel.clone(), DictValue::Dict(dict));
    }
    for code in nested {
        let mut dict = BTreeMap::new();
        dict.insert(
            "cdhash".to_owned(),
            DictValue::Data(base64_standard(&code.cdhash)),
        );
        dict.insert(
            "requirement".to_owned(),
            DictValue::String(format!("cdhash H\"{}\"", crate::hex(&code.cdhash))),
        );
        files2.insert(code.rel.clone(), DictValue::Dict(dict));
    }

    let mut out = String::with_capacity(4096 + entries.len() * 256);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ");
    out.push_str("\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    out.push_str("<plist version=\"1.0\">\n");
    let mut top = BTreeMap::new();
    top.insert("files", DictValue::Dict(files));
    top.insert("files2", DictValue::Dict(files2));
    top.insert("rules", DictValue::Dict(rules()));
    top.insert("rules2", DictValue::Dict(rules2()));
    write_dict(&mut out, &top, 1);
    out.push_str("</plist>\n");
    Ok(out)
}

/// One node of the nested resource dict: a base64 digest payload, a
/// string, a boolean/real rule value, or a nested directory dict.
#[derive(Clone)]
enum DictValue {
    /// A `<data>` payload (already base64-encoded).
    Data(String),
    /// A `<string>` payload.
    String(String),
    /// A `<true/>` / `<false/>` value.
    Bool(bool),
    /// A `<real>` value (the exact decimal text codesign emits).
    Real(String),
    /// A nested directory `<dict>`.
    Dict(BTreeMap<String, DictValue>),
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
            DictValue::String(text) => {
                out.push_str(&indent);
                out.push_str("    <string>");
                out.push_str(&escape(text));
                out.push_str("</string>\n");
            }
            DictValue::Bool(value) => {
                out.push_str(&indent);
                out.push_str(if *value {
                    "    <true/>\n"
                } else {
                    "    <false/>\n"
                });
            }
            DictValue::Real(text) => {
                out.push_str(&indent);
                out.push_str("    <real>");
                out.push_str(text);
                out.push_str("</real>\n");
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
        let nested = vec![NestedCode {
            rel: "Frameworks/FruitKit.framework".to_owned(),
            cdhash: [0xEE; 20],
        }];
        let xml = render(&entries, &nested).expect("renders");
        let legacy_at = xml.find("<key>files</key>").expect("files key");
        let authoritative_at = xml.find("<key>files2</key>").expect("files2 key");
        let rules_at = xml.find("<key>rules</key>").expect("rules key");
        let second_rules_at = xml.find("<key>rules2</key>").expect("rules2 key");
        assert!(
            legacy_at < authoritative_at
                && authoritative_at < rules_at
                && rules_at < second_rules_at,
            "top-level keys are sorted: {xml}"
        );
        let files2_body = &xml[authoritative_at..rules_at];
        let frameworks = files2_body
            .find("<key>Frameworks/FruitKit.framework</key>")
            .expect("nested code key");
        let resources = files2_body
            .find("<key>Resources/carrot.txt</key>")
            .expect("Resources key");
        assert!(frameworks < resources, "files2 keys are sorted: {xml}");
        let legacy_body = &xml[legacy_at..authoritative_at];
        let carrot = legacy_body
            .find("<key>Resources/carrot.txt</key>")
            .expect("carrot key");
        let readme = legacy_body
            .find("<key>Resources/docs/readme.md</key>")
            .expect("docs key");
        assert!(carrot < readme, "keys are sorted: {xml}");
        assert!(xml.ends_with("</plist>\n"));
        assert!(
            xml.contains(&base64_standard(&[0xAA; 20])),
            "the legacy dict carries the base64 SHA-1"
        );
        assert!(
            xml.contains("<key>hash2</key>"),
            "files2 entries are the hash2 dict form codesign writes"
        );
        assert!(
            xml.contains(&base64_standard(&[0xBB; 32])),
            "files2 carries the raw SHA-256"
        );
        assert!(
            xml.contains(&base64_standard(&[0xEE; 20])),
            "nested code carries its cdhash"
        );
        assert!(
            xml.contains("cdhash H\"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee\""),
            "nested code carries its requirement string"
        );
        assert!(
            xml.contains("<key>^(Frameworks|SharedFrameworks|PlugIns|Plug-ins|XPCServices|Helpers|MacOS|Library/(Automator|Spotlight|LoginItems))/</key>"),
            "the rules2 nested rule rides the manifest"
        );
    }

    #[test]
    fn render_escapes_xml_significant_characters() {
        let entries = vec![ResourceEntry {
            rel: "Resources/a&b<c>.txt".to_owned(),
            sha1: [0; 20],
            sha256: [0; 32],
        }];
        let xml = render(&entries, &[]).expect("renders");
        assert!(xml.contains("a&amp;b&lt;c&gt;.txt"));
        assert!(!xml.contains("a&b<c>"));
    }
}
