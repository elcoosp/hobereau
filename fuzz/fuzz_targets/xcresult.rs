//! HM-118 fuzz target: the `.xcresult` summary reader
//! (`hbr_test::parse_xcresult_summary`).
//!
//! Real public seam over the `xcresulttool get test-results summary`
//! JSON document; the summary size ceiling and mandatory-key gate are
//! part of the exercised surface — every malformed document returns the
//! typed `XcresultSummaryUnreadable` — an outcome, never a crash.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = hbr_test::parse_xcresult_summary(text);
});
