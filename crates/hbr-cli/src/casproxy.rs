//! The HM-62 compilation-cache proxy bridge in the CLI (A.11 v0.3): `cas
//! proxy` prints the proxy's backing-store status over the real `hbr-cas`
//! store, `cas gc` runs the proxy's mark-sweep GC over that store (HM-62
//! A4: "GC ... apply"), and `xcode-env` prints the `COMPILATION_CACHE_*`
//! build settings that route xcodebuild at the proxy socket (ADR-0024
//! §"Decision" 4: the FENCE holds — no Xcode project modification, only
//! build settings; the user wires them).
//!
//! Slice a lands the status surface and the build-settings printer; slice
//! b (A4) lands the GC one-shot. The daemon slice lands `cas serve`: the
//! LLVM `RemoteCacheProto` gRPC server over the real Unix domain socket
//! (ADR-0024 §"Decision" 3, the shape Tuist and Bitrise both use), proven
//! Linux-side by a real tonic client over the real socket
//! (`hbr-casproxy`'s `hm62_daemon.rs`); the real `xcodebuild` exchange
//! over that socket stays the T3 macOS seam (the `corpus`-feature-gated,
//! `#[ignore]`d tests that ride `.github/workflows/macos.yml`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_casproxy::{Casproxy, Quota};
use serde_json::{Value, json};

use crate::error::{CliError, CliResult};

/// The `cas proxy` subcommand: prints the proxy's backing-store status
/// over the real `hbr-cas` store (the action cache root and the content
/// store root the proxy fronts, ADR-0024 §2). The status document is
/// schema-versioned `casproxy-status-v1`.
///
/// # Errors
///
/// [`CliError::Failure`] when the proxy cannot open the real store.
pub fn proxy_status(env: &BTreeMap<String, String>) -> CliResult<Value> {
    let cache_dir = resolve_cache_dir(env)?;
    let proxy =
        Casproxy::open(&cache_dir).map_err(|error| CliError::Failure(error.diagnostic()))?;
    Ok(json!({
        "schema": "casproxy-status-v1",
        "cache_dir": cache_dir.display().to_string(),
        "action_cache_root": proxy.action_cache().root().display().to_string(),
        "cas_store_root": proxy.cas_store().root().display().to_string(),
        "protocol_version": hbr_casproxy::PROTO_VERSION,
    }))
}

/// The `cas serve` subcommand (ADR-0024 §"Decision" 3): binds the LLVM
/// `RemoteCacheProto` gRPC daemon over the real `hbr-cas` store and
/// returns the `casproxy-serve-v1` startup document together with the
/// live server. The caller prints the document, flushes, then parks
/// holding the server ([`serve_park`]) — the daemon serves until the
/// process is terminated.
///
/// # Errors
///
/// [`CliError::Failure`] when the proxy cannot open the real store or the
/// socket cannot be bound (an existing socket path is never unlinked).
pub fn proxy_serve(
    env: &BTreeMap<String, String>,
    socket: &Path,
) -> CliResult<(Value, hbr_casproxy::LlvmCacheServer)> {
    let cache_dir = resolve_cache_dir(env)?;
    let server = hbr_casproxy::LlvmCacheServer::bind(socket, &cache_dir)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    Ok((
        json!({
            "schema": "casproxy-serve-v1",
            "socket": socket.display().to_string(),
            "cache_dir": cache_dir.display().to_string(),
            "protocol_version": hbr_casproxy::PROTO_VERSION,
        }),
        server,
    ))
}

/// Parks the process holding the daemon's server: serves until the
/// process is terminated (`SIGINT`/`SIGTERM`; the spawn seam kills the
/// whole group). Never returns — the server must not drop.
pub fn serve_park(server: hbr_casproxy::LlvmCacheServer) -> ! {
    let _keep_alive = server;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// The `cas gc` subcommand (HM-62 A4: "GC ... apply"): runs the proxy's
/// mark-sweep garbage collection over the real `hbr-cas` content store and
/// prints the `casproxy-gc-v1` document — the sweep report (removed/kept
/// blobs) and the store totals after the sweep. The GC marks every content
/// blob referenced by an action-cache manifest and sweeps the rest through
/// the real `CasStore::mark_sweep_content` (HM-10's advisory-locked GC).
///
/// # Errors
///
/// [`CliError::Failure`] when the proxy cannot open the store or the sweep
/// fails.
pub fn proxy_gc(env: &BTreeMap<String, String>) -> CliResult<Value> {
    let cache_dir = resolve_cache_dir(env)?;
    let proxy =
        Casproxy::open(&cache_dir).map_err(|error| CliError::Failure(error.diagnostic()))?;
    let sweep = proxy
        .gc()
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let stats = proxy
        .cas_store()
        .stats()
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    Ok(json!({
        "schema": "casproxy-gc-v1",
        "cache_dir": cache_dir.display().to_string(),
        "cas_store_root": proxy.cas_store().root().display().to_string(),
        "sweep": {
            "removed_blobs": sweep.removed_blobs,
            "removed_meta": sweep.removed_meta,
            "kept_blobs": sweep.kept_blobs,
        },
        "store_stats": {
            "blobs": stats.blobs,
            "bytes": stats.bytes,
        },
    }))
}

/// The storage quota the proxy enforces (HM-62 A4), parsed from a
/// `--quota <N>[KB|MB|GB]` value. The one-shot `cas gc` does not enforce a
/// quota (it sweeps an already-stored cache); the parsed value is carried
/// for the daemon's `--quota` wiring (ADR-0024 T3) and surfaced here so the
/// parsing is exercised under T2.
///
/// # Errors
///
/// [`CliError::Orchestration`] when the value is not a non-negative
/// integer with an optional `B`/`KB`/`MB`/`GB` suffix.
pub fn parse_quota(raw: &str) -> CliResult<Quota> {
    let trimmed = raw.trim();
    let split = trimmed
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(trimmed.len());
    let (num, suffix) = trimmed.split_at(split);
    let n: u64 = num.parse().map_err(|_| CliError::Orchestration {
        detail: format!("the quota must be a non-negative integer (optionally B/KB/MB/GB): {raw}"),
    })?;
    let multiplier = match suffix.trim().to_ascii_uppercase().as_str() {
        "" | "B" => 1u64,
        "KB" => 1024,
        "MB" => 1024 * 1024,
        "GB" => 1024 * 1024 * 1024,
        other => {
            return Err(CliError::Orchestration {
                detail: format!("unknown quota suffix {other:?} (use B/KB/MB/GB): {raw}"),
            });
        }
    };
    Ok(Quota::bytes(n.checked_mul(multiplier).ok_or_else(
        || CliError::Orchestration {
            detail: format!("the quota overflows u64: {raw}"),
        },
    )?))
}

/// The `xcode-env` subcommand: prints the `COMPILATION_CACHE_*` build
/// settings that route xcodebuild at the proxy socket (ADR-0024 §"Decision"
/// 4). The settings are the Bitrise CLI-wrapper / Tuist `setup cache`
/// posture, minus the xcodebuild-hijack: hobereau prints the settings; the
/// user wires them. The socket path is deterministic under the cache dir
/// (never a wall-clock or hostname, C.3).
///
/// # Errors
///
/// [`CliError::Orchestration`] when `$HOME` is unset (the cache dir cannot
/// be resolved).
pub fn xcode_env(env: &BTreeMap<String, String>) -> CliResult<Value> {
    let cache_dir = resolve_cache_dir(env)?;
    let socket = cache_dir.join("casproxy.sock");
    let settings = xcode_env_settings(&socket);
    let human = settings
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(json!({
        "schema": "xcode-env-v1",
        "socket": socket.display().to_string(),
        "settings": settings.iter().map(|(k, v)| json!({"key": k, "value": v})).collect::<Vec<_>>(),
        "human": human,
    }))
}

/// The `COMPILATION_CACHE_*` build settings the proxy needs, in the order
/// the Bitrise blog documents (ADR-0024 §"Method and evidence"). The
/// `COMPILATION_CACHE_REMOTE_SERVICE_PATH` points xcodebuild at the proxy
/// socket; the enable flags turn the compilation cache on; the
/// explicit-modules flag is the HM-61 A1 requirement (ADR-0023).
fn xcode_env_settings(socket: &std::path::Path) -> Vec<(&'static str, String)> {
    let socket_path = socket.display().to_string();
    vec![
        ("COMPILATION_CACHE_ENABLE_CACHING", "YES".to_owned()),
        ("COMPILATION_CACHE_ENABLE_PLUGIN", "YES".to_owned()),
        ("COMPILATION_CACHE_REMOTE_SERVICE_PATH", socket_path),
        ("SWIFT_ENABLE_COMPILE_CACHE", "YES".to_owned()),
        ("CLANG_ENABLE_COMPILE_CACHE", "YES".to_owned()),
        ("SWIFT_ENABLE_EXPLICIT_MODULES", "YES".to_owned()),
    ]
}

/// Resolves the cache dir from the env, mirroring `hbr-cli`'s config
/// default (`~/.cache/hobereau`, C.3: never a wall-clock or hostname). The
/// `cas proxy` / `xcode-env` surfaces dispatch before the pipeline stage
/// (no manifest required), so they resolve the cache dir themselves rather
/// than going through the pipeline's config resolution.
fn resolve_cache_dir(env: &BTreeMap<String, String>) -> CliResult<PathBuf> {
    let home = env.get("HOME").ok_or_else(|| CliError::Orchestration {
        detail: "the cache dir defaults to ~/.cache/hobereau, which needs $HOME".to_owned(),
    })?;
    Ok(PathBuf::from(home).join(".cache").join("hobereau"))
}

/// Renders the `xcode-env` human output (the build-settings lines) to
/// stderr; the machine value rides the one-final-JSON contract.
pub fn render_xcode_env_human(value: &Value) -> String {
    value
        .get("human")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}
