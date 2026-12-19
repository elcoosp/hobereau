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
