//! HM-118 fuzz target: the diagnostic registry loader
//! (`hbr_diag::Registry::load`).
//!
//! Real public seam; the TOML shape, schema, ascending-code and block
//! rules refuse through the typed `DiagError::Registry` (`HBR-0001`) —
//! an outcome, never a crash. The HM-118 size cap (A2) is part of the
//! exercised surface.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = hbr_diag::Registry::load(&text);
});
