//! HM-118 A2 limits tests for the `.xcresult` summary reader.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_test::parse_xcresult_summary` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_test::parse_xcresult_summary;

#[test]
fn an_oversized_summary_refuses_before_json_parsing() {
    let huge = " ".repeat(16 * 1024 * 1024 + 1);
    let error = parse_xcresult_summary(&huge).expect_err("the summary crosses the size limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the parse limit: {rendered}"
    );
}
