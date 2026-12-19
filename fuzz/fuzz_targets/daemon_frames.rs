//! HM-118 fuzz target: the daemon wire frames
//! (`hbr_daemon::proto::read_frame`).
//!
//! Real public seam; the `MAX_FRAME_BYTES` cap (A2) is part of the
//! exercised surface — the typed `FrameInvalid` refusal is an outcome,
//! never an oversized allocation.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut reader = std::io::Cursor::new(data);
    let mut scratch = Vec::new();
    let _ = hbr_daemon::proto::read_frame(&mut reader, &mut scratch);
});
