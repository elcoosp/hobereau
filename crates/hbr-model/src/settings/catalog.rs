//! The settings catalog (HM-19 scope: "Settings catalog (known keys,
//! types, defaults) as a data file with attribution"): a
//! first-party TOML data file loaded at compile time, parsed once, and
//! read through [`crate::SettingsCatalog`]. Every row names its source — the
//! Swift Build spec data where it was extracted (spike S9, ADR-0016),
//! otherwise the Apple-documented default.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::platform::Platform;
use crate::settings::layer_names;

/// The data file: `crates/hbr-model/settings_catalog.toml` (the crate
/// root, like `hbr-diag`'s `registry.toml`).
const CATALOG_DATA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/settings_catalog.toml"
));

/// The type of a known setting, from the catalog's `type` column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingType {
    /// A plain string value (flags, names, version numbers).
    String,
    /// A workspace-relative path value.
    Path,
    /// A whitespace-separated list of path values.
    PathList,
}

impl SettingType {
    /// The canonical lowercase name (`"string"`, `"path"`, `"pathlist"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            SettingType::String => "string",
            SettingType::Path => "path",
            SettingType::PathList => "pathlist",
        }
    }

    /// Parses the catalog's `type` column; `None` for an unknown type
    /// name (the catalog is first-party data, so this is a build-time
    /// authoring bug).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "string" => Some(Self::String),
            "path" => Some(Self::Path),
            "pathlist" => Some(Self::PathList),
            _ => None,
        }
    }
}

/// The deserialized row shape of the data file.
#[derive(Deserialize)]
struct CatalogEntry {
    name: String,
    #[serde(rename = "type")]
    type_name: String,
    default: Option<String>,
    #[serde(default)]
    builtin: bool,
    attribution: String,
}

/// The deserialized data file.
#[derive(Deserialize)]
struct CatalogFile {
    entry: Vec<CatalogEntry>,
}

/// One known setting: its name, type, optional default, whether it is a
/// builtin computed by [`crate::SettingsContext`], and the attribution
/// naming where the row comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingSpec {
    name: String,
    setting_type: SettingType,
    default: Option<String>,
    builtin: bool,
    attribution: String,
}

impl SettingSpec {
    /// The setting name (`SCREAMING_SNAKE_CASE`).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The setting's catalog type.
    #[must_use]
    pub const fn setting_type(&self) -> &SettingType {
        &self.setting_type
    }

    /// The documented default, when the setting has one. Defaults are
    /// templates: they may reference other settings and are expanded by
    /// the [`crate::SettingsStack`].
    #[must_use]
    pub fn default(&self) -> Option<&str> {
        self.default.as_deref()
    }

    /// True when the setting is a builtin computed from the
    /// [`crate::SettingsContext`] (the `builtins` layer).
    #[must_use]
    pub const fn builtin(&self) -> bool {
        self.builtin
    }

    /// The source this row was taken from (spike S9 / ADR-0016
    /// attribution).
    #[must_use]
    pub fn attribution(&self) -> &str {
        &self.attribution
    }
}

/// The settings catalog: the known keys, their types, defaults and
/// attribution. Loaded from the first-party data file once, then
/// immutable (append-only contract like the diagnostic registry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsCatalog {
    entries: BTreeMap<String, SettingSpec>,
}

impl SettingsCatalog {
    /// Loads the catalog from the data file (parsed once per process).
    ///
    /// # Panics
    ///
    /// Never in production: the catalog is first-party data and a
    /// malformed row is a build-time authoring bug caught by the HM-19
    /// drift tests.
    #[must_use]
    pub fn load() -> &'static Self {
        static CATALOG: OnceLock<SettingsCatalog> = OnceLock::new();
        CATALOG.get_or_init(|| Self::parse(CATALOG_DATA).expect("settings catalog is well-formed"))
    }

    /// Parses catalog data (the test harness reuses this for drift
    /// checks of the data file shape).
    fn parse(data: &str) -> Result<Self, String> {
        let file: CatalogFile = toml::from_str(data)
            .map_err(|error| format!("settings catalog parse failed: {error}"))?;
        let mut entries = BTreeMap::new();
        for entry in file.entry {
            let setting_type = SettingType::from_name(&entry.type_name).ok_or_else(|| {
                format!(
                    "setting {} has unknown type {:?}",
                    entry.name, entry.type_name
                )
            })?;
            let name = entry.name;
            let spec = SettingSpec {
                name: name.clone(),
                setting_type,
                default: entry.default,
                builtin: entry.builtin,
                attribution: entry.attribution,
            };
            entries.insert(name, spec);
        }
        Ok(SettingsCatalog { entries })
    }

    /// The named setting, if the catalog knows it.
    #[must_use]
    pub fn spec(&self, name: &str) -> Option<&SettingSpec> {
        self.entries.get(name)
    }

    /// Every catalogued setting, ordered by name (deterministic).
    pub fn entries(&self) -> impl Iterator<Item = &SettingSpec> {
        self.entries.values()
    }

    /// The `platform-defaults` layer body for `platform`: the catalog
    /// defaults that are not builtins. Phase 1 ships the macOS defaults
    /// only; HM-66 widens the platform model and turns this into a
    /// per-platform selection.
    #[must_use]
    pub fn platform_defaults(&self, platform: Platform) -> BTreeMap<String, String> {
        if platform != Platform::MacOs {
            // No non-macOS defaults exist yet (HM-66 owns the platform
            // widening); an unknown platform gets an empty layer instead
            // of macOS values.
            return BTreeMap::new();
        }
        self.entries
            .values()
            .filter(|spec| !spec.builtin)
            .filter_map(|spec| {
                spec.default()
                    .map(|default| (spec.name().to_owned(), default.to_owned()))
            })
            .collect()
    }

    /// The layer name the platform-defaults layer carries.
    #[must_use]
    pub const fn layer_name() -> &'static str {
        layer_names::PLATFORM_DEFAULTS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_file_parses_into_attributed_rows() {
        let catalog = SettingsCatalog::parse(CATALOG_DATA).expect("well-formed");
        assert!(catalog.entries().count() >= 10);
        for spec in catalog.entries() {
            assert!(!spec.attribution.is_empty(), "{}", spec.name());
        }
    }

    #[test]
    fn unknown_types_fail_the_parse() {
        let data = "[[entry]]\nname = \"X\"\ntype = \"blob\"\nattribution = \"a\"\n";
        assert!(SettingsCatalog::parse(data).is_err());
    }
}
