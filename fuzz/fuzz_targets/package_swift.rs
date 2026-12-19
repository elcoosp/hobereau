//! HM-118 fuzz target: the Package.swift subset parser
//! (`hbr_swiftpm::parse_manifest`).
//!
//! Real public seam; constructs outside the declarative subset return the
//! typed `UnsupportedReason` — an outcome, never a crash.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = hbr_swiftpm::parse_manifest(&text);
});
