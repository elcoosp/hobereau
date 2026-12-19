//! HM-118 A2 limits tests for the xcconfig line parser.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_xcconfig::parse_str` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_xcconfig::parse_str;

#[test]
fn oversized_file_refuses_with_one_typed_diagnostic() {
    // One byte over the 8 MiB parse limit.
    let oversized = format!("A = {}\n", "x".repeat(8 * 1024 * 1024));
    let parsed = parse_str(&oversized, "big.xcconfig");
    assert!(parsed.entries.is_empty(), "nothing is scanned past the cap");
    assert_eq!(parsed.diagnostics.len(), 1, "exactly one refusal");
    let rendered = parsed.diagnostics[0].to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn inside_the_cap_parses_normally() {
    let parsed = parse_str("PRODUCT_NAME = App\n", "ok.xcconfig");
    assert!(
        parsed.diagnostics.is_empty(),
        "no diagnostics: {:?}",
        parsed.diagnostics
    );
    assert_eq!(parsed.entries.len(), 1);
}
