//! The plist reader walks its input by byte cursor: a multi-byte
//! whitespace character (U+00A0 full-width no-break space, two bytes)
//! must advance the cursor by its UTF-8 width, not by one byte. Found by
//! the `plists` fuzz target on the two-byte input `[0xC2, 0xA0]`.

#[test]
fn a_multibyte_whitespace_does_not_split_a_char_boundary() {
    let data: &[u8] = &[0xC2, 0xA0];
    let parsed = hbr_bundle::parse_info_plist_xml(data);
    assert!(
        parsed.is_err(),
        "a whitespace-only document is not a plist, and the reader must say so without panicking"
    );
}

#[test]
fn a_multibyte_whitespace_before_the_prolog_is_skipped_whole() {
    let data = "\u{a0}<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
                <key>CFBundleName</key><string>Bench</string></dict></plist>";
    let parsed = hbr_bundle::parse_info_plist_xml(data.as_bytes())
        .expect("the prolog skips the multi-byte whitespace");
    assert!(
        matches!(
            parsed.get("CFBundleName"),
            Some(hbr_bundle::PlistEntry::String(value)) if value == "Bench"
        ),
        "the key after the multi-byte whitespace parses: {parsed:?}"
    );
}
