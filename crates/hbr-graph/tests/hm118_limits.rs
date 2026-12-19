//! HM-118 A2 limits tests for the GCC depfile parser.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_graph::DepfileParser::parse` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_graph::{DepfileParser, DiscoveryConfig};

#[test]
fn oversized_depfile_refuses_typed() {
    let config = DiscoveryConfig::new(".");
    let parser = DepfileParser::new(config);
    let mut text = String::from("out: in.o\n");
    text.push_str(&"x".repeat(8 * 1024 * 1024));
    let error = parser
        .parse(&text)
        .expect_err("the depfile crosses the 8 MiB parse limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the limit: {rendered}"
    );
}

#[test]
fn inside_the_cap_parses_normally() {
    let config = DiscoveryConfig::new(".");
    let parser = DepfileParser::new(config);
    let depfile = parser
        .parse("build/App.o: Sources/App.swift\n")
        .expect("the depfile sits inside the limit");
    assert!(
        !depfile.inputs().is_empty(),
        "the discovered inputs are returned"
    );
}
