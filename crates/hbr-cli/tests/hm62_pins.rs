//! HM-62 acceptance pins (`milestones/HM-62.md`) over the REAL `hobereau`
//! binary surface (A.12 T2): the additive `cas proxy` and `xcode-env`
//! commands. The protocol-seam A1 pin (the recorded fixture frames + the
//! unknown-version rejection) lives in `crates/hbr-casproxy/tests/hm62_pins.rs`
//! over the real `Casproxy` noun; this file pins the CLI surface that
//! drives it.
//!
//! Plan pin exercised here (the CLI half of A1's "answers the recorded
//! request/response frames ... and rejects unknown protocol versions"):
//! - A1: "The proxy answers the recorded request/response frames from the
//!   protocol fixtures (T2) and rejects unknown protocol versions with a
//!   typed diagnostic."
//! - Scope: "hobereau cas proxy command; hobereau xcode-env prints the
//!   build settings to point xcodebuild at the proxy."

#![deny(missing_docs)]

use std::collections::BTreeMap;

use hbr_cli::cli::run_argv_with_output;

/// HM-62 A1 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "The proxy answers the recorded request/response frames from the
/// > protocol fixtures (T2) and rejects unknown protocol versions with a
/// > typed diagnostic."
///
/// The CLI half: `hobereau cas proxy` answers with the proxy's
/// backing-store status over the real `hbr-cas` store (the
/// `casproxy-status-v1` document), and `hobereau xcode-env` prints the
/// `COMPILATION_CACHE_*` build settings that route xcodebuild at the proxy
/// socket (ADR-0024 §"Decision" 4: the FENCE holds — no Xcode project
/// modification).
#[test]
fn a1_cli_cas_proxy_and_xcode_env_answer() {
    let env = env_with_home();

    // `cas proxy --json` prints the backing-store status over the real
    // store as the one final JSON object on stdout.
    let argv = ["hobereau", "--json", "cas", "proxy"];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit =
        run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err).expect("argv runs");
    assert_eq!(
        exit,
        0,
        "cas proxy exits 0; stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("cas proxy prints one final JSON object");
    assert_eq!(
        value.get("schema").and_then(|s| s.as_str()),
        Some("casproxy-status-v1"),
        "cas proxy prints the casproxy-status-v1 document: {value}"
    );
    assert!(
        value
            .get("action_cache_root")
            .and_then(|s| s.as_str())
            .is_some_and(|s| s.ends_with("ac/v1")),
        "cas proxy names the real action-cache root: {value}"
    );
    assert!(
        value
            .get("cas_store_root")
            .and_then(|s| s.as_str())
            .is_some_and(|s| s.ends_with("cas/v1")),
        "cas proxy names the real content-store root: {value}"
    );

    // `xcode-env --json` prints the COMPILATION_CACHE_* build settings as
    // the one final JSON object on stdout; the human lines ride stderr.
    let argv = ["hobereau", "--json", "xcode-env"];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit =
        run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err).expect("argv runs");
    assert_eq!(
        exit,
        0,
        "xcode-env exits 0; stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("xcode-env prints one final JSON object");
    assert_eq!(
        value.get("schema").and_then(|s| s.as_str()),
        Some("xcode-env-v1"),
        "xcode-env prints the xcode-env-v1 document: {value}"
    );
    let settings = value
        .get("settings")
        .and_then(|s| s.as_array())
        .expect("settings array");
    let keys: Vec<&str> = settings
        .iter()
        .filter_map(|s| s.get("key").and_then(|k| k.as_str()))
        .collect();
    assert!(
        keys.contains(&"COMPILATION_CACHE_REMOTE_SERVICE_PATH"),
        "xcode-env names the socket build setting: {keys:?}"
    );
    assert!(
        keys.contains(&"SWIFT_ENABLE_EXPLICIT_MODULES"),
        "xcode-env carries the HM-61 A1 explicit-modules requirement: {keys:?}"
    );
    let socket = value
        .get("socket")
        .and_then(|s| s.as_str())
        .expect("socket string");
    assert!(
        socket.ends_with("casproxy.sock"),
        "the socket path is deterministic under the cache dir: {socket}"
    );
}

/// An env map with `$HOME` set to a temp dir (the cache dir defaults to
/// `~/.cache/hobereau`, C.3: never a wall-clock or hostname).
fn env_with_home() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let home = std::env::temp_dir().join(format!("hbr-cli-hm62-xcode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    env.insert("HOME".to_owned(), home.display().to_string());
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    env
}
