//! HM-118 fuzz target: the XIP payload readers (HM-123 security-audit
//! bounded readers).
//!
//! Real public seams: the pbzx chunk decoder (`hbr_sdk::pbzx::decode`,
//! bounded inflation) and the newc cpio entry reader
//! (`hbr_sdk::CpioReader::next_entry`, bounded header/name/body framing).
//! Every malformed stream returns the typed `PayloadCorrupt` /
//! `CpioMalformed` — an outcome, never a crash or unbounded allocation.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut sink = std::io::sink();
    let _ = hbr_sdk::pbzx::decode(&mut std::io::Cursor::new(data), &mut sink);
    let mut reader = hbr_sdk::CpioReader::new(std::io::Cursor::new(data));
    for _ in 0..1024 {
        match reader.next_entry() {
            Ok(Some(_)) => {}
            _ => break,
        }
    }
});
