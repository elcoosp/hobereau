//! HM-118 fuzz target: the OpenStep pbxproj parser (`hbr_pbxproj::parse`).
//!
//! The entry is the crate's real public parse seam with the real
//! `ParseLimits` (depth 128, size 64 MiB) — the limits themselves are part
//! of the exercised surface (`DepthLimitExceeded` / `SizeLimitExceeded` are
//! expected honest refusals, never crashes).

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let limits = hbr_pbxproj::ParseLimits::default();
    // Any outcome is fine; the property is "returns, never panics/aborts".
    let _ = hbr_pbxproj::parse(text, "fuzz.pbxproj", &limits);
});
