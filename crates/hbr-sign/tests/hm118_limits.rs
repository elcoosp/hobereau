//! HM-118 A2 limits tests for the code-signature superblob parser.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_sign::blob::SuperBlob::parse` seam):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_sign::blob::{CSMAGIC_EMBEDDED_SIGNATURE, SuperBlob};
use hbr_sign::code_directory::{CS_HASHTYPE_SHA256, CodeDirectory};
use hbr_sign::entitlements::decode_der_entitlements;
use hbr_sign::requirements::RequirementExpression;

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

/// A syntactically valid 88-byte `CodeDirectory` header whose identifier
/// offset and hash size are caller-chosen.
fn code_directory_header(ident_offset: u32, hash_size: u8) -> Vec<u8> {
    let mut bytes = vec![0_u8; 88];
    bytes[0..4].copy_from_slice(&hbr_sign::blob::CSMAGIC_CODEDIRECTORY.to_be_bytes());
    bytes[4..8].copy_from_slice(&88_u32.to_be_bytes());
    bytes[20..24].copy_from_slice(&ident_offset.to_be_bytes());
    bytes[36] = hash_size;
    bytes
}

#[test]
fn code_directory_ident_offset_past_the_blob_refuses_typed() {
    let bytes = code_directory_header(4096, CS_HASHTYPE_SHA256);
    let error =
        CodeDirectory::parse(&bytes).expect_err("the identifier offset runs past the directory");
    let rendered = error.to_string();
    assert!(
        rendered.contains("truncated") || rendered.contains("identifier"),
        "the refusal names the offending offset: {rendered}"
    );
}

/// Builds a requirements vector around one compiled expression.
fn requirements_blob(expression: &[u8]) -> Vec<u8> {
    let mut requirement = Vec::new();
    requirement.extend_from_slice(&0xFADE_0C00_u32.to_be_bytes()); // requirement magic
    requirement.extend_from_slice(
        &u32::try_from(12 + expression.len())
            .expect("fits")
            .to_be_bytes(),
    );
    requirement.extend_from_slice(&1_u32.to_be_bytes()); // version
    requirement.extend_from_slice(expression);
    let mut blob = Vec::new();
    blob.extend_from_slice(&0xFADE_0C01_u32.to_be_bytes()); // requirements magic
    blob.extend_from_slice(
        &u32::try_from(20 + requirement.len())
            .expect("fits")
            .to_be_bytes(),
    );
    blob.extend_from_slice(&1_u32.to_be_bytes()); // one requirement
    blob.extend_from_slice(&3_u32.to_be_bytes()); // designated kind
    blob.extend_from_slice(&20_u32.to_be_bytes()); // requirement offset
    blob.extend_from_slice(&requirement);
    blob
}

#[test]
fn nested_requirement_expressions_refuse_past_the_depth_limit() {
    // 256 nested `not` opcodes (opcode 9) over `true` (opcode 1).
    let mut expression = Vec::new();
    for _ in 0..256 {
        expression.extend_from_slice(&9_u32.to_be_bytes());
    }
    expression.extend_from_slice(&1_u32.to_be_bytes());
    let blob = requirements_blob(&expression);
    let error = RequirementExpression::parse_blob(&blob)
        .expect_err("the nesting crosses the expression depth limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("depth"),
        "the refusal names the depth limit: {rendered}"
    );
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if content.len() < 128 {
        out.push(u8::try_from(content.len()).expect("fits"));
    } else {
        out.push(0x82);
        out.push(u8::try_from(content.len() >> 8).expect("fits"));
        out.push(u8::try_from(content.len() & 0xFF).expect("fits"));
    }
    out.extend_from_slice(content);
    out
}

#[test]
fn der_entitlements_nesting_refuses_past_the_depth_limit() {
    let mut value = der_tlv(0x0C, b"x"); // UTF8String "x"
    for _ in 0..256 {
        value = der_tlv(0x30, &value); // SEQUENCE (array)
    }
    let mut body = der_tlv(0x02, &[1]); // version INTEGER 1
    body.extend_from_slice(&value);
    let blob = der_tlv(0x70, &body);
    let error = decode_der_entitlements(&blob)
        .expect_err("the nesting crosses the entitlements depth limit");
    let rendered = error.to_string();
    assert!(
        rendered.contains("depth"),
        "the refusal names the depth limit: {rendered}"
    );
}
