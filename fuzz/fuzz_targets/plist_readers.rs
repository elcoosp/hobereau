//! HM-118 fuzz target: the bounded plist readers (HM-123 security-audit
//! bounded readers).
//!
//! Real public seams: the SDK settings plist reader
//! (`hbr_toolchain::plist::parse_xml_plist`), the resources XML plist
//! reader (`hbr_resources::parse_xml_plist`), the XCFramework
//! `Info.plist` reader (`hbr_swiftpm::XcFramework::from_plist`) and the
//! strict Info.plist XML reader (`hbr_bundle::parse_info_plist_xml`).
//! Every malformed or oversized document returns its typed refusal.

#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = hbr_toolchain::plist::parse_xml_plist(data);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = hbr_resources::parse_xml_plist(text, Path::new("fuzz.plist"));
    }
    let _ = hbr_swiftpm::XcFramework::from_plist(data);
    let _ = hbr_bundle::parse_info_plist_xml(data);
});
