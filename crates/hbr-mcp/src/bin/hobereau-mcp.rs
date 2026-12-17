//! The `hobereau-mcp` binary: the real MCP server process (HM-108).
//!
//! Usage: `hobereau-mcp [--root PATH]`
//!
//! Serves the twelve tools and the resources over the newline-delimited
//! JSON-RPC 2.0 stdio transport until the client hangs up. The write
//! surface is read-only until `.hobereau/mcp.toml` names tools in
//! `[mcp] allow`; every output is paged and redacted; the build tool's
//! cancellation rides the real scheduler token.

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_mcp::McpSessionConfig;

fn main() {
    let mut root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut argv = std::env::args().skip(1);
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "--root" => {
                if let Some(value) = argv.next() {
                    root = PathBuf::from(value);
                }
            }
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            other => {
                eprintln!("hobereau-mcp: unknown argument {other:?}");
                print_help();
                std::process::exit(2);
            }
        }
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let config = McpSessionConfig {
        root,
        env,
        driver: None,
        build_cancel: None,
        cache_dir: None,
        mcp_config: None,
    };
    // Stdin/Stdout are Send; the serve loop's reader thread locks per
    // read (the line protocol needs no held lock).
    let exit = hbr_mcp::serve_stdio(
        &config,
        std::io::BufReader::new(std::io::stdin()),
        std::io::stdout(),
    )
    .unwrap_or(1);
    std::process::exit(exit);
}

fn print_help() {
    eprintln!("hobereau-mcp — the hobereau MCP server (HM-108)");
    eprintln!("usage: hobereau-mcp [--root PATH]");
    eprintln!("serves the MCP tools and resources over stdio until the client hangs up;");
    eprintln!("write tools stay denied until .hobereau/mcp.toml names them in [mcp] allow");
}
