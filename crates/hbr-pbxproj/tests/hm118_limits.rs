//! HM-118 A2 limits tests for the `OpenStep` pbxproj parser.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_pbxproj::parse` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_pbxproj::{ParseLimits, parse};

#[test]
fn depth_limit_refuses_typed() {
    let limits = ParseLimits {
        max_depth: 2,
        max_size: 64 * 1024 * 1024,
    };
    // Three nested dicts: one deeper than the configured limit.
    let text = "{ a = { b = { c = 1; }; }; }";
    let error = parse(text, "deep.pbxproj", &limits)
        .expect_err("the nested document crosses the depth limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn size_limit_refuses_before_the_scan() {
    let limits = ParseLimits {
        max_depth: 128,
        max_size: 16,
    };
    let text = "{ a = 1; b = 2; c = 3; d = 4; e = 5; }";
    let error =
        parse(text, "big.pbxproj", &limits).expect_err("the document crosses the size limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn default_limits_accept_a_wellformed_document() {
    let text = "{ a = { b = 1; }; }";
    parse(text, "ok.pbxproj", &ParseLimits::default())
        .expect("the document sits inside every limit");
}
