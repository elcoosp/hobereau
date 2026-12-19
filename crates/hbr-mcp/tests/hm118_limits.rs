//! HM-118 A2 limits tests for the MCP line framing.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_mcp::rpc::read_message` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use std::io::{BufReader, Cursor};

use hbr_mcp::rpc::read_message;

#[test]
fn oversized_line_refuses_before_it_grows_past_the_cap() {
    let mut wire = Vec::new();
    wire.extend(std::iter::repeat_n(b'x', 4 * 1024 * 1024 + 16));
    wire.push(b'\n');
    let mut reader = BufReader::new(Cursor::new(wire));
    let error = read_message(&mut reader).expect_err("the line crosses the 4 MiB parse limit");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}

#[test]
fn a_wellformed_line_decodes() {
    let mut wire = Vec::new();
    wire.extend_from_slice(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
    wire.push(b'\n');
    let mut reader = BufReader::new(Cursor::new(wire));
    let parsed = read_message(&mut reader)
        .expect("the transport read succeeds")
        .expect("a message arrives");
    parsed.expect("the message is valid JSON");
}
