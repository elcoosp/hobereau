//! The Rust reference plugin (`ref_echo`, HM-112 A4): a minimal,
//! dependency-light implementation of the versioned JSON-RPC plugin
//! contract — the executable a plugin author copies to bootstrap their
//! own, and the binary the conformance harness drives.
//!
//! Contract recap (one request per spawn, one JSON line in, one JSON
//! line out):
//!
//! - `initialize` → the protocol version this binary speaks
//!   ([`hbr_plugin::PROTOCOL_VERSION`]), its own version and the
//!   capabilities it provides — echoed from the host's grant list so
//!   the harness's capability check always sees the declared set.
//! - `plugin/perform` → every declared output path returned with the
//!   echoed content (`ref-echo-v1`), nothing undeclared.
//! - anything else → a JSON-RPC error object (the host maps it to the
//!   typed run-failed diagnostic).

use std::io::{Read, Write};

use hbr_plugin::protocol::PROTOCOL_VERSION;

fn main() {
    // One request per spawn: read the whole stdin (the host writes the
    // JSON-RPC request and closes), answer one JSON line on stdout.
    let mut request = String::new();
    if std::io::stdin().read_to_string(&mut request).is_err() {
        std::process::exit(1);
    }
    let value: serde_json::Value = match serde_json::from_str(&request) {
        Ok(value) => value,
        Err(_) => {
            std::process::exit(1);
        }
    };
    let response = match value.get("method").and_then(|method| method.as_str()) {
        Some("initialize") => serde_json::json!({
            "jsonrpc": "2.0",
            "id": value.get("id").cloned().unwrap_or(serde_json::json!(0)),
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "pluginVersion": "ref-echo-0.1.0",
                "capabilities": value
                    .pointer("/params/capabilities")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!([])),
            },
        }),
        Some("plugin/perform") => {
            let outputs: Vec<serde_json::Value> = value
                .pointer("/params/outputs")
                .and_then(|outputs| outputs.as_array())
                .map(|outputs| {
                    outputs
                        .iter()
                        .filter_map(|output| output.as_str())
                        .map(|path| {
                            serde_json::json!({
                                "path": path,
                                "content": format!("ref-echo-v1: {path}"),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": value.get("id").cloned().unwrap_or(serde_json::json!(0)),
                "result": {
                    "stdout": "ref-echo performed",
                    "outputs": outputs,
                },
            })
        }
        _ => serde_json::json!({
            "jsonrpc": "2.0",
            "id": value.get("id").cloned().unwrap_or(serde_json::json!(0)),
            "error": {"code": -32601, "message": "the method is not part of the plugin protocol"},
        }),
    };
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = writeln!(lock, "{response}");
}
