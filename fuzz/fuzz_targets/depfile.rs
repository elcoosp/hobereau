//! HM-118 fuzz target: the GCC depfile parser (`hbr_graph::DepfileParser`).
//!
//! Real public seam over a worktree-only `DiscoveryConfig` (no SDK or
//! toolchain roots); the HM-118 size and entry-count caps (A2) are part of
//! the exercised surface.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let config = hbr_graph::DiscoveryConfig::new(".");
    let parser = hbr_graph::DepfileParser::new(config);
    let _ = parser.parse(&text);
});
