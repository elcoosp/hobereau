//! HM-118 fuzz target: the project.yml YAML-ish reader
//! (`hbr_import::yamlish::parse`).
//!
//! Real public seam over imported, user-authored project files; every
//! malformed document returns the typed `YamlishRefusal` — an outcome,
//! never a crash. The HM-118 size cap (A2) is part of the exercised
//! surface.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = hbr_import::yamlish::parse(&text);
});
