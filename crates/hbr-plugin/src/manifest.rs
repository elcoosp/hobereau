//! Plugin declarations: the `[plugins.*]` tables of `hobereau.toml`
//! (HM-112 Scope: "declared in hobereau.toml with a pinned digest;
//! … no auto-download; plugin add url@digest").
//!
//! One table per plugin:
//!
//! ```toml
//! [plugins.linter]
//! url = "tools/lint-plugin"          # local path or file:// url only
//! digest = "9f2c…"                   # the pinned BLAKE3 digest (64 hex)
//! capabilities = ["lint"]            # the granted capability words
//!
//! [plugins.linter.actions.lint-swift]
//! capability = "lint"
//! inputs = ["Sources/App.swift"]     # repo-relative declared inputs
//! outputs = ["build/lint-report.json"]
//! ```
//!
//! Parsing is fail-closed (every refusal typed, §8): a declaration
//! without a digest never runs ([`PluginError::DigestRequired`]), a
//! remote url refuses ([`PluginError::UrlRefused`] — hobereau never
//! auto-downloads), an unknown capability word or a duplicate name
//! refuses ([`PluginError::ManifestInvalid`]). The declared digest
//! accepts the bare 64-hex form and the `blake3:`-prefixed form; both
//! normalize to the bare hex.

use std::path::{Path, PathBuf};

use crate::error::{PluginError, PluginResult};

/// A capability a plugin may be granted (HM-112 Scope: "capabilities:
/// resource.compile, codegen, lint, validate, settings.provide"). The
/// grant list in `hobereau.toml` is the user-side trust decision; the
/// host refuses an action whose capability the declaration does not
/// grant (`HBR-2204`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capability {
    /// Resource compilation delegated to the plugin (the actool-class
    /// closed tools; HM-73's delegate seam).
    ResourceCompile,
    /// Code generation into the worktree's build tree.
    Codegen,
    /// Lint passes over declared sources.
    Lint,
    /// Validation passes (report-only, no outputs required).
    Validate,
    /// Settings provision: the plugin contributes build settings.
    SettingsProvide,
}

impl Capability {
    /// Parses a capability word (the wire and manifest spelling).
    ///
    /// # Errors
    ///
    /// [`PluginError::ManifestInvalid`] for a word outside the five
    /// documented capabilities.
    pub fn parse(word: &str) -> PluginResult<Self> {
        match word {
            "resource.compile" => Ok(Capability::ResourceCompile),
            "codegen" => Ok(Capability::Codegen),
            "lint" => Ok(Capability::Lint),
            "validate" => Ok(Capability::Validate),
            "settings.provide" => Ok(Capability::SettingsProvide),
            other => Err(PluginError::ManifestInvalid {
                detail: format!(
                    "unknown capability {other:?}; the documented capabilities are \
                     resource.compile, codegen, lint, validate, settings.provide"
                ),
            }),
        }
    }

    /// The capability's word (the wire and manifest spelling).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::ResourceCompile => "resource.compile",
            Capability::Codegen => "codegen",
            Capability::Lint => "lint",
            Capability::Validate => "validate",
            Capability::SettingsProvide => "settings.provide",
        }
    }
}

/// One plugin-defined action: the unit a graph node wraps
/// ([`crate::GraphPluginAction`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginActionSpec {
    /// The action name (`actions.<name>` in the declaration; graph-unique
    /// per plugin).
    pub name: String,
    /// The capability the action needs (must be granted).
    pub capability: Capability,
    /// The declared input paths, repo-relative.
    pub inputs: Vec<String>,
    /// The declared output paths, repo-relative.
    pub outputs: Vec<String>,
}

/// One plugin declaration: the executable, its pinned digest, the
/// granted capabilities and the actions it defines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDeclaration {
    /// The plugin's name (the `[plugins.<name>]` table key).
    pub name: String,
    /// The executable's local path (repo-relative or absolute) or
    /// `file://` url. Remote urls refuse at parse time — hobereau never
    /// auto-downloads.
    pub url: String,
    /// The pinned BLAKE3 digest hex (64 lowercase hex; a
    /// `blake3:`-prefixed value normalizes to the bare hex).
    pub digest: String,
    /// The granted capability words.
    pub capabilities: Vec<Capability>,
    /// The actions the plugin defines, in declaration order.
    pub actions: Vec<PluginActionSpec>,
}

impl PluginDeclaration {
    /// Parses every `[plugins.*]` table of a `hobereau.toml` document
    /// into declarations, sorted by name (deterministic). Sections that
    /// are not `[plugins.*]` are ignored — the document is the project
    /// manifest, plugins ride their own tables.
    ///
    /// # Errors
    ///
    /// [`PluginError::ManifestInvalid`] for a malformed table, an
    /// unknown capability word or a duplicate plugin name,
    /// [`PluginError::UrlRefused`] for a remote url,
    /// [`PluginError::DigestRequired`] for a declaration without a
    /// digest, [`PluginError::InputUnreadable`] is not raised here (the
    /// key builder raises it when inputs hash).
    pub fn parse_toml(text: &str) -> PluginResult<Vec<Self>> {
        let value: toml::Value =
            toml::from_str(text).map_err(|error| PluginError::ManifestInvalid {
                detail: format!("the document does not parse as TOML: {error}"),
            })?;
        let Some(plugins) = value.get("plugins").and_then(|plugins| plugins.as_table()) else {
            return Ok(Vec::new());
        };
        let mut declarations = Vec::new();
        for (name, table) in plugins {
            let Some(table) = table.as_table() else {
                return Err(PluginError::ManifestInvalid {
                    detail: format!("plugin {name:?} is not a table"),
                });
            };
            declarations.push(Self::parse_one(name, table)?);
        }
        declarations.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(declarations)
    }

    /// Parses one `[plugins.<name>]` table.
    fn parse_one(name: &str, table: &toml::value::Table) -> PluginResult<Self> {
        if !plugin_name_valid(name) {
            return Err(PluginError::ManifestInvalid {
                detail: format!(
                    "plugin name {name:?} is empty or carries characters outside \
                                 ascii letters, digits, `-` and `_`"
                ),
            });
        }
        let url = table
            .get("url")
            .and_then(|value| value.as_str())
            .ok_or_else(|| PluginError::ManifestInvalid {
                detail: format!("plugin {name:?} declares no url"),
            })?
            .to_owned();
        Self::check_url(name, &url)?;

        let digest = table
            .get("digest")
            .and_then(|value| value.as_str())
            .map(str::to_owned)
            .ok_or_else(|| PluginError::DigestRequired {
                plugin: name.to_owned(),
            })?;
        let digest = normalize_digest(name, &digest)?;

        let mut capabilities = Vec::new();
        for word in table
            .get("capabilities")
            .and_then(|value| value.as_array())
            .map_or_else(Vec::new, |items| {
                items
                    .iter()
                    .filter_map(|value| value.as_str())
                    .collect::<Vec<_>>()
            })
        {
            capabilities.push(Capability::parse(word)?);
        }

        let mut actions = Vec::new();
        if let Some(action_tables) = table.get("actions").and_then(|value| value.as_table()) {
            for (action_name, action_table) in action_tables {
                let Some(action_table) = action_table.as_table() else {
                    return Err(PluginError::ManifestInvalid {
                        detail: format!("action {action_name:?} of plugin {name:?} is not a table"),
                    });
                };
                actions.push(Self::parse_action(name, action_name, action_table)?);
            }
            actions.sort_by(|left, right| left.name.cmp(&right.name));
        }

        Ok(PluginDeclaration {
            name: name.to_owned(),
            url,
            digest,
            capabilities,
            actions,
        })
    }

    /// Parses one `actions.<name>` sub-table.
    fn parse_action(
        plugin: &str,
        name: &str,
        table: &toml::value::Table,
    ) -> PluginResult<PluginActionSpec> {
        let capability_word = table
            .get("capability")
            .and_then(|value| value.as_str())
            .ok_or_else(|| PluginError::ManifestInvalid {
                detail: format!("action {name:?} of plugin {plugin:?} declares no capability"),
            })?;
        let capability = Capability::parse(capability_word)?;
        let strings = |key: &str| -> Vec<String> {
            table
                .get(key)
                .and_then(|value| value.as_array())
                .map_or_else(Vec::new, |items| {
                    items
                        .iter()
                        .filter_map(|value| value.as_str())
                        .map(str::to_owned)
                        .collect()
                })
        };
        Ok(PluginActionSpec {
            name: name.to_owned(),
            capability,
            inputs: strings("inputs"),
            outputs: strings("outputs"),
        })
    }

    /// The no-auto-download fence: only local paths and `file://` urls
    /// are declarations; a scheme-carrying url refuses (`HBR-2205`).
    fn check_url(plugin: &str, url: &str) -> PluginResult<()> {
        if let Some(scheme_end) = url.find("://") {
            let scheme = &url[..scheme_end];
            if scheme != "file" {
                return Err(PluginError::UrlRefused {
                    plugin: plugin.to_owned(),
                    url: url.to_owned(),
                });
            }
        }
        Ok(())
    }

    /// Resolves the executable's path against the worktree root: a
    /// `file://` url strips the scheme, a repo-relative path rides the
    /// root, an absolute path rides verbatim.
    #[must_use]
    pub fn binary_path(&self, root: &Path) -> PathBuf {
        if let Some(rest) = self.url.strip_prefix("file://") {
            let path = PathBuf::from(rest);
            return if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
        }
        let path = PathBuf::from(&self.url);
        if path.is_absolute() {
            path
        } else {
            root.join(path)
        }
    }
}

/// The plugin-name vocabulary the `[plugins.<name>]` table key must
/// satisfy: non-empty ascii letters, digits, `-` and `_` (the same
/// charset graph action ids key on).
#[must_use]
pub fn plugin_name_valid(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// Normalizes a pinned digest: a `blake3:` prefix strips; the rest must
/// be 64 lowercase hex digits (the BLAKE3 hex shape `hbr_fs::Digest`
/// renders).
fn normalize_digest(plugin: &str, digest: &str) -> PluginResult<String> {
    let bare = digest.strip_prefix("blake3:").unwrap_or(digest);
    if bare.len() == 64 && bare.chars().all(|ch| ch.is_ascii_hexdigit()) {
        Ok(bare.to_ascii_lowercase())
    } else {
        Err(PluginError::ManifestInvalid {
            detail: format!(
                "plugin {plugin:?} pins digest {digest:?}, which is not a 64-hex BLAKE3 digest"
            ),
        })
    }
}
