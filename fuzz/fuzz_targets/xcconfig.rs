//! HM-118 fuzz target: the xcconfig line parser (`hbr_xcconfig::parse_str`).
//!
//! Real public seam; the HM-118 size cap (A2) is part of the exercised
//! surface — the typed refusal is an outcome, never a crash.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = hbr_xcconfig::parse_str(&text, "fuzz.xcconfig");
});
