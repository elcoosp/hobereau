//! The `mcp_transcript` example (HM-108): a runnable demo of the
//! `MCP` capability. It opens a session over a scratch `SwiftPM`
//! package, feeds a recorded client transcript through the session core
//! (the same dispatch the stdio server runs) and prints every exchange
//! as newline-delimited `JSON-RPC` — the deterministic replay the A1
//! pin proves, with fakes standing in for the macOS-only seams on
//! Linux.

use std::collections::BTreeMap;

use hbr_fixtures::FixtureTree;
use hbr_mcp::{McpConfig, McpSession, McpSessionConfig};

fn main() {
    // The scratch workspace: a minimal SwiftPM package (the lowering is
    // real; no toolchain is needed for the transcript's verbs).
    let root = std::env::temp_dir().join(format!("hbr-mcp-example-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let package = root.join("hello");
    FixtureTree::swiftpm_package("HelloApp")
        .place(&package)
        .expect("fixture tree places");

    // The allow list rides the config override (the file path is the
    // production seam: .hobereau/mcp.toml in the workspace root).
    let mut allow = std::collections::BTreeSet::new();
    allow.insert("clean".to_owned());
    let _ = allow; // the transcript below keeps the default read-only surface

    let config = McpSessionConfig {
        root: package.clone(),
        env: BTreeMap::from([
            (
                "HBR_CACHE_DIR".to_owned(),
                root.join("cache").display().to_string(),
            ),
            // A fake secret the redactor scrubs from every output (A3).
            (
                "HBR_ASC_AUTH_KEY".to_owned(),
                "example-secret-value".to_owned(),
            ),
        ]),
        driver: None,
        build_cancel: None,
        cache_dir: Some(root.join("cache")),
        mcp_config: Some(McpConfig::default()),
    };
    let mut session = McpSession::open(&config).expect("session opens");

    // The transcript: initialize → tools/list → a read-only call → the
    // denied write call (allow = [] here) → explain_code → a cancelled
    // unknown request (typed, no reply) → ping.
    let transcript = [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "example", "version": "0"}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "list_targets", "arguments": {}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "clean", "arguments": {}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "explain_code", "arguments": {"code": "HBR-2402"}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 6, "method": "ping"}),
    ];

    println!("--- the transcript over {}", package.display());
    for message in transcript {
        let message: hbr_mcp::Message = serde_json::from_value(message).expect("well-formed");
        let is_notification = matches!(message, hbr_mcp::Message::Notification { .. });
        let outgoing = serde_json::to_string(&message).expect("serializes");
        println!("> {outgoing}");
        if is_notification {
            let _ = session.handle(&message);
            continue;
        }
        let outcome = session.handle(&message);
        for reply in outcome.replies {
            let reply_text = serde_json::to_string(&reply).expect("serializes");
            println!("< {reply_text}");
            // The A3 walk in action: neither the checkout root nor the
            // registered secret appears in any reply.
            assert!(
                !reply_text.contains(&package.display().to_string()),
                "no absolute checkout path in the reply"
            );
            assert!(
                !reply_text.contains("example-secret-value"),
                "no registered secret in the reply"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    println!("--- transcript complete (exit 0)");
}
