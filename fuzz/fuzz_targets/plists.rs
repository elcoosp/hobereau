//! HM-118 fuzz target: the plist readers (`plists` scope line).
//!
//! Dispatches on the wire sniff: a `bplist00` body goes to the binary
//! plist reader (`hbr_resources::parse_binary_plist`), everything else to
//! the OpenStep plist value reader (`hbr_pbxproj::parse_value`) and the
//! strict Info.plist XML reader (`hbr_bundle::parse_info_plist_xml`).

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.starts_with(b"bplist00") {
        let _ = hbr_resources::parse_binary_plist(data, std::path::Path::new("fuzz.plist"));
        return;
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = hbr_pbxproj::parse_value(&text);
    let _ = hbr_bundle::parse_info_plist_xml(data);
});
