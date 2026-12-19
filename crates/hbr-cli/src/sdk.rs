//! The HM-101 `sdk` bridge in the CLI (ADR-0031 §"Consequences"): `sdk
//! import` takes an `Xcode.xip` or SDK archive the user supplies and
//! extracts it into the content-fingerprinted cache directory the
//! archive's own digest names. The FENCE holds in the CLI surface too:
//! there is an import verb and no export verb, no download path and no
//! bundling — an `sdk export` argv is a clap usage error (the A1 pin's
//! negative half, pinned by the CLI tests).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::error::{CliError, CliResult};

/// The `sdk import` subcommand (HM-101 A1: "sdk import from a fixture
/// archive extracts into a fingerprinted directory and no export command
/// exists"): runs the real importer over the archive and prints the
/// schema-versioned `sdk-import-v1` report — the digest, the destination
/// directory name, the extraction counts.
///
/// # Errors
///
/// [`CliError::Failure`] when the archive is unreadable, is not an xar
/// container, carries no payload entry, or fails any decode stage — the
/// importer's typed `HBR-26xx` refusals ride through unchanged.
pub fn sdk_import(archive: &str, env: &BTreeMap<String, String>) -> CliResult<Value> {
    let cache_dir = resolve_cache_dir(env)?;
    let archive_path = PathBuf::from(archive);
    let report = hbr_sdk::import_archive(&archive_path, &cache_dir)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let mut value = report.to_json();
    value["cache_dir"] = json!(cache_dir.display().to_string());
    value["archive"] = json!(archive);
    Ok(value)
}

/// Resolves the global cache dir the same way the `cas` surface does (the
/// sdk cache fronts the user's cache root, not the repo's pipeline).
fn resolve_cache_dir(env: &BTreeMap<String, String>) -> CliResult<PathBuf> {
    let home = env.get("HOME").ok_or_else(|| CliError::Orchestration {
        detail: "the cache dir defaults to ~/.cache/hobereau, which needs $HOME".to_owned(),
    })?;
    Ok(PathBuf::from(home).join(".cache").join("hobereau"))
}
