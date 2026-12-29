//! HM-118 A2 limits tests for the link-time binary readers.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_link::read_fat` / `read_archive` / `decode_dependency_info`
//! seams):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_link::{decode_dependency_info, read_archive, read_fat};

#[test]
fn oversized_slice_count_refuses_before_allocation() {
    // A fat header declaring 100_000 slices: past the 4096-slice parse
    // limit, refused before the table walk allocates.
    let mut wire = 0xCAFE_BABE_u32.to_be_bytes().to_vec();
    wire.extend_from_slice(&100_000_u32.to_be_bytes());
    let error = read_fat(&wire).expect_err("the slice count crosses the cap");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}

#[test]
fn non_archive_bytes_refuse_typed() {
    let error = read_archive(b"not an archive").expect_err("the bytes lack the !<arch> magic");
    assert!(error.to_string().contains("magic") || error.to_string().contains("archive"));
}

#[test]
fn dependency_info_garbage_refuses_typed() {
    let error = decode_dependency_info(&[0x7F, 0x00])
        .expect_err("the record does not lead with the version row");
    assert!(error.to_string().contains("opcode") || error.to_string().contains("version"));
}

#[test]
fn oversized_time_json_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut bytes = vec![b' '; 16 * 1024 * 1024 + 1];
    bytes.extend_from_slice(br#"{"phases":[],"notes":[]}"#);
    let error = hbr_link::parse_time_json(&bytes).expect_err("the input crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0710");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}

#[test]
fn oversized_trace_json_refuses_typed() {
    // A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."
    let mut bytes = vec![b' '; 16 * 1024 * 1024 + 1];
    bytes.extend_from_slice(br#"{"traceEvents":[]}"#);
    let error = hbr_link::parse_trace_json(&bytes).expect_err("the input crosses the parse cap");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0713");
    assert!(
        error.to_string().contains("parse limit"),
        "the refusal names the limit: {error}"
    );
}
