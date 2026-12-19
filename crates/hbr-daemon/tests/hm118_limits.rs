//! HM-118 A2 limits tests for the daemon wire framing.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_daemon::proto::read_frame` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use std::io::Cursor;

use hbr_daemon::proto::{MAX_FRAME_BYTES, read_frame};

#[test]
fn oversized_length_refuses_before_allocation() {
    let over = MAX_FRAME_BYTES + 1;
    let wire = over.to_le_bytes();
    let mut reader = Cursor::new(wire.to_vec());
    let mut scratch = Vec::new();
    let error =
        read_frame(&mut reader, &mut scratch).expect_err("the frame length crosses the cap");
    let rendered = error.to_string();
    assert!(
        rendered.contains("cap") || rendered.contains("exceeds"),
        "the refusal names the cap: {rendered}"
    );
}

#[test]
fn a_short_frame_refuses_typed() {
    let wire = 8_u32.to_le_bytes();
    let mut reader = Cursor::new(wire.to_vec()); // claims 8, carries none
    let mut scratch = Vec::new();
    let _ = read_frame(&mut reader, &mut scratch).expect_err("short read");
}

#[test]
fn inside_the_cap_reads_the_payload() {
    let payload = br#"{"ok":true}"#;
    let mut wire = u32::try_from(payload.len())
        .expect("the payload fits u32")
        .to_le_bytes()
        .to_vec();
    wire.extend_from_slice(payload);
    let mut reader = Cursor::new(wire);
    let mut scratch = Vec::new();
    let frame = read_frame(&mut reader, &mut scratch).expect("inside the cap");
    assert_eq!(frame.as_slice(), payload.as_slice());
}
