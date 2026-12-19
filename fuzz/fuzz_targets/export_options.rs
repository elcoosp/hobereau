//! HM-118 fuzz target: the exportOptions.plist reader
//! (`hbr_dist::export_options::parse_export_options`).
//!
//! Real public seam; the plist depth limit arrives through
//! `hbr_resources::parse_xml_plist` and the shape refusals through the
//! typed `DistError::RequestInvalid` — outcomes, never crashes.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = hbr_dist::export_options::parse_export_options(data);
});
