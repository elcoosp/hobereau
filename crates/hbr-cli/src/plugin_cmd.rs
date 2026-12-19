//! The `plugin` command (HM-112, A.11 v0.8): `plugin add <url>@<digest>`
//! writes the digest-pinned declaration into `hobereau.toml` — never a
//! download (the url is a local path the user vendored; remote schemes
//! refuse typed, `HBR-2205`) — and `plugin list` prints the declared
//! plugins as the `plugin-list-v1` document.
//!
//! The add path is fail-closed end to end: the binary must exist, its
//! actual BLAKE3 digest must equal the pinned one (the user computed it
//! themselves — hobereau never fetches, `HBR-2202` on mismatch), and a
//! re-declared name refuses (`HBR-2201`).

use std::path::Path;

use hbr_fs::Digest;
use hbr_plugin::{PluginDeclaration, PluginError, plugin_name_valid};
use serde_json::json;

use crate::error::{CliError, CliResult};

/// The `plugin add <url>@<digest>` verb: verifies the pin, appends the
/// `[plugins.<name>]` table and answers the `plugin-add-v1` document.
///
/// # Errors
///
/// [`CliError::Usage`] for a spec without the `@` separator,
/// [`CliError::Failure`] carrying the typed `hbr-plugin` diagnostic for
/// a remote url (`HBR-2205`), a digest mismatch (`HBR-2202`), an
/// already-declared name or a malformed digest (`HBR-2201`), and for an
/// unreadable manifest.
pub fn plugin_add_command(
    root: &Path,
    spec: &str,
    name: Option<String>,
) -> CliResult<serde_json::Value> {
    let (url, digest) = split_spec(spec)?;

    // The no-auto-download fence: only local paths and file:// urls.
    let plugin_name = name.unwrap_or_else(|| default_name(&url));
    if url.contains("://") && !url.starts_with("file://") {
        return Err(CliError::Failure(
            PluginError::UrlRefused {
                plugin: plugin_name.clone(),
                url: url.clone(),
            }
            .diagnostic(),
        ));
    }

    // The pin must match the audited bytes, fail closed.
    let binary = declaration_path(&url, root);
    let actual = Digest::of_file(&binary).map_err(|error| {
        CliError::Failure(
            PluginError::DigestMismatch {
                plugin: plugin_name.clone(),
                expected: digest.clone(),
                actual: format!("unreadable ({error})"),
            }
            .diagnostic(),
        )
    })?;
    let actual_hex = actual.to_hex();
    if actual_hex != digest {
        return Err(CliError::Failure(
            PluginError::DigestMismatch {
                plugin: plugin_name.clone(),
                expected: digest.clone(),
                actual: actual_hex.clone(),
            }
            .diagnostic(),
        ));
    }

    // The manifest text: `plugin add` operates on the repo's manifest
    // (the pipeline stage requires it too); a missing manifest is the
    // typed `HBR-0901` shape, never a silently created one.
    let manifest = root.join("hobereau.toml");
    let existing =
        std::fs::read_to_string(&manifest).map_err(|error| CliError::ManifestInvalid {
            detail: format!("could not read {}: {error}", manifest.display()),
        })?;
    let declared = PluginDeclaration::parse_toml(&existing)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    if declared
        .iter()
        .any(|declaration| declaration.name == plugin_name)
    {
        return Err(CliError::Failure(
            PluginError::ManifestInvalid {
                detail: format!(
                    "plugin {plugin_name:?} is already declared; edit the existing \
                                 [plugins.{plugin_name}] table instead of re-adding it"
                ),
            }
            .diagnostic(),
        ));
    }

    // The declaration rides the append-only contract: one new table,
    // existing bytes untouched (the atomic write, never a rewrite).
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let _ = std::fmt::Write::write_fmt(
        &mut text,
        format_args!(
            "\n[plugins.{plugin_name}]\nurl = \"{url}\"\ndigest = \"{digest}\"\ncapabilities = []\n"
        ),
    );
    hbr_fs::write_atomic(&manifest, text.as_bytes()).map_err(|error| {
        CliError::ManifestInvalid {
            detail: format!("could not write {}: {error}", manifest.display()),
        }
    })?;

    Ok(json!({
        "schema": "plugin-add-v1",
        "plugin": plugin_name,
        "url": url,
        "digest": digest,
        "manifest": "hobereau.toml",
    }))
}

/// The `plugin list` verb: the `plugin-list-v1` document over the
/// parsed `[plugins.*]` tables (an absent manifest lists nothing).
///
/// # Errors
///
/// [`CliError::ManifestInvalid`] when the manifest is unreadable,
/// [`CliError::Failure`] carrying the typed declaration diagnostic when
/// a table violates the shape.
pub fn plugin_list_command(root: &Path) -> CliResult<serde_json::Value> {
    let manifest = root.join("hobereau.toml");
    let existing =
        std::fs::read_to_string(&manifest).map_err(|error| CliError::ManifestInvalid {
            detail: format!("could not read {}: {error}", manifest.display()),
        })?;
    let declared = PluginDeclaration::parse_toml(&existing)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    let plugins: Vec<serde_json::Value> = declared
        .iter()
        .map(|declaration| {
            json!({
                "name": declaration.name,
                "url": declaration.url,
                "digest": declaration.digest,
                "capabilities": declaration
                    .capabilities
                    .iter()
                    .map(|capability| capability.as_str())
                    .collect::<Vec<_>>(),
                "actions": declaration
                    .actions
                    .iter()
                    .map(|action| {
                        json!({
                            "name": action.name,
                            "capability": action.capability.as_str(),
                            "inputs": action.inputs,
                            "outputs": action.outputs,
                        })
                    })
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "schema": "plugin-list-v1",
        "plugins": plugins,
    }))
}

/// Splits `url@digest` on the LAST `@` (a file path may contain `@`); a
/// missing separator is a usage error.
fn split_spec(spec: &str) -> CliResult<(String, String)> {
    let Some(index) = spec.rfind('@') else {
        return Err(CliError::Usage {
            detail: format!(
                "plugin add expects <url>@<digest>, got {spec:?} — the digest is the \
                 BLAKE3 hex of the audited binary"
            ),
        });
    };
    let url = spec[..index].to_owned();
    let digest_text = spec[index + 1..].to_owned();
    let digest = digest_text
        .strip_prefix("blake3:")
        .unwrap_or(&digest_text)
        .to_ascii_lowercase();
    if digest.len() != 64 || !digest.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(CliError::Failure(
            PluginError::ManifestInvalid {
                detail: format!("the pinned digest {digest_text:?} is not a 64-hex BLAKE3 digest"),
            }
            .diagnostic(),
        ));
    }
    Ok((url, digest))
}

/// The default plugin name: the binary's file stem (kebab-validated).
fn default_name(url: &str) -> String {
    let path = Path::new(url.strip_prefix("file://").unwrap_or(url));
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    if plugin_name_valid(&stem) {
        stem
    } else {
        // A stem outside the vocabulary (unicode, dots): collapse to the
        // honest fallback the user renames with --name.
        "plugin".to_owned()
    }
}

/// Resolves a declared url against the root (the same rule
/// [`PluginDeclaration::binary_path`] applies).
fn declaration_path(url: &str, root: &Path) -> std::path::PathBuf {
    if let Some(rest) = url.strip_prefix("file://") {
        let path = std::path::PathBuf::from(rest);
        return if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
    }
    let path = std::path::PathBuf::from(url);
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}
