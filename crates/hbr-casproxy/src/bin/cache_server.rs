//! The reference REAPI cache server binary (`hobereau-cache-server`): a
//! thin executable over [`hbr_casproxy::ReapiCasServer`] — the HM-100
//! noun the Dockerfile, the systemd unit and the launchd plist run. The
//! binary parses its configuration from argv (root, bind port, quota,
//! pin window) and reads the bearer token from the environment variable
//! `--token-env` names at start — the token never rides argv (visible in
//! `ps`), never a file, never a log line (the A3 secrets hygiene; the
//! secrets layer's `Secret` holds it zeroized).
//!
//! Serve posture: binds `0.0.0.0:<port>` (the operator's port), serves
//! the gRPC REAPI services AND the HTTP lane (the metrics endpoint and
//! the REST blob grammar) on the ONE port, and runs until terminated.

use std::process::ExitCode;

use hbr_casproxy::{ReapiCasServer, ReapiQuota};
use hbr_model::Secret;

/// The default port the packaging files point at.
const DEFAULT_PORT: u16 = 8980;

/// The usage line (remediation text stays lowercase-verb, no absolute
/// paths — A.10).
const USAGE: &str = "usage: hobereau-cache-server --root <dir> [--port <port>] [--quota-bytes <bytes>] [--pin-window <count>] [--token-env <variable>]";

/// One argv parse error: printed, then the usage line.
fn usage_error(detail: &str) -> ExitCode {
    eprintln!("hobereau-cache-server: {detail}");
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut root: Option<String> = None;
    let mut port = DEFAULT_PORT;
    let mut quota_bytes = 0_u64;
    let mut pin_window = ReapiQuota::DEFAULT_PIN_WINDOW;
    let mut token_var: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value_of = || args.next();
        match arg.as_str() {
            "--root" => match value_of() {
                Some(value) => root = Some(value),
                None => return usage_error("the --root flag needs a cache directory"),
            },
            "--port" => match value_of().and_then(|value| value.parse().ok()) {
                Some(value) => port = value,
                None => return usage_error("the --port flag needs a port number"),
            },
            "--quota-bytes" => match value_of().and_then(|value| value.parse().ok()) {
                Some(value) => quota_bytes = value,
                None => return usage_error("the --quota-bytes flag needs a byte count"),
            },
            "--pin-window" => match value_of().and_then(|value| value.parse().ok()) {
                Some(value) => pin_window = value,
                None => return usage_error("the --pin-window flag needs a count"),
            },
            "--token-env" => match value_of() {
                Some(value) => token_var = Some(value),
                None => return usage_error("the --token-env flag needs a variable name"),
            },
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("unknown argument {other}")),
        }
    }
    let Some(root) = root else {
        return usage_error("the --root flag names the cache directory");
    };

    // The A3 token: read from the named environment variable at start.
    // Unset means the anonymous posture (the operator's explicit choice).
    let token = token_var.and_then(|var| {
        std::env::var(&var)
            .ok()
            .filter(|value| !value.is_empty())
            .map(Secret::new)
    });
    let requires_token = token.is_some();

    let quota = ReapiQuota::bytes(quota_bytes).with_pin_window(pin_window);
    let bind = format!("0.0.0.0:{port}");
    let server = match ReapiCasServer::spawn_on_with_auth(
        &bind,
        std::path::Path::new(&root),
        quota,
        token,
    ) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("hobereau-cache-server: the server did not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let posture = if requires_token {
        "writes require the bearer token"
    } else {
        "anonymous posture (no token required)"
    };
    println!(
        "hobereau-cache-server serving {} (quota: {} bytes, pin window: {}) — {}",
        server.addr(),
        quota_bytes,
        quota.pin_window,
        posture,
    );

    // Run until terminated: the tokio runtime lives on the server's
    // thread; the main thread parks (the OS delivers the stop signal, the
    // Drop shuts the server down).
    std::thread::park();
    ExitCode::SUCCESS
}
