//! HM-118 fuzz target: the .xcstrings string-catalog compiler
//! (`hbr_resources::compile_catalog`).
//!
//! Real public seam; unknown keys/states and malformed JSON return the
//! typed `ResourceError::CatalogInvalid` — an outcome, never a crash.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let options = hbr_resources::CatalogCompileOptions::default();
    let _ = hbr_resources::compile_catalog(
        &text,
        std::path::Path::new("Localizable.xcstrings"),
        &options,
    );
});
