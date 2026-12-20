//! The layered configuration (HM-20; A.11): defaults < user config <
//! `hobereau.toml` < `hobereau.local.toml` < `HBR_*` env < CLI, with
//! per-key origins (`hobereau config show --origin`), unknown-key
//! warnings with spans and did-you-mean suggestions, a JSON Schema
//! generated from the same key table the typed [`Manifest`] flattens
//! into, and the `schema_version` migration framework.
//!
//! The layers carry the A.11 phase-1 schema (the §7 manifest schema plus
//! the reserved tables). Values from text layers come typed out of
//! [`Manifest::config_entries`]; env and CLI layers carry raw strings
//! that are coerced per the `KNOWN_KEYS` types and fail closed with
//! `HBR-0417`. Unknown keys never abort resolution: they warn (severity
//! Warning, `HBR-0416`) with a span into the layer text — P2 (never
//! silently skip) without P2-as-error for additive files.

use std::collections::BTreeMap;

use hbr_diag::span::Span;
use hbr_diag::{Code, Diagnostic, Severity};
use serde_json::json;

use crate::error::codes;
use crate::error::{ModelError, ModelResult};
use crate::manifest::partial_entries;

/// The configuration schema version this crate implements. Documents may
/// pin `schema_version`; older documents (without the key) are treated
/// as current (the marker was introduced with HM-20).
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// The reserved tables of the phase-1 schema (HM-20 scope). They are
/// observable on the parsed manifest and the JSON Schema, but carry no keys
/// until their owning milestones land (the HM-20 fence). `[unstable]`
/// graduated in HM-125 (its gates landed: `unstable.features` is a known
/// key, the `unstable list` verb answers); the rest stay reserved.
pub const RESERVED_TABLES: [&str; 3] = ["targets", "destinations", "signing"];

/// The canonical layer names, in ascending precedence order (the order
/// of [`config_layers::CANONICAL_LAYERS`]).
pub mod config_layers {
    /// Built-in schema defaults (lowest precedence).
    pub const DEFAULTS: &str = "defaults";
    /// The user config file (`~/.config/hobereau/config.toml`).
    pub const USER: &str = "user";
    /// The repo `hobereau.toml`.
    pub const REPO: &str = "repo";
    /// The gitignored `hobereau.local.toml`.
    pub const LOCAL: &str = "local";
    /// The `HBR_*` environment variables.
    pub const ENV: &str = "env";
    /// The CLI overrides (highest precedence).
    pub const CLI: &str = "cli";

    /// The canonical layer order (A.11: "defaults < user config <
    /// `hobereau.toml` < `hobereau.local.toml` < `HBR_*` env < CLI").
    pub const CANONICAL_LAYERS: [&str; 6] = [DEFAULTS, USER, REPO, LOCAL, ENV, CLI];
}

/// The kind of a known config value, shared by the coercion, the JSON
/// Schema generation and the did-you-mean candidate table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigKind {
    /// A plain string value.
    Text,
    /// A non-negative integer.
    Integer,
    /// A boolean.
    Flag,
    /// A list of strings.
    List,
}

/// One known config key: its dotted name, its kind and the built-in
/// default (`None` for required keys the repo layer must supply). This
/// table is the single source of truth behind the effective map, the
/// JSON Schema (A4) and the did-you-mean suggestions (A3).
struct KeySpec {
    key: &'static str,
    kind: ConfigKind,
    default: Option<&'static str>,
}

const KNOWN_KEYS: [KeySpec; 13] = [
    KeySpec {
        key: "project.name",
        kind: ConfigKind::Text,
        default: None,
    },
    KeySpec {
        key: "project.platforms",
        kind: ConfigKind::List,
        default: None,
    },
    KeySpec {
        key: "project.min_os",
        kind: ConfigKind::Text,
        default: None,
    },
    KeySpec {
        key: "project.bundle_identifier",
        kind: ConfigKind::Text,
        default: None,
    },
    KeySpec {
        key: "toolchain.developer_dir",
        kind: ConfigKind::Text,
        default: None,
    },
    KeySpec {
        key: "link.backend",
        kind: ConfigKind::Text,
        default: Some("auto"),
    },
    KeySpec {
        key: "link.peregrine",
        kind: ConfigKind::Text,
        default: Some(""),
    },
    KeySpec {
        key: "cache.dir",
        kind: ConfigKind::Text,
        default: Some("~/.cache/hobereau"),
    },
    KeySpec {
        key: "cache.verify",
        kind: ConfigKind::Flag,
        default: Some("false"),
    },
    KeySpec {
        key: "build.jobs",
        kind: ConfigKind::Integer,
        default: Some("0"),
    },
    KeySpec {
        key: "macros.trusted",
        kind: ConfigKind::List,
        default: Some(""),
    },
    KeySpec {
        key: "scripts.mode",
        kind: ConfigKind::Text,
        default: Some("deny"),
    },
    KeySpec {
        key: "unstable.features",
        kind: ConfigKind::List,
        default: Some(""),
    },
];

/// The documented `HBR_*` environment mapping (A.11): the variables that
/// map into config keys. `HBR_PGR` and `HBR_CACHE_DIR` predate HM-20
/// (the manifest documented them); the rest follow the
/// `HBR_<SECTION>_<KEY>` rule. Unknown `HBR_*` variables belong to other
/// subsystems and are not config.
const ENV_KEYS: [(&str, &str); 6] = [
    ("HBR_CACHE_DIR", "cache.dir"),
    ("HBR_CACHE_VERIFY", "cache.verify"),
    ("HBR_BUILD_JOBS", "build.jobs"),
    ("HBR_DEVELOPER_DIR", "toolchain.developer_dir"),
    ("HBR_LINK_BACKEND", "link.backend"),
    ("HBR_PGR", "link.peregrine"),
];

/// A configuration value: the typed shape of the phase-1 schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigValue {
    /// A string value.
    Text(String),
    /// An integer value.
    Integer(i64),
    /// A boolean value.
    Flag(bool),
    /// An ordered list of strings.
    List(Vec<String>),
}

impl ConfigValue {
    /// The schema kind of this value.
    #[must_use]
    pub const fn kind(&self) -> ConfigKind {
        match self {
            Self::Text(_) | Self::List(_) => ConfigKind::Text,
            Self::Integer(_) => ConfigKind::Integer,
            Self::Flag(_) => ConfigKind::Flag,
        }
    }
}

impl std::fmt::Display for ConfigValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => formatter.write_str(text),
            Self::Integer(value) => write!(formatter, "{value}"),
            Self::Flag(value) => write!(formatter, "{value}"),
            Self::List(items) => write!(formatter, "{}", items.join(", ")),
        }
    }
}

/// Where an effective value came from: the layer, the source the layer
/// was read from (a path for text layers, the variable name for env
/// layers) and, when the layer carries text, the span of the key bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigOrigin {
    /// The layer the value won in (a [`config_layers`] name).
    pub layer: String,
    /// The layer's source (`"hobereau.toml"`, `"HBR_CACHE_DIR"`, …);
    /// `None` for the defaults and CLI layers.
    pub source: Option<String>,
    /// The span of the key in the layer text (text layers only).
    pub span: Option<Span>,
}

/// One effective entry: the winning value and its origin (HM-20 A2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveEntry {
    /// The winning value.
    pub value: ConfigValue,
    /// Where it came from.
    pub origin: ConfigOrigin,
}

impl EffectiveEntry {
    /// The debug rendering used by `hobereau config show --origin`.
    #[must_use]
    pub fn render_origin(&self) -> String {
        let location = self
            .origin
            .span
            .as_ref()
            .map(|span| format!(" ({})", span.location()))
            .unwrap_or_default();
        format!(
            "{} [{}]{}",
            self.value,
            self.origin.layer,
            match &self.origin.source {
                Some(source) => format!(" {source}{location}"),
                None => location,
            }
        )
    }
}

/// The resolved configuration: every known key that is set anywhere,
/// mapped to its winning value and origin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffectiveConfig {
    entries: BTreeMap<String, EffectiveEntry>,
}

impl EffectiveConfig {
    /// The entry for `key`, when some layer set it.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&EffectiveEntry> {
        self.entries.get(key)
    }

    /// The effective entries, ordered by dotted key.
    pub fn entries(&self) -> impl Iterator<Item = (&String, &EffectiveEntry)> {
        self.entries.iter()
    }

    /// The effective keys, ordered.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }
}

/// A key reference found while scanning a text layer: the dotted key
/// (or section name for headers), its span, and whether the schema
/// knows it.
struct KeyRef {
    name: String,
    span: Span,
    known: bool,
}

/// One layer of the configuration.
struct ConfigLayer {
    name: &'static str,
    source: Option<String>,
    body: LayerBody,
}

/// The parsed or raw values of one layer.
enum LayerBody {
    /// A text layer: the partial document's typed entries plus the
    /// scanned key references (unknown keys warn, never abort).
    Parsed {
        entries: BTreeMap<String, ConfigValue>,
        keys: Vec<KeyRef>,
    },
    /// A raw layer (defaults, env, CLI): dotted key → raw text, plus the
    /// per-key source (`HBR_*` variable names).
    Raw {
        values: BTreeMap<String, String>,
        sources: BTreeMap<String, String>,
    },
}

/// The in-progress layered configuration.
#[derive(Default)]
pub struct LayeredConfig {
    layers: Vec<ConfigLayer>,
}

impl LayeredConfig {
    /// An empty configuration (no layers yet).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes the built-in defaults layer (the schema defaults of the
    pub fn push_defaults_layer(&mut self) {
        let mut values = BTreeMap::new();
        let mut sources = BTreeMap::new();
        for spec in &KNOWN_KEYS {
            if let Some(default) = spec.default {
                values.insert(spec.key.to_owned(), default.to_owned());
                sources.insert(spec.key.to_owned(), "built-in schema default".to_owned());
            }
        }
        self.layers.push(ConfigLayer {
            name: config_layers::DEFAULTS,
            source: None,
            body: LayerBody::Raw { values, sources },
        });
    }

    /// Pushes a text layer parsed from TOML (the user config, repo
    /// `hobereau.toml` and `hobereau.local.toml` layers).
    ///
    /// # Errors
    ///
    /// [`ModelError::Manifest`] (`HBR-0401`) when the text does not
    /// parse or violates the schema; [`ModelError::ConfigInvalidValue`]
    /// (`HBR-0417`) when a reserved table carries content.
    pub fn push_text_layer(
        &mut self,
        name: &str,
        source: Option<&str>,
        text: &str,
    ) -> ModelResult<()> {
        let entries = partial_entries(text)?;
        let file = source.unwrap_or(name);
        self.layers.push(ConfigLayer {
            name: layer_name(name)?,
            source: source.map(ToOwned::to_owned),
            body: LayerBody::Parsed {
                entries,
                keys: scan_keys(text, file),
            },
        });
        Ok(())
    }

    /// Pushes the env layer from an injectable `HBR_*` variable map
    /// (production callers pass the process environment; tests pass
    /// fakes). Only the documented env mapping is config; other `HBR_*`
    /// variables belong to other subsystems and are ignored.
    pub fn push_env_layer(&mut self, env: &BTreeMap<String, String>) {
        let mut values = BTreeMap::new();
        let mut sources = BTreeMap::new();
        for (variable, key) in ENV_KEYS {
            if let Some(value) = env.get(variable) {
                values.insert(key.to_owned(), value.clone());
                sources.insert(key.to_owned(), (*variable).to_owned());
            }
        }
        self.layers.push(ConfigLayer {
            name: config_layers::ENV,
            source: None,
            body: LayerBody::Raw { values, sources },
        });
    }

    /// Pushes the CLI override layer from dotted keys (`cache.dir`).
    pub fn push_cli_layer(&mut self, overrides: &BTreeMap<String, String>) {
        let values = overrides.clone();
        self.layers.push(ConfigLayer {
            name: config_layers::CLI,
            source: None,
            body: LayerBody::Raw {
                values,
                sources: BTreeMap::new(),
            },
        });
    }

    /// Resolves the layered configuration (HM-20 A1/A2/A3): layers are
    /// walked from the highest precedence down and the first layer
    /// carrying a key wins; every effective value reports its origin.
    ///
    /// # Errors
    ///
    /// [`ModelError::ConfigInvalidValue`] (`HBR-0417`) when an env or
    /// CLI value cannot be coerced to the schema type of its key.
    pub fn resolve(&self) -> ModelResult<ConfigResolution> {
        let mut built: BTreeMap<String, EffectiveEntry> = BTreeMap::new();
        for layer in self.layers.iter().rev() {
            match &layer.body {
                LayerBody::Parsed { entries, keys } => {
                    for (key, value) in entries {
                        let span = keys
                            .iter()
                            .find(|key_ref| &key_ref.name == key)
                            .map(|key_ref| key_ref.span.clone());
                        built.entry(key.clone()).or_insert_with(|| EffectiveEntry {
                            value: value.clone(),
                            origin: ConfigOrigin {
                                layer: layer.name.to_owned(),
                                source: layer.source.clone(),
                                span,
                            },
                        });
                    }
                }
                LayerBody::Raw { values, sources } => {
                    for (key, text) in values {
                        let value = coerce(key, text)?;
                        built.entry(key.clone()).or_insert_with(|| EffectiveEntry {
                            value,
                            origin: ConfigOrigin {
                                layer: layer.name.to_owned(),
                                source: sources.get(key).cloned(),
                                span: None,
                            },
                        });
                    }
                }
            }
        }
        Ok(ConfigResolution {
            effective: EffectiveConfig { entries: built },
            warnings: self.warnings(),
        })
    }

    /// The unknown-key and unknown-section warnings of every text layer,
    /// deterministic: layers in ascending precedence, keys in document
    /// order (HM-20 A3).
    fn warnings(&self) -> Vec<Diagnostic> {
        let mut warnings = Vec::new();
        for layer in &self.layers {
            let LayerBody::Parsed { keys, .. } = &layer.body else {
                continue;
            };
            for key_ref in keys {
                if key_ref.known {
                    continue;
                }
                let suggestion = if key_ref.name.contains('.') {
                    did_you_mean(&key_ref.name, KNOWN_KEYS.iter().map(|spec| spec.key))
                } else {
                    did_you_mean(&key_ref.name, RESERVED_TABLES.into_iter().chain(sections()))
                };
                let detail = match &suggestion {
                    Some(candidate) => format!(
                        "{:?} in layer {:?}: did you mean {:?}?",
                        key_ref.name, layer.name, candidate
                    ),
                    None => format!("{:?} in layer {:?}", key_ref.name, layer.name),
                };
                let mut diagnostic = Diagnostic::new(
                    Code::new(codes::CONFIG_UNKNOWN_KEY),
                    format!("unknown config key: {detail}"),
                    "compare the key against the generated JSON schema and the A.11 layer \
                     table; fix or remove the key",
                )
                .with_severity(Severity::Warning)
                .with_label(
                    key_ref.span.clone(),
                    "unknown config key".to_owned(),
                    true,
                );
                if let Some(candidate) = &suggestion {
                    diagnostic = diagnostic.with_note(format!("did you mean {candidate:?}?"));
                }
                warnings.push(diagnostic.with_context("origin", "hbr-model"));
            }
        }
        warnings
    }
}

/// The section names of the phase-1 schema (the did-you-mean candidates
/// for unknown headers). `plugins` is the HM-112 declaration section:
/// the per-plugin tables ride their own parser (hbr-plugin), the config
/// layer only needs to know the section is first-class.
fn sections() -> impl Iterator<Item = &'static str> {
    [
        "project",
        "toolchain",
        "link",
        "cache",
        "build",
        "unstable",
        "plugins",
        "schema_version",
    ]
    .into_iter()
}

/// Maps a caller-supplied layer name to its canonical constant.
fn layer_name(name: &str) -> ModelResult<&'static str> {
    for candidate in config_layers::CANONICAL_LAYERS {
        if candidate == name {
            return Ok(candidate);
        }
    }
    Err(ModelError::ConfigInvalidValue {
        detail: format!(
            "layer name {name:?} is not one of {}",
            config_layers::CANONICAL_LAYERS.join(", ")
        ),
    })
}

/// Coerces a raw env/CLI string to the schema kind of `key`
/// (fail-closed, HM-20 A2).
fn coerce(key: &str, text: &str) -> ModelResult<ConfigValue> {
    let spec = KNOWN_KEYS
        .iter()
        .find(|spec| spec.key == key)
        .ok_or_else(|| ModelError::ConfigInvalidValue {
            detail: format!("the config key {key:?} is not part of the schema"),
        })?;
    let invalid = || ModelError::ConfigInvalidValue {
        detail: format!("{key} = {text:?} does not coerce to the schema type"),
    };
    match spec.kind {
        ConfigKind::Text => Ok(ConfigValue::Text(text.to_owned())),
        ConfigKind::Integer => text
            .parse::<i64>()
            .map(ConfigValue::Integer)
            .map_err(|_| invalid()),
        ConfigKind::Flag => match text {
            "true" => Ok(ConfigValue::Flag(true)),
            "false" => Ok(ConfigValue::Flag(false)),
            _ => Err(invalid()),
        },
        ConfigKind::List => Ok(ConfigValue::List(
            text.split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        )),
    }
}

/// A resolved configuration plus the additive warnings (HM-20 A3).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigResolution {
    /// The winning value and origin per effective key.
    pub effective: EffectiveConfig,
    /// The `HBR-0416` warnings for unknown keys and sections, ordered.
    pub warnings: Vec<Diagnostic>,
}

/// Scans a text layer for its key references (dotted keys and section
/// headers) with 1-based line/column spans. Line-based on purpose: the
/// phase-1 schema has no inline tables, and parse errors already fail
/// closed through [`Manifest::from_toml_str`].
fn scan_keys(text: &str, file: &str) -> Vec<KeyRef> {
    let known_sections = sections().collect::<Vec<_>>();
    let mut refs = Vec::new();
    let mut section: Option<String> = None;
    for (index, line) in text.lines().enumerate() {
        let line_number = u32::try_from(index + 1).expect("line numbers fit u32");
        let trimmed = line.trim_start();
        let column = line.len() - trimmed.len();
        let column = u32::try_from(column + 1).expect("columns fit u32");
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[') {
            let Some(end) = header.find(']') else {
                continue;
            };
            let name = header[..end].trim();
            // `plugins` and every `plugins.<name>` / `plugins.<name>.actions.<name>`
            // sub-table are first-class (HM-112): the per-plugin tables ride
            // hbr-plugin's own parser, the config layer never warns on them.
            let known = known_sections.contains(&name)
                || RESERVED_TABLES.contains(&name)
                || name == "plugins"
                || name.starts_with("plugins.");
            section = Some(name.to_owned());
            refs.push(KeyRef {
                name: name.to_owned(),
                span: Span::new(
                    file,
                    line_number,
                    column,
                    line_number,
                    column + len_u32(name.len()) + 2,
                ),
                known,
            });
            continue;
        }
        let Some(equals) = trimmed.find('=') else {
            continue;
        };
        let key = trimmed[..equals].trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            continue;
        }
        let name = match &section {
            Some(section) => format!("{section}.{key}"),
            None => key.to_owned(),
        };
        let known = KNOWN_KEYS.iter().any(|spec| spec.key == name)
            || (section.is_none() && key == "schema_version")
            || section
                .as_deref()
                .is_some_and(|section| section == "plugins" || section.starts_with("plugins."));
        refs.push(KeyRef {
            name,
            span: Span::new(
                file,
                line_number,
                column,
                line_number,
                column + len_u32(key.len()),
            ),
            known,
        });
    }
    refs
}

/// `usize` byte length as a `u32` span coordinate (saturating: a
/// document line longer than `u32::MAX` columns is not a thing).
fn len_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// The best did-you-mean candidate within edit distance 3 (`None` when
/// nothing is close).
fn did_you_mean(
    candidate: &str,
    options: impl Iterator<Item = &'static str>,
) -> Option<&'static str> {
    let mut best: Option<(usize, &str)> = None;
    for option in options {
        let distance = edit_distance(candidate, option);
        if distance <= 3 && best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, option));
        }
    }
    best.map(|(_, option)| option)
}

/// The Levenshtein edit distance of two strings.
fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (i, left_ch) in left.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, right_ch) in right.iter().enumerate() {
            let substitute = previous + usize::from(left_ch != right_ch);
            previous = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(previous + 1);
        }
    }
    row[right.len()]
}

/// The JSON Schema of the phase-1 configuration (HM-20 A4), generated
/// from the known-key table that also drives the effective map and
/// the typed `Manifest::config_entries` bridge — the drift test pins
/// the two against each other and against the committed golden.
#[must_use]
pub fn config_json_schema() -> serde_json::Value {
    let key_schema = |spec: &KeySpec| match spec.kind {
        ConfigKind::Text => json!({"type": "string"}),
        ConfigKind::Integer => json!({"type": "integer", "minimum": 0}),
        ConfigKind::Flag => json!({"type": "boolean"}),
        ConfigKind::List => json!({"type": "array", "items": {"type": "string"}}),
    };
    let section = |name: &str, required: &[&str]| {
        let mut properties = serde_json::Map::new();
        let mut required_keys = Vec::new();
        for spec in &KNOWN_KEYS {
            let Some((section_name, key)) = spec.key.split_once('.') else {
                continue;
            };
            if section_name != name {
                continue;
            }
            properties.insert(key.to_owned(), key_schema(spec));
            if required.contains(&key) {
                required_keys.push(json!(key));
            }
        }
        json!({
            "type": "object",
            "properties": properties,
            "required": required_keys,
            "additionalProperties": false,
        })
    };
    let reserved = || {
        json!({
            "type": "object",
            "maxProperties": 0,
            "description": "reserved for a later milestone; carries no keys yet",
        })
    };
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "hobereau configuration (schema v1)",
        "type": "object",
        "properties": {
            "schema_version": {"type": "integer", "const": CONFIG_SCHEMA_VERSION},
            "project": section(
                "project",
                &["name", "platforms", "min_os"],
            ),
            "toolchain": section("toolchain", &[]),
            "link": section("link", &[]),
            "cache": section("cache", &[]),
            "build": section("build", &[]),
            "macros": section("macros", &[]),
            "scripts": section("scripts", &[]),
            // The HM-112 plugin declarations: per-plugin objects with
            // url, digest, capabilities and actions sub-tables — parsed
            // by hbr-plugin, open here (the schema documents the shape
            // without enumerating user-chosen plugin names).
            "plugins": json!({
                "type": "object",
                "description": "out-of-process plugin declarations (HM-112): one object \
                               per plugin with url (local path or file://), the pinned \
                               BLAKE3 digest, the granted capabilities and the \
                               actions.<name> sub-tables",
                "additionalProperties": {
                    "type": "object",
                    "properties": {
                        "url": {"type": "string"},
                        "digest": {"type": "string"},
                        "capabilities": {"type": "array", "items": {"type": "string"}},
                        "actions": {"type": "object"}
                    },
                    "required": ["url", "digest"],
                },
            }),
            "targets": reserved(),
            "destinations": reserved(),
            "signing": reserved(),
            "unstable": reserved(),
        },
        "additionalProperties": false,
    })
}

/// The dotted value keys the generated schema describes (drift-test
/// helper for HM-20 A4): every section property except the
/// `schema_version` marker and the reserved tables.
///
/// # Panics
///
/// Never in practice: the schema is built by [`config_json_schema`] from
/// plain objects.
#[must_use]
pub fn schema_config_keys(schema: &serde_json::Value) -> Vec<String> {
    let mut keys = Vec::new();
    let Some(properties) = schema.get("properties").and_then(|value| value.as_object()) else {
        return keys;
    };
    for (section, body) in properties {
        if section == "schema_version" || RESERVED_TABLES.contains(&section.as_str()) {
            continue;
        }
        let Some(section_properties) = body.get("properties").and_then(|value| value.as_object())
        else {
            continue;
        };
        for key in section_properties.keys() {
            keys.push(format!("{section}.{key}"));
        }
    }
    keys.sort();
    keys
}

/// One registered migration step between schema versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationStep {
    /// The version the step migrates from.
    pub from_version: u32,
    /// The version the step migrates to.
    pub to_version: u32,
    /// The human summary of the step.
    pub summary: &'static str,
    /// The key-level changes the step applies.
    pub changes: Vec<MigrationChange>,
}

impl MigrationStep {
    /// The rendered step with its key-level diff (`config migrate`
    /// output; HM-20 scope: "config migrate shows a diff").
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = format!(
            "schema v{} -> v{}: {}\n",
            self.from_version, self.to_version, self.summary
        );
        for change in &self.changes {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("  {}\n", change.render()));
        }
        out
    }
}

/// One key-level change of a migration step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationChange {
    /// The kind of change and the keys involved.
    pub kind: ChangeKind,
}

impl MigrationChange {
    /// The diff rendering of the change.
    #[must_use]
    pub fn render(&self) -> String {
        self.kind.render()
    }
}

/// One key-level change of a migration step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// The key is new in the target version.
    Added {
        /// The new key.
        key: String,
    },
    /// The key moved.
    Renamed {
        /// The old key.
        from: String,
        /// The new key.
        to: String,
    },
    /// The key no longer exists.
    Removed {
        /// The old key.
        key: String,
    },
}

impl ChangeKind {
    /// The diff rendering of the change.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Self::Added { key } => format!("add {key}"),
            Self::Renamed { from, to } => format!("rename {from} -> {to}"),
            Self::Removed { key } => format!("remove {key}"),
        }
    }
}

/// The result of [`migrate_config`]: the versions involved, the steps to
/// apply, and the rendered diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    /// The document's schema version.
    pub from_version: u32,
    /// The version this build implements ([`CONFIG_SCHEMA_VERSION`]).
    pub to_version: u32,
    /// The registered steps between the two versions (none yet: v1 is
    /// the first schema).
    pub steps: Vec<MigrationStep>,
}

impl MigrationReport {
    /// The diff rendering (`config migrate` shows this).
    #[must_use]
    pub fn render_diff(&self) -> String {
        if self.steps.is_empty() {
            return format!(
                "no migration needed: the document is at schema v{} and this build \
                 implements v{}",
                self.from_version, self.to_version
            );
        }
        self.steps
            .iter()
            .map(MigrationStep::render)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Reads `schema_version` from a configuration document and reports the
/// migration to [`CONFIG_SCHEMA_VERSION`] (HM-20 scope: "`schema_version`
/// with a migration framework"). Documents without the marker are v1
/// (the marker postdates the schema).
///
/// # Errors
///
/// [`ModelError::ConfigSchemaVersion`] (`HBR-0418`) when the document is
/// newer than this build implements; [`ModelError::Manifest`] when the
/// TOML does not parse.
pub fn migrate_config(text: &str) -> ModelResult<MigrationReport> {
    let table: toml::Table = toml::from_str(text).map_err(|error| ModelError::Manifest {
        detail: format!("TOML parse failed: {error}"),
    })?;
    let from_version = match table.get("schema_version") {
        None => CONFIG_SCHEMA_VERSION,
        Some(value) => {
            let version = value
                .as_integer()
                .ok_or_else(|| ModelError::ConfigSchemaVersion {
                    detail: "schema_version must be an integer".to_owned(),
                })?;
            let version = u32::try_from(version).map_err(|_| ModelError::ConfigSchemaVersion {
                detail: format!("schema_version {version} is negative"),
            })?;
            if version > CONFIG_SCHEMA_VERSION {
                return Err(ModelError::ConfigSchemaVersion {
                    detail: format!(
                        "the document is at schema v{version} but this build implements v{CONFIG_SCHEMA_VERSION}"
                    ),
                });
            }
            version
        }
    };
    // The registered steps live here (append-only, like the diagnostic
    // registry); no historical versions exist yet, so the table is empty
    // and documents are current.
    let steps: Vec<MigrationStep> = Vec::new();
    Ok(MigrationReport {
        from_version,
        to_version: CONFIG_SCHEMA_VERSION,
        steps: steps
            .into_iter()
            .filter(|step| step.from_version >= from_version)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distance_is_levenshtein() {
        assert_eq!(edit_distance("jobz", "build.jobs"), 7);
        assert_eq!(edit_distance("build.jobz", "build.jobs"), 1);
        assert_eq!(edit_distance("siginng", "signing"), 2);
        assert_eq!(edit_distance("", "abc"), 3);
    }

    #[test]
    fn did_you_mean_prefers_the_closest_option() {
        let options = ["build.jobs", "build.journal"];
        assert_eq!(
            did_you_mean("build.jobz", options.into_iter()),
            Some("build.jobs")
        );
        assert_eq!(did_you_mean("totally-unrelated", options.into_iter()), None);
    }

    #[test]
    fn scan_keys_spans_the_document() {
        let keys = scan_keys("[build]\njobz = 4\n", "hobereau.toml");
        assert_eq!(keys.len(), 2);
        assert!(keys[0].known, "the build section header is a known section");
        assert_eq!(keys[0].name, "build");
        assert_eq!(keys[1].name, "build.jobz");
        assert!(!keys[1].known, "jobz is not a schema key");
        assert_eq!(keys[1].span.start.line, 2);
        assert_eq!(keys[1].span.start.column, 1);
        assert_eq!(keys[1].span.end.column, 5);
    }

    #[test]
    fn coercion_covers_every_kind() {
        assert_eq!(
            coerce("build.jobs", "8").expect("integer"),
            ConfigValue::Integer(8)
        );
        assert_eq!(
            coerce("cache.verify", "true").expect("flag"),
            ConfigValue::Flag(true)
        );
        assert_eq!(
            coerce("project.platforms", "macos, ios").expect("list"),
            ConfigValue::List(vec!["macos".to_owned(), "ios".to_owned()])
        );
        assert!(coerce("build.jobs", "many").is_err());
        assert!(coerce("cache.verify", "TRUE").is_err());
    }

    #[test]
    fn the_schema_is_object_shaped_and_reserved_tables_are_closed() {
        let schema = config_json_schema();
        assert_eq!(schema["properties"]["build"]["type"], "object");
        assert_eq!(
            schema["properties"]["build"]["properties"]["jobs"]["type"],
            "integer"
        );
        assert_eq!(schema["properties"]["signing"]["maxProperties"], 0);
        assert_eq!(schema["additionalProperties"], false);
    }
}
