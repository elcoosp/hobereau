//! HM-118 A2 limits tests for the module-scan JSON reader.
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_compile::parse_scan_dependencies;

#[test]
fn oversized_scan_json_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut text = " ".repeat(16 * 1024 * 1024 + 1);
    text.push_str(r#"{"modules":[]}"#);
    let error = parse_scan_dependencies(&text).expect_err("the input crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0604");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}
