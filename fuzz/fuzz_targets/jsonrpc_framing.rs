//! HM-118 fuzz target: the JSON-RPC base-protocol framings
//! (`hbr_mcp::rpc::read_message`, `hbr_bsp::rpc::read_message`).
//!
//! Dispatches on the wire sniff: a `Content-Length:` prefix drives the
//! BSP base-protocol reader, anything else the MCP line-delimited reader.
//! Both readers' frame caps (A2) are part of the exercised surface — the
//! typed refusals are outcomes, never unbounded allocations.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.starts_with(b"Content-Length:") {
        let mut reader = std::io::Cursor::new(data);
        let _ = hbr_bsp::rpc::read_message(&mut reader);
        return;
    }
    let mut reader = std::io::BufReader::new(std::io::Cursor::new(data));
    let _ = hbr_mcp::rpc::read_message(&mut reader);
});
