//! HM-118 fuzz target: the code-signature superblob parser
//! (`hbr_sign::blob::SuperBlob::parse`).
//!
//! Real public seam; the magic, length-coverage, ascending-slot and
//! overflow refusals are the exercised surface — every malformed body is
//! the typed `SignError::MalformedSignature`, never a crash.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = hbr_sign::blob::SuperBlob::parse(data);
});
