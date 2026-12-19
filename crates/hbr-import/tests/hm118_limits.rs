//! HM-118 A2 limits tests for the YAML-ish project reader.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_import::yamlish::parse` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_import::yamlish::parse;

#[test]
fn oversized_document_refuses_typed() {
    let mut text = String::from("name: App\n");
    text.push_str(&"# pad\n".repeat(4 * 1024 * 1024 / 6 + 8));
    let refusal = parse(&text).expect_err("the document crosses the 4 MiB parse limit");
    assert_eq!(refusal.construct, "the oversized document");
    assert!(refusal.detail.contains("parse limit"));
}

#[test]
fn a_small_document_parses_normally() {
    let yamlish = parse("name: App\ntargets:\n  App:\n    type: application\n")
        .expect("the document sits inside the limit");
    assert!(yamlish.as_map().is_some(), "the document root is a mapping");
}
