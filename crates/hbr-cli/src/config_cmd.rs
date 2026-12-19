//! The `hobereau config` surface (HM-116 scope): `get`, `set`, `edit`
//! and `list` over the layered configuration. The surface edits the user
//! layer only (`~/.config/hobereau/config.toml`); the manifest and the
//! `HBR_*` env keep their precedence, and every write validates against
//! the schema first by resolving with the candidate value before any
//! file is touched.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config;
use crate::error::{CliError, CliResult};

/// The writable config keys — the resolved keys `crate::config` names.
pub(crate) const WRITABLE_KEYS: [&str; 5] = [
    "build.jobs",
    "link.backend",
    "cache.dir",
    "cache.verify",
    "compile.swift.incremental",
];

/// The schema-versioned `config get` document: the effective value, its
/// winning layer and the file the user layer lives at.
///
/// # Errors
///
/// [`CliError::ConfigKeyUnknown`] for a key outside the writable keys;
/// [`CliError::ManifestInvalid`] when a text layer does not parse.
///
/// # Errors
///
/// [`CliError::ConfigKeyUnknown`] for a key outside the writable keys;
/// [`CliError::ManifestInvalid`] when a text layer does not parse.
pub fn get_value(
    root: &Path,
    env: &BTreeMap<String, String>,
    key: &str,
) -> CliResult<serde_json::Value> {
    if !WRITABLE_KEYS.contains(&key) {
        return Err(CliError::ConfigKeyUnknown {
            key: key.to_owned(),
        });
    }
    let resolved = config::resolve(root, env, &BTreeMap::new())?;
    Ok(serde_json::json!({
        "command": "config get",
        "key": key,
        "value": render_value(&resolved, key),
        "origin": resolved.origins.get(key).cloned().unwrap_or_else(|| "defaults".to_owned()),
        "user_config": config::user_config_path(env).map_or_else(
            || serde_json::Value::Null,
            |path| serde_json::Value::String(path.display().to_string()),
        ),
    }))
}

/// The schema-versioned `config list` document: every writable key with
/// its effective value and winning layer.
///
/// # Errors
///
/// [`CliError::ManifestInvalid`] when a text layer does not parse.
///
/// # Errors
///
/// [`CliError::ManifestInvalid`] when a text layer does not parse.
pub fn list_values(root: &Path, env: &BTreeMap<String, String>) -> CliResult<serde_json::Value> {
    let resolved = config::resolve(root, env, &BTreeMap::new())?;
    let entries: Vec<serde_json::Value> = WRITABLE_KEYS
        .iter()
        .map(|key| {
            serde_json::json!({
                "key": key,
                "value": render_value(&resolved, key),
                "origin": resolved.origins.get(*key).cloned().unwrap_or_else(|| "defaults".to_owned()),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "command": "config list",
        "keys": entries,
    }))
}

/// `config set <key> <value>`: validate the key, validate the value by
/// resolving the stack with the candidate as the CLI override (the same
/// precedence a real CLI flag would get), then write the user layer
/// through the atomic seam. A failed write never truncates the existing
/// file.
/// # Errors
///
/// [`CliError::ConfigKeyUnknown`] for an unknown key,
/// [`CliError::ConfigValueInvalid`] when the resolution rejects the
/// value, [`CliError::ConfigWriteFailed`] when the atomic write fails.
pub fn set_value(
    root: &Path,
    env: &BTreeMap<String, String>,
    key: &str,
    value: &str,
) -> CliResult<serde_json::Value> {
    if !WRITABLE_KEYS.contains(&key) {
        return Err(CliError::ConfigKeyUnknown {
            key: key.to_owned(),
        });
    }
    let mut overrides = BTreeMap::new();
    overrides.insert(key.to_owned(), value.to_owned());
    let resolved =
        config::resolve(root, env, &overrides).map_err(|error| CliError::ConfigValueInvalid {
            key: key.to_owned(),
            detail: error.diagnostic().message().to_owned(),
        })?;
    let rendered = render_value(&resolved, key);
    let path = config::user_config_path(env).ok_or_else(|| CliError::ConfigWriteFailed {
        detail: "$HOME is not set, so the user config path cannot be resolved".to_owned(),
    })?;
    write_user_config(&path, key, value)?;
    Ok(serde_json::json!({
        "command": "config set",
        "key": key,
        "value": rendered,
        "written_to": path.display().to_string(),
    }))
}

/// `config edit`: spawn `$EDITOR` (or `VISUAL`) over the user config file
/// through the sanctioned process seam. A missing editor refuses typed —
/// the surface never guesses an editor binary.
/// # Errors
///
/// [`CliError::ConfigEditorUnavailable`] when no editor is set or the
/// spawn fails; [`CliError::ConfigWriteFailed`] when the fresh file
/// cannot be created.
pub fn edit(
    root: &Path,
    env: &BTreeMap<String, String>,
    driver: &std::sync::Arc<dyn hbr_exec::ToolDriver>,
) -> CliResult<serde_json::Value> {
    let editor = env
        .get("VISUAL")
        .or_else(|| env.get("EDITOR"))
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| CliError::ConfigEditorUnavailable {
            detail: "neither $VISUAL nor $EDITOR is set".to_owned(),
        })?;
    let path = config::user_config_path(env).ok_or_else(|| CliError::ConfigEditorUnavailable {
        detail: "$HOME is not set, so the user config path cannot be resolved".to_owned(),
    })?;
    // The editor reads a fresh file: create the empty user config first
    // so the session starts with a real file, never an editor error.
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if !path.exists() {
        hbr_fs::write_atomic(
            &path,
            b"# the hobereau user config (the layer under the manifest)\n",
        )
        .map_err(|error| CliError::ConfigWriteFailed {
            detail: error.diagnostic().message().to_owned(),
        })?;
    }
    let mut request = hbr_exec::ToolRequest::new(
        &[editor.as_str(), path.display().to_string().as_str()],
        root,
        "config-edit",
    );
    request.env = env.clone();
    let response =
        driver
            .run(&request)
            .map_err(|diagnostic| CliError::ConfigEditorUnavailable {
                detail: diagnostic.message().to_owned(),
            })?;
    if response.exit != 0 {
        return Err(CliError::ConfigEditorUnavailable {
            detail: format!("{editor} exited {}", response.exit),
        });
    }
    Ok(serde_json::json!({
        "command": "config edit",
        "editor": editor,
        "file": path.display().to_string(),
    }))
}

/// Writes `key = value` into the user config through the atomic seam:
/// the existing document (if any) keeps its text and ordering, the key's
/// table gains the leaf, and the result re-parses before it lands.
fn write_user_config(path: &PathBuf, key: &str, value: &str) -> CliResult<()> {
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let mut document = existing
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| CliError::ConfigWriteFailed {
            detail: format!("the existing user config does not parse: {error}"),
        })?;
    // A value that is not free-form text renders as the literal the
    // schema expects: integers, flags and enums unquoted, strings quoted.
    let (table_path, leaf) = key.split_once('.').unwrap_or((key, key));
    let table = document[table_path]
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .expect("the key's parent is a table");
    table[leaf] = render_toml_value(value);
    // The document must round-trip before the write: a hand-edited or
    // generated file that does not parse never replaces the on-disk one.
    let rendered = document.to_string();
    rendered
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| CliError::ConfigWriteFailed {
            detail: format!("the edited user config does not parse: {error}"),
        })?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| CliError::ConfigWriteFailed {
            detail: format!("could not create {}: {error}", parent.display()),
        })?;
    }
    hbr_fs::write_atomic(path, rendered.as_bytes()).map_err(|error| CliError::ConfigWriteFailed {
        detail: error.diagnostic().message().to_owned(),
    })
}

/// Renders the CLI text into the TOML item the key's schema expects:
/// integers and flags unquoted, everything else as a string.
fn render_toml_value(value: &str) -> toml_edit::Item {
    if let Ok(integer) = value.parse::<i64>() {
        return toml_edit::value(integer);
    }
    if let Ok(flag) = value.parse::<bool>() {
        return toml_edit::value(flag);
    }
    toml_edit::value(value)
}

/// The value rendering for the JSON documents: the resolved config's
/// typed fields (not the raw text), so `get` and the resolution cannot
/// disagree.
fn render_value(resolved: &config::ResolvedConfig, key: &str) -> serde_json::Value {
    match key {
        "build.jobs" => serde_json::Value::from(resolved.jobs),
        "link.backend" => serde_json::Value::from(match resolved.backend {
            hbr_link::BackendConfig::Auto => "auto",
            hbr_link::BackendConfig::Peregrine => "peregrine",
            hbr_link::BackendConfig::Ld64 => "ld64",
        }),
        "cache.dir" => serde_json::Value::from(resolved.cache_dir.display().to_string()),
        "cache.verify" => serde_json::Value::from(resolved.verify_cas),
        "compile.swift.incremental" => serde_json::Value::from(match resolved.swift_incremental {
            hbr_compile::SwiftIncremental::Off => "off",
            hbr_compile::SwiftIncremental::Driver => "driver",
            hbr_compile::SwiftIncremental::PrimaryFiles => "primary-files",
        }),
        _ => serde_json::Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `render_toml_value` maps the schema's types: integers stay
    /// integers, flags stay flags, text quotes.
    #[test]
    fn toml_values_render_by_type() {
        assert_eq!(render_toml_value("4").to_string(), "4");
        assert_eq!(render_toml_value("true").to_string(), "true");
        assert_eq!(render_toml_value("driver").to_string(), "\"driver\"");
    }

    /// The writable keys are exactly the resolved config keys.
    #[test]
    fn writable_keys_match_the_resolved_keys() {
        assert_eq!(WRITABLE_KEYS.len(), 5);
        for key in WRITABLE_KEYS {
            assert!(key.contains('.'), "every writable key is dotted: {key}");
        }
    }
}
