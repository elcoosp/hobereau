//! The binary plist reader sizes the offset table from a hostile trailer:
//! a count or offset whose arithmetic overflows `usize` must be a typed
//! parse error, never a wrap-around or a panic. Regression for the
//! `plists` fuzz target's crash input.

/// The fuzz target's crash input verbatim (44 bytes, `bplist00` magic).
const CRASH_INPUT: [u8; 44] = [
    0x62, 0x70, 0x6c, 0x69, 0x73, 0x74, 0x30, 0x30, 0x00, 0x86, 0x3c, 0x86, 0x86, 0x86, 0x86, 0xc4,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x06, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0x20,
    0xd7, 0xad, 0x20, 0xd7, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0xad, 0xfe, 0xfe,
];

#[test]
fn an_overflowing_trailer_is_a_parse_error() {
    assert!(
        CRASH_INPUT.starts_with(b"bplist00"),
        "the fixture is a binary plist"
    );
    let parsed =
        hbr_resources::parse_binary_plist(&CRASH_INPUT, std::path::Path::new("crash.plist"));
    assert!(
        parsed.is_err(),
        "a malformed trailer is refused with a typed error, not a panic: {parsed:?}"
    );
}
