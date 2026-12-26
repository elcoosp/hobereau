//! The `compile_commands.json` export for clangd ("hobereau compdb",
//! HM-106 A4): one entry per C-family TU of the real target table, each
//! argv the REAL `clang_compile_argv` output with the tokens resolved,
//! validated against the compilation-database shape before it lands.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::BspError;
use crate::session::{BspSession, BspSessionConfig};

/// One compilation-database entry (the clangd shape: `directory`, `file`,
/// `arguments`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompdbEntry {
    /// The working directory the arguments run in (the workspace root).
    #[serde(default)]
    pub directory: PathBuf,
    /// The source file (absolute).
    #[serde(default)]
    pub file: PathBuf,
    /// The compile argv (the real factory output, tokens resolved).
    #[serde(default)]
    pub arguments: Vec<String>,
}

/// Exports the compilation database over the config's workspace: every
/// C-family TU (`.c`, `.cc`, `.cpp`, `.cxx`, `.m`, `.mm`) of every target
/// gets one entry whose argv is the real clang factory's output.
///
/// # Errors
///
/// [`BspError::WorkspaceUnsupported`] when the workspace does not lower;
/// [`BspError::TargetUnknown`] never (the export iterates the table);
/// [`BspError::OptionsPlanFailed`] when a TU's synthesis refuses.
pub fn export_compdb(config: &BspSessionConfig) -> crate::error::BspResult<Vec<CompdbEntry>> {
    let mut session = BspSession::open(config)?;
    let table = session.workspace_build_targets();
    let mut entries = Vec::new();
    for target in &table.targets {
        // The real sources listing (the same seam `buildTarget/sources`
        // serves); compdb rides the public session API, never a mirror
        // table.
        let listed = session.sources(&crate::proto::SourcesParams {
            targets: vec![target.id.clone()],
        })?;
        for item in &listed.items {
            for document in &item.sources {
                let uri = &document.uri;
                let Some(path) = uri.strip_prefix("file://") else {
                    continue;
                };
                let relative = Path::new(path)
                    .strip_prefix(&config.workspace_root)
                    .map_or_else(
                        |_| path.to_owned(),
                        |rest| rest.to_string_lossy().to_string(),
                    );
                if hbr_compile::source_language(&relative).is_none() {
                    continue;
                }
                let typed = crate::proto::SourceKitOptionsParams {
                    text_document: crate::proto::TextDocument {
                        uri: uri.clone(),
                        kind: None,
                        generate: None,
                    },
                    target: target.id.clone(),
                };
                let options = session.source_kit_options(&typed)?;
                entries.push(CompdbEntry {
                    directory: config.workspace_root.clone(),
                    file: config.workspace_root.join(&relative),
                    arguments: options.compiler_arguments,
                });
            }
        }
    }
    entries.sort_by(|left, right| left.file.cmp(&right.file));
    Ok(entries)
}

/// Validates a compilation-database document: a JSON array of objects
/// each carrying `directory`, `file` and (arguments or command) — the
/// clangd contract.
///
/// # Errors
///
/// [`BspError::CompdbInvalid`] naming the first offending entry.
pub fn validate_compdb(document: &serde_json::Value) -> crate::error::BspResult<()> {
    let entries = document.as_array().ok_or_else(|| BspError::CompdbInvalid {
        detail: String::from("the document is not an array"),
    })?;
    for (index, entry) in entries.iter().enumerate() {
        let object = entry.as_object().ok_or_else(|| BspError::CompdbInvalid {
            detail: format!("entry {index} is not an object"),
        })?;
        for key in ["directory", "file"] {
            if !object.contains_key(key) {
                return Err(BspError::CompdbInvalid {
                    detail: format!("entry {index} carries no {key}"),
                });
            }
        }
        let has_arguments = object
            .get("arguments")
            .is_some_and(serde_json::Value::is_array);
        let has_command = object
            .get("command")
            .is_some_and(serde_json::Value::is_string);
        if !has_arguments && !has_command {
            return Err(BspError::CompdbInvalid {
                detail: format!("entry {index} carries neither arguments nor command"),
            });
        }
    }
    Ok(())
}

/// Writes the database to `path` (atomically) after validating the
/// document — the `hobereau compdb` landing seam.
///
/// # Errors
///
/// [`BspError::CompdbInvalid`] when validation refuses;
/// [`BspError::DiscoveryWriteFailed`] when the write fails.
pub fn write_compdb(config: &BspSessionConfig, path: &Path) -> crate::error::BspResult<PathBuf> {
    let entries = export_compdb(config)?;
    let document = serde_json::to_value(&entries).map_err(|error| BspError::CompdbInvalid {
        detail: error.to_string(),
    })?;
    validate_compdb(&document)?;
    let bytes = serde_json::to_vec_pretty(&document).map_err(|error| BspError::CompdbInvalid {
        detail: error.to_string(),
    })?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| BspError::DiscoveryWriteFailed {
            detail: format!("the output directory does not create ({error})"),
        })?;
    }
    hbr_fs::write_atomic(path, &bytes).map_err(|error| BspError::DiscoveryWriteFailed {
        detail: error.diagnostic().message().to_owned(),
    })?;
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A malformed database refuses typed: not an array, a non-object
    /// entry, an entry without the required keys, or wrong value types.
    #[test]
    fn validation_refuses_malformed_documents() {
        for document in [
            serde_json::json!({}),
            serde_json::json!([1]),
            serde_json::json!(["a.c"]),
            serde_json::json!([{"directory": "/x"}]),
            serde_json::json!([{"file": "a.c"}]),
            serde_json::json!([{"directory": "/x", "file": "a.c", "arguments": "clang"}]),
            serde_json::json!([{"directory": "/x", "file": "a.c", "command": 5}]),
            serde_json::json!([{"directory": "/x", "file": "a.c"}]),
        ] {
            let error = validate_compdb(&document).expect_err("malformed document refused");
            assert!(matches!(error, BspError::CompdbInvalid { .. }));
            assert_eq!(error.diagnostic().code().raw(), 2107);
        }
        let good = serde_json::json!([{
            "directory": "/x",
            "file": "/x/a.c",
            "arguments": ["clang", "-c", "a.c"]
        }]);
        assert!(validate_compdb(&good).is_ok());
        let command_form = serde_json::json!([{
            "directory": "/x",
            "file": "/x/a.c",
            "command": "clang -c a.c"
        }]);
        assert!(validate_compdb(&command_form).is_ok());
        assert!(
            validate_compdb(&serde_json::json!([])).is_ok(),
            "an empty array is a valid database"
        );
    }
}
