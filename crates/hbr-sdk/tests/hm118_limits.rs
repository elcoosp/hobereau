//! HM-118 A2 limits tests for the XIP payload readers (HM-123 bounded
//! readers: pbzx chunk framing and cpio entry framing).
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_sdk::pbzx::decode` and `hbr_sdk::CpioReader::next_entry` seams):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_sdk::{CpioReader, pbzx};

#[test]
fn an_absurd_pbzx_chunk_header_refuses_at_the_ceiling() {
    let mut stream = b"pbzx".to_vec();
    stream.extend_from_slice(&[0, 0, 0, 0]);
    stream.extend_from_slice(&(512u64 * 1024 * 1024).to_be_bytes());
    stream.extend_from_slice(&1u64.to_be_bytes());
    let mut out = Vec::new();
    let error = pbzx::decode(&mut stream.as_slice(), &mut out)
        .expect_err("the absurd chunk header crosses the ceiling");
    assert!(
        error.to_string().contains("sanity ceiling"),
        "the refusal names the ceiling: {error}"
    );
}

// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
//
// Minimized from the second fuzz soak: a newc header whose multi-byte
// UTF-8 bytes straddle an 8-byte header-field boundary panicked when the
// reader sliced the whole header as a `str` by byte offsets.
#[test]
fn a_non_ascii_header_field_does_not_split_a_char_boundary() {
    let crash = [
        0x30, 0x37, 0x30, 0x37, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30,
        0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30,
        0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30,
        0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30,
        0x37, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0xd0, 0x9a, 0x30, 0x30, 0x30, 0x30,
        0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30,
        0x30, 0x37, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x62, 0x30, 0x30, 0x30,
        0x30, 0x30, 0x30, 0x30, 0x30, 0x54, 0x52, 0x41, 0x49, 0x21, 0x45, 0x4c, 0x52, 0x21, 0x21,
        0x00, 0x00, 0x00, 0x00,
    ];
    let mut reader = CpioReader::new(std::io::Cursor::new(crash));
    let error = reader
        .next_entry()
        .expect_err("the non-ASCII header field refuses typed");
    assert!(matches!(error, hbr_sdk::SdkError::CpioMalformed { .. }));
}

#[test]
fn an_oversized_cpio_entry_name_refuses_at_the_limit() {
    let mut header = b"070701".to_vec();
    for index in 0..13u32 {
        let value = if index == 11 { 128 * 1024 } else { 0 };
        header.extend_from_slice(format!("{value:08x}").as_bytes());
    }
    let mut reader = CpioReader::new(std::io::Cursor::new(header));
    let error = reader
        .next_entry()
        .expect_err("the entry name crosses the framing limit");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the parse limit: {error}"
    );
}
