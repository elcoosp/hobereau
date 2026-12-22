//! HM-62 acceptance pins (`milestones/HM-62.md`) over the REAL `hobereau`
//! binary surface (A.12 T2): the additive `cas proxy`, `cas gc` and
//! `xcode-env` commands. The protocol-seam A1 pin (the recorded fixture
//! frames + the unknown-version rejection) and the A4 GC/quota pins live
//! in `crates/hbr-casproxy/tests/hm62_pins.rs` over the real `Casproxy`
//! noun; this file pins the CLI surface that drives it.
//!
//! Plan pins exercised here:
//! - A1: "The proxy answers the recorded request/response frames from the
//!   protocol fixtures (T2) and rejects unknown protocol versions with a
//!   typed diagnostic." (the CLI half)
//! - A4: "Proxy storage is the hbr-cas store; GC and quota apply." (the
//!   `cas gc` CLI half + the `--quota` parser)
//! - Scope: "hobereau cas proxy command; hobereau xcode-env prints the
//!   build settings to point xcodebuild at the proxy."

#![deny(missing_docs)]

use std::collections::BTreeMap;

use hbr_casproxy::Quota;
use hbr_cli::casproxy::parse_quota;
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

// ===== HM-62 A4 (CLI half): "Proxy storage is the hbr-cas store; GC and
// quota apply." =====

/// HM-62 A4 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "Proxy storage is the hbr-cas store; GC and quota apply."
///
/// The CLI half of the GC clause: `hobereau cas gc` runs the proxy's
/// mark-sweep GC over the real `hbr-cas` content store and prints the
/// schema-versioned `casproxy-gc-v1` document — the sweep report and the
/// store totals. The GC behavior itself (orphan removal, live-blob
/// retention) is pinned in `crates/hbr-casproxy/tests/hm62_pins.rs`; this
/// test pins the additive command surface that drives it.
#[test]
fn a4_cli_cas_gc_runs_over_real_store() {
    let env = env_with_home();

    let argv = ["hobereau", "--json", "cas", "gc"];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit =
        run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err).expect("argv runs");
    assert_eq!(
        exit,
        0,
        "cas gc exits 0; stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("cas gc prints one final JSON object");
    assert_eq!(
        value.get("schema").and_then(|s| s.as_str()),
        Some("casproxy-gc-v1"),
        "cas gc prints the casproxy-gc-v1 document: {value}"
    );
    assert!(
        value
            .get("cas_store_root")
            .and_then(|s| s.as_str())
            .is_some_and(|s| s.ends_with("cas/v1")),
        "cas gc names the real content-store root: {value}"
    );
    let sweep = value.get("sweep").expect("sweep object");
    assert!(
        sweep
            .get("removed_blobs")
            .and_then(serde_json::Value::as_u64)
            .is_some()
            && sweep
                .get("kept_blobs")
                .and_then(serde_json::Value::as_u64)
                .is_some(),
        "cas gc reports removed/kept blobs: {sweep}"
    );
    let store_stats = value.get("store_stats").expect("store_stats object");
    assert!(
        store_stats
            .get("blobs")
            .and_then(serde_json::Value::as_u64)
            .is_some()
            && store_stats
                .get("bytes")
                .and_then(serde_json::Value::as_u64)
                .is_some(),
        "cas gc reports store totals after the sweep: {store_stats}"
    );
}

/// HM-62 A4 (quoted verbatim from `milestones/HM-62.md`):
///
/// > "Proxy storage is the hbr-cas store; GC and quota apply."
///
/// The quota clause's parser: `parse_quota` turns `--quota <N>[KB|MB|GB]`
/// into a [`Quota`] the proxy enforces. A bare integer is bytes; the
/// binary suffixes scale; a bad value is refused (the daemon's `--quota`
/// wiring, ADR-0024 T3, routes through this so the parsing is T2-provable).
#[test]
fn a4_cli_parse_quota_scales_and_rejects_bad_values() {
    assert_eq!(parse_quota("0").expect("0"), Quota::bytes(0));
    assert!(
        parse_quota("0").expect("0").is_unlimited(),
        "a zero ceiling is the unlimited default (no admission check)"
    );
    assert_eq!(parse_quota("128").expect("128"), Quota::bytes(128));
    assert_eq!(parse_quota("16KB").expect("16KB"), Quota::bytes(16 * 1024));
    assert_eq!(
        parse_quota("4MB").expect("4MB"),
        Quota::bytes(4 * 1024 * 1024)
    );
    assert_eq!(
        parse_quota("2GB").expect("2GB"),
        Quota::bytes(2 * 1024 * 1024 * 1024)
    );
    assert_eq!(parse_quota(" 64 ").expect("whitespace"), Quota::bytes(64));
    assert!(
        parse_quota("not-a-number").is_err(),
        "a non-integer is refused"
    );
    assert!(parse_quota("16TB").is_err(), "an unknown suffix is refused");
}

/// ADR-0024 §"Decision" 3 (quoted verbatim from
/// `docs/adr/0024-casproxy-remote-protocol.md`):
///
/// > "The proxy is a local Unix-socket gRPC server, the shape Tuist and
/// > Bitrise both use."
///
/// The CLI daemon surface: `hobereau cas serve --socket PATH` binds the
/// LLVM `RemoteCacheProto` daemon over the real store, prints the
/// `casproxy-serve-v1` startup document as its one JSON line and serves
/// until killed. The child is spawned through the workspace's sanctioned
/// `hbr_exec::RealDriver` seam (HM-07 A1: no direct spawns outside
/// `hbr-exec`); a REAL `LlvmCacheClient` connects over the socket the
/// spawned daemon bound and round-trips a blob through the real wire.
#[test]
fn a2_cli_serve_binds_the_daemon_socket_and_serves_the_real_wire() {
    let sandbox = std::env::temp_dir().join(format!(
        "hbr-cli-hm62-serve-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or_default()
    ));
    let _ = std::fs::remove_dir_all(&sandbox);
    std::fs::create_dir_all(&sandbox).expect("the sandbox is created");
    let socket = sandbox.join("hobereau.sock");
    let bin = std::env::var("CARGO_BIN_EXE_hobereau").expect("the binary target is built");

    let driver = hbr_exec::RealDriver::new();
    let request = hbr_exec::ToolRequest {
        argv: vec![
            bin,
            "cas".to_owned(),
            "serve".to_owned(),
            "--socket".to_owned(),
            socket.display().to_string(),
            "--json".to_owned(),
        ],
        env: BTreeMap::from([("HOME".to_owned(), sandbox.display().to_string())]),
        cwd: sandbox.clone(),
        stdin: None,
        timeout: None,
        limits: hbr_exec::Limits::default(),
        tag: "cas-serve".to_owned(),
    };
    let child = hbr_exec::spawn_streaming(&driver, &request).expect("the daemon spawns");

    // The socket the daemon bound appears (bounded poll — a retry bound,
    // never a wall-clock measurement, C.3); the startup document itself is
    // asserted after the reap below.
    let mut bound = false;
    for _ in 0..400 {
        if socket.exists() {
            bound = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(bound, "the daemon binds its socket");

    // A REAL client over the REAL socket the spawned daemon bound: a blob
    // saved through the wire loads back byte-identical.
    let client = hbr_casproxy::LlvmCacheClient::connect(&socket)
        .expect("the client connects over the spawned daemon's socket");
    let blob = b"cli-serve-blob-v1".to_vec();
    let saved = client.save_blob(blob.clone()).expect("the Save acks");
    let Some(hbr_casproxy::cas::cas_save_response::Contents::CasId(ref id)) = saved.contents else {
        panic!("Save assigns the content id");
    };
    let loaded = client.load(id.id.clone(), false).expect("the Load answers");
    assert_eq!(
        loaded.outcome,
        hbr_casproxy::cas::cas_load_response::Outcome::Success as i32
    );
    match loaded.contents {
        Some(hbr_casproxy::cas::cas_load_response::Contents::Data(ref blob_data)) => {
            match blob_data.blob.as_ref() {
                Some(hbr_casproxy::cas::CasBytes {
                    contents: Some(hbr_casproxy::cas::cas_bytes::Contents::Data(bytes)),
                }) => assert_eq!(
                    bytes, &blob,
                    "the blob is byte-identical through the CLI daemon"
                ),
                other => panic!("the blob is served as bytes, got {other:?}"),
            }
        }
        other => panic!("the Load serves the blob, got {other:?}"),
    }
    drop(client);

    // The daemon dies with the test (the whole group, HM-56's discipline),
    // and the captured stdout carries the `casproxy-serve-v1` startup
    // document (the one-final-JSON contract).
    hbr_exec::kill_process_group(child.pid()).expect("the daemon is killed");
    let response = child.wait().expect("the daemon is reaped");
    let stdout = String::from_utf8_lossy(&response.stdout).to_string();
    let doc_line = stdout
        .lines()
        .find(|line| line.contains("casproxy-serve-v1"))
        .expect("the startup document rides stdout");
    let value: serde_json::Value =
        serde_json::from_str(doc_line).expect("the startup document is one JSON line");
    assert_eq!(value["schema"], "casproxy-serve-v1");
    assert_eq!(
        value["cache_dir"],
        sandbox.join(".cache/hobereau").display().to_string(),
        "the daemon fronts the cache the env names"
    );
    let _ = std::fs::remove_dir_all(&sandbox);
}
