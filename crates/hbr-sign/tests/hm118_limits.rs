//! HM-118 A2 limits tests for the code-signature superblob parser.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_sign::blob::SuperBlob::parse` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_sign::blob::{CSMAGIC_EMBEDDED_SIGNATURE, SuperBlob};

#[test]
fn wrong_magic_refuses_typed() {
    let error = SuperBlob::parse(&[0_u8; 16]).expect_err("zeroed bytes are not a superblob");
    assert!(error.to_string().contains("magic"));
}

#[test]
fn truncated_body_refuses_typed() {
    let mut wire = CSMAGIC_EMBEDDED_SIGNATURE.to_be_bytes().to_vec();
    wire.extend_from_slice(&64_u32.to_be_bytes()); // claims 64 bytes
    wire.extend_from_slice(&1_u32.to_be_bytes()); // one slot...
    // ...and ends here: the slot index is truncated.
    let error = SuperBlob::parse(&wire).expect_err("the index is truncated");
    let rendered = error.to_string();
    assert!(
        rendered.contains("does not cover"),
        "the refusal names the length coverage: {rendered}"
    );
}

#[test]
fn an_empty_superblob_parses() {
    let mut wire = CSMAGIC_EMBEDDED_SIGNATURE.to_be_bytes().to_vec();
    wire.extend_from_slice(&12_u32.to_be_bytes()); // length covers the header
    wire.extend_from_slice(&0_u32.to_be_bytes()); // zero slots
    let superblob = SuperBlob::parse(&wire).expect("the empty superblob is well-formed");
    assert!(superblob.slot(0).is_none());
}
