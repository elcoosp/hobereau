//! HM-118 A2 limits tests for the resource parsers (binary plists and
//! string catalogs).
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_resources::parse_xml_plist` / `parse_binary_plist` /
//! `compile_catalog` seams):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_resources::{CatalogCompileOptions, compile_catalog, parse_binary_plist, parse_xml_plist};

#[test]
fn binary_plist_garbage_refuses_typed() {
    // The magic is right, the object table is nonsense.
    let mut data = b"bplist00".to_vec();
    data.extend_from_slice(&[0_u8; 40]);
    let error = parse_binary_plist(&data, std::path::Path::new("fuzz.plist"))
        .expect_err("the object table does not parse");
    let rendered = error.to_string();
    assert!(!rendered.is_empty(), "typed refusal: {rendered}");
}

#[test]
fn xml_plist_deep_nesting_refuses_typed() {
    let mut text = String::from("<plist version=\"1.0\">");
    for _ in 0..600 {
        text.push_str("<dict><key>k</key>");
    }
    for _ in 0..600 {
        text.push_str("</dict>");
    }
    text.push_str("</plist>");
    let error = parse_xml_plist(&text, std::path::Path::new("fuzz.plist"))
        .expect_err("the nesting crosses the 512-level cap");
    let rendered = error.to_string();
    assert!(
        rendered.contains("depth") || rendered.contains("nest"),
        "the refusal names the depth cap: {rendered}"
    );
}

#[test]
fn catalog_malformed_json_refuses_typed() {
    let options = CatalogCompileOptions::default();
    let error = compile_catalog(
        "{ not json",
        std::path::Path::new("Localizable.xcstrings"),
        &options,
    )
    .expect_err("malformed catalog JSON refuses");
    let rendered = error.to_string();
    assert!(
        rendered.contains("catalog") || rendered.contains("JSON"),
        "the refusal is the typed catalog refusal: {rendered}"
    );
}

/// Builds a minimal `bplist00` container whose single object at offset 8
/// is `object`, with a one-byte offset table pointing at it.
fn binary_plist_with_object(object: &[u8]) -> Vec<u8> {
    let mut out = b"bplist00".to_vec();
    let object_offset = u64::from(u8::try_from(out.len()).expect("small"));
    out.extend_from_slice(object);
    let offset_table_offset = u64::from(u8::try_from(out.len()).expect("small"));
    out.push(u8::try_from(object_offset).expect("small"));
    let mut trailer = [0_u8; 32];
    trailer[6] = 1; // offset size
    trailer[7] = 1; // ref size
    trailer[8..16].copy_from_slice(&1_u64.to_be_bytes()); // one object
    trailer[16..24].copy_from_slice(&0_u64.to_be_bytes()); // top = 0
    trailer[24..32].copy_from_slice(&offset_table_offset.to_be_bytes());
    out.extend_from_slice(&trailer);
    out
}

#[test]
fn xml_plist_over_the_size_limit_refuses_typed() {
    let huge = "x".repeat(16 * 1024 * 1024 + 1);
    let error = parse_xml_plist(&huge, std::path::Path::new("huge.plist"))
        .expect_err("a plist over the size limit refuses before scanning");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the parse limit: {rendered}"
    );
}

#[test]
fn binary_plist_over_the_size_limit_refuses_typed() {
    let mut huge = b"bplist00".to_vec();
    huge.resize(16 * 1024 * 1024 + 1, 0);
    let error = parse_binary_plist(&huge, std::path::Path::new("huge.plist"))
        .expect_err("a binary plist over the size limit refuses before scanning");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the parse limit: {rendered}"
    );
}

#[test]
fn catalog_over_the_size_limit_refuses_typed() {
    let options = CatalogCompileOptions::default();
    let huge = " ".repeat(16 * 1024 * 1024 + 1);
    let error = compile_catalog(
        &huge,
        std::path::Path::new("Localizable.xcstrings"),
        &options,
    )
    .expect_err("a catalog over the size limit refuses before JSON parsing");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the parse limit: {rendered}"
    );
}

#[test]
fn binary_plist_huge_array_length_refuses_without_allocating() {
    // Marker 0xAF (array, length in the following integer object) with
    // an 8-byte integer of 0x0000000100000000 (4 GiB entries).
    let mut object = vec![0xAF_u8, 0x13];
    object.extend_from_slice(&0x0000_0001_0000_0000_u64.to_be_bytes());
    let bytes = binary_plist_with_object(&object);
    let error = parse_binary_plist(&bytes, std::path::Path::new("huge-array.plist"))
        .expect_err("the declared length does not fit the container");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit") || rendered.contains("length"),
        "the refusal names the length: {rendered}"
    );
}

#[test]
fn binary_plist_overflowing_data_length_refuses() {
    // Marker 0x5F (ASCII string, length in the following integer object)
    // with an 8-byte integer of u64::MAX: the payload extent overflows.
    let mut object = vec![0x5F_u8, 0x13];
    object.extend_from_slice(&u64::MAX.to_be_bytes());
    let bytes = binary_plist_with_object(&object);
    let error = parse_binary_plist(&bytes, std::path::Path::new("overflow.plist"))
        .expect_err("the overflowing data extent refuses typed");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit") || rendered.contains("length"),
        "the refusal names the length: {rendered}"
    );
}
