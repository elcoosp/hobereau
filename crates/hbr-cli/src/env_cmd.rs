//! The `hobereau env` command (HM-116 scope): the environment report a
//! user pastes into a bug report — versions, the resolved paths, the
//! daemon socket, the effective config values and the network policy —
//! schema-versioned as `hobereau-env-v1`. Zero subprocesses, zero
//! network.

use std::collections::BTreeMap;
use std::path::Path;

use crate::config;
use crate::error::CliResult;

/// Builds the `hobereau-env-v1` report for one root under `env`.
///
/// # Errors
///
/// [`crate::error::CliError::ManifestInvalid`] when a configuration text
/// layer does not parse (the report still answers, the error carries the
/// reason).
pub fn env_report(root: &Path, env: &BTreeMap<String, String>) -> CliResult<serde_json::Value> {
    let resolved = config::resolve(root, env, &BTreeMap::new())?;
    let daemon_env = hbr_daemon::DaemonEnv::from_map(env);
    let socket_dir = daemon_env.socket_dir_for(root);
    let editor = env
        .get("VISUAL")
        .or_else(|| env.get("EDITOR"))
        .filter(|value| !value.trim().is_empty());
    let backend = match resolved.backend {
        hbr_link::BackendConfig::Auto => "auto",
        hbr_link::BackendConfig::Peregrine => "peregrine",
        hbr_link::BackendConfig::Ld64 => "ld64",
    };
    let incremental = match resolved.swift_incremental {
        hbr_compile::SwiftIncremental::Off => "off",
        hbr_compile::SwiftIncremental::Driver => "driver",
        hbr_compile::SwiftIncremental::PrimaryFiles => "primary-files",
    };
    let version = crate::version::version_report();
    Ok(serde_json::json!({
        "schema": "hobereau-env-v1",
        "version": version,
        "platform": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "family": std::env::consts::FAMILY,
        },
        "paths": {
            "root": root.display().to_string(),
            "cache_dir": resolved.cache_dir.display().to_string(),
            "user_config": config::user_config_path(env).map_or_else(
                || serde_json::Value::Null,
                |path| serde_json::Value::String(path.display().to_string()),
            ),
            "local_config": root.join("hobereau.local.toml").display().to_string(),
            "daemon_socket_dir": socket_dir.display().to_string(),
        },
        "config": {
            "jobs": resolved.jobs,
            "backend": backend,
            "verify_cas": resolved.verify_cas,
            "swift_incremental": incremental,
            "origins": resolved.origins,
        },
        "editor": editor.map_or_else(|| serde_json::Value::Null, |value| {
            serde_json::Value::String(value.clone())
        }),
        "network": "none by default; `hobereau upgrade` is the only networked command",
    }))
}
