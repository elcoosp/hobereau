//! HM-118 A2 limits tests for the lint reporter JSON reader.
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_plugin::parse_swiftlint_report;

#[test]
fn oversized_lint_report_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut bytes = vec![b' '; 16 * 1024 * 1024 + 1];
    bytes.extend_from_slice(b"[]");
    let error = parse_swiftlint_report(&bytes).expect_err("the input crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2215");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}
