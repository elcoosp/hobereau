//! HM-118 A2 limits tests for the exportOptions.plist reader.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_dist::export_options::parse_export_options` seam — the depth
//! limit arrives through the `hbr_resources` plist reader):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_dist::export_options::parse_export_options;

fn nested_options(depth: usize) -> Vec<u8> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\">\n<dict><key>method</key><string>debugging</string>",
    );
    out.push_str("<key>deep</key>");
    for _ in 0..depth {
        out.push_str("<array>");
    }
    for _ in 0..depth {
        out.push_str("</array>");
    }
    out.push_str("</dict>\n</plist>\n");
    out.into_bytes()
}

#[test]
fn deep_nesting_refuses_through_the_delegated_limit() {
    // `method` is a scalar; a dict in its value slot crosses the plist
    // depth limit that lives in the hbr-resources reader this one
    // delegates to, and the typed refusal carries the limit through.
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\">\n<dict><key>method</key>",
    );
    for _ in 0..600 {
        out.push_str("<dict><key>k</key>");
    }
    out.push_str("<string>leaf</string>");
    for _ in 0..600 {
        out.push_str("</dict>");
    }
    out.push_str("</dict>\n</plist>\n");
    let error = parse_export_options(&out.into_bytes())
        .expect_err("the nesting crosses the 512-level parse limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn modest_nesting_parses_normally() {
    let data = nested_options(100);
    let (options, warnings) = parse_export_options(&data).expect("100 levels sit inside the cap");
    assert!(options.method.is_some(), "the known keys still parse");
    assert_eq!(warnings, vec!["deep".to_owned()], "the unknown key warns");
}

#[test]
fn malformed_utf8_refuses_typed() {
    let error = parse_export_options(&[0x80, 0x81]).expect_err("non-UTF-8 exportOptions refuses");
    assert!(error.to_string().contains("UTF-8"));
}
