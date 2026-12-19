//! HM-118 fuzz target: the REAPI digest paths
//! (`hbr_remote::digest::DigestFunction::parse_name` and the `Digest`
//! wire-shape validation).
//!
//! Real public seam; unknown function names return `None`, malformed hex
//! is refused by the lowercase-hex wire validation — outcomes, never
//! crashes.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let function = hbr_remote::digest::DigestFunction::parse_name(&text);
    // The wire spelling validation rides the negotiated digest: the hex
    // body must be lowercase hex of the function's width.
    let _ = hbr_remote::digest::RemoteDigest::of(
        function.unwrap_or(hbr_remote::digest::DigestFunction::Sha256),
        data,
    );
});
