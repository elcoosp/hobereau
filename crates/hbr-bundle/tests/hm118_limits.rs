//! HM-118 A2 limits tests for the Info.plist XML reader.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_bundle::parse_info_plist_xml` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_bundle::parse_info_plist_xml;

fn nested_dicts(depth: usize) -> Vec<u8> {
    // The reader nests through dict values (arrays carry only
    // string/integer items), so the recursion path is dict -> value ->
    // dict.
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\">\n<dict><key>k</key>",
    );
    for _ in 0..depth {
        out.push_str("<dict><key>k</key>");
    }
    // The innermost key carries a real value, so the shape (not the
    // depth) is what the shallow document exercises.
    out.push_str("<string>leaf</string>");
    for _ in 0..depth {
        out.push_str("</dict>");
    }
    out.push_str("</dict>\n</plist>\n");
    out.into_bytes()
}

#[test]
fn nesting_over_the_limit_refuses_typed() {
    // 600 nested arrays: past the 512-level recursion cap.
    let data = nested_dicts(600);
    let error = parse_info_plist_xml(&data).expect_err("the nesting crosses the cap");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn modest_nesting_parses_normally() {
    let data = nested_dicts(100);
    parse_info_plist_xml(&data).expect("100 levels sit inside the cap");
}

#[test]
fn an_oversized_info_plist_refuses_before_scanning() {
    let huge = vec![b' '; 16 * 1024 * 1024 + 1];
    let error = parse_info_plist_xml(&huge).expect_err("the plist crosses the size limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the parse limit: {rendered}"
    );
}
