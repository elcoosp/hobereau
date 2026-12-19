//! HM-118 A2 limits tests for the BSP base-protocol framing.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_bsp::rpc::read_message` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use std::io::Cursor;

use hbr_bsp::rpc::read_message;

#[test]
fn oversized_content_length_refuses_before_allocation() {
    let body = br#"{"jsonrpc":"2.0","id":1}"#;
    let mut wire = format!("Content-Length: {}\r\n\r\n", 64 * 1024 * 1024).into_bytes();
    wire.extend_from_slice(body);
    let mut reader = Cursor::new(wire);
    let error = read_message(&mut reader).expect_err("the frame crosses the 16 MiB parse limit");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}

#[test]
fn missing_content_length_refuses_typed() {
    let mut reader = Cursor::new(b"Content-Type: x\r\n\r\n{}".to_vec());
    let error = read_message(&mut reader).expect_err("no length header");
    assert!(error.to_string().contains("Content-Length"));
}

#[test]
fn inside_the_cap_decodes_the_message() {
    let body = br#"{"jsonrpc":"2.0","id":1,"method":"build/initialize"}"#;
    let mut wire = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    wire.extend_from_slice(body);
    let mut reader = Cursor::new(wire);
    let message = read_message(&mut reader)
        .expect("the frame sits inside the cap")
        .expect("a message arrives");
    assert_eq!(message.kind(), "request");
}
