//! HM-118 fuzz target: the `swift package dump-package` fallback parser
//! (`hbr_swiftpm::PackageDescription::from_json` + `into_manifest`).
//!
//! Real public seam over the dumped JSON schema — the package traits
//! array, conditional dependencies and the lowered manifest model. Every
//! malformed document returns the typed `DumpOutputInvalid` — an
//! outcome, never a crash.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(description) = hbr_swiftpm::PackageDescription::from_json(text) {
        let _ = description.into_manifest();
    }
});
