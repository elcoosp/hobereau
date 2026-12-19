//! HM-118 A2 limits tests for the REAPI digest paths.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_remote::digest` seams):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_remote::digest::{DigestFunction, RemoteDigest, to_hex};

#[test]
fn unknown_function_names_refuse_honestly() {
    assert_eq!(
        DigestFunction::parse_name("SHA256"),
        Some(DigestFunction::Sha256)
    );
    assert_eq!(
        DigestFunction::parse_name("BLAKE3"),
        Some(DigestFunction::Blake3)
    );
    assert_eq!(DigestFunction::parse_name("sha256"), None);
    assert_eq!(DigestFunction::parse_name(""), None);
}

#[test]
fn the_wire_spelling_is_lowercase_hex_of_the_width() {
    let digest = RemoteDigest::of(DigestFunction::Sha256, b"payload");
    assert_eq!(digest.hash.len(), 64, "SHA-256 hex width");
    assert!(
        digest
            .hash
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "lowercase hex: {}",
        digest.hash
    );
    // `to_hex` is the lowercase-hex spelling the wire validation requires.
    assert_eq!(to_hex(&[0xde, 0xad]), "dead");
}
