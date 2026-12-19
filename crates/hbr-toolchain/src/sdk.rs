//! The SDK model (HM-17 scope: "Model SDKs and platforms, fingerprint them
//! cheaply"): [`SdkSettings`] parsed from `SDKSettings.json` (preferred) or
//! `SDKSettings.plist` (the XML subset — [`crate::plist`]), discovery under
//! `Platforms/*.platform/Developer/SDKs` for *every* installed platform
//! (the phase-1 macOS-only pick in [`crate::probe::probe`] stays a consumer of
//! this model), and the SDK fingerprint from the settings — `CanonicalName`,
//! `Version`, `ProductBuildVersion`, `SupportedTargets`, `DefaultDeploymentTarget`,
//! `DefaultProperties` — "not every header". The optional
//! [`SdkFingerprintDepth::Deep`] mode additionally hashes the whole SDK
//! tree (sorted relative paths + BLAKE3 content digests), so both modes
//! ignore mtimes and install paths (HM-17 A2) and the shallow one never
//! stats header bytes.
//!
//! Fingerprints feed the `ActionKey` preimage's `sdk_fingerprint` field
//! (A.6), so they never contain absolute paths or wall-clock data by
//! construction: the canonical form is a sorted, domain-separated BLAKE3
//! over the parsed model.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use blake3::Hasher;
use hbr_fs::{Digest, StatCache, walk_sorted};

use crate::error::{ToolchainError, ToolchainResult};
use crate::plist::parse_xml_plist;

/// The domain separation for the shallow (settings-only) SDK fingerprint.
const FINGERPRINT_DOMAIN: &str = "hbr-sdk-fingerprint/v1";
/// The domain separation for the deep (settings + tree) fingerprint.
const FINGERPRINT_DEEP_DOMAIN: &str = "hbr-sdk-fingerprint-deep/v1";

/// One value of the SDK settings model (`SupportedTargets` entries and
/// `DefaultProperties` values). Reals keep their canonical plist text so
/// rendering — and therefore the fingerprint — is byte-stable across
/// parses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SdkValue {
    /// A string value (`"macosx15.0"`).
    String(String),
    /// An integer value (`"1"`).
    Integer(i64),
    /// A real value in canonical text form (`"15.0"`).
    Real(String),
    /// A boolean value.
    Boolean(bool),
    /// An array of values (document order).
    Array(Vec<SdkValue>),
    /// A nested dict (keys sorted).
    Dict(BTreeMap<String, SdkValue>),
}

impl SdkValue {
    /// The string value, if this is one.
    #[must_use]
    pub fn as_string(&self) -> Option<&str> {
        match self {
            SdkValue::String(value) => Some(value),
            _ => None,
        }
    }

    /// The boolean value, if this is one.
    #[must_use]
    pub const fn as_boolean(&self) -> Option<bool> {
        match self {
            SdkValue::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    /// The dict value, if this is one.
    #[must_use]
    pub fn as_dict(&self) -> Option<&BTreeMap<String, SdkValue>> {
        match self {
            SdkValue::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    /// The canonical JSON text of this value (serde semantics, sorted
    /// maps) — the fingerprint's unit.
    fn canonical(&self, out: &mut String) {
        match self {
            SdkValue::String(value) => {
                out.push_str(&serde_json::to_string(value).expect("string serializes"));
            }
            SdkValue::Integer(value) => {
                out.push_str(&value.to_string());
            }
            SdkValue::Real(value) => {
                out.push_str(value);
            }
            SdkValue::Boolean(value) => {
                out.push_str(if *value { "true" } else { "false" });
            }
            SdkValue::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.canonical(out);
                }
                out.push(']');
            }
            SdkValue::Dict(dict) => {
                out.push('{');
                for (index, (key, value)) in dict.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(key).expect("string serializes"));
                    out.push(':');
                    value.canonical(out);
                }
                out.push('}');
            }
        }
    }
}

/// The parsed SDK settings: the five modeled fields (HM-17 scope) plus the
/// observability list of top-level keys whose shape the model does not
/// carry (Apple adds keys every release; they are recorded, never silently
/// dropped, and never fingerprinted).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SdkSettings {
    /// `CanonicalName` (`"macosx15.0"`).
    pub canonical_name: Option<String>,
    /// `Version` (`"15.0"`).
    pub version: Option<String>,
    /// `ProductBuildVersion` (`"24A335"`).
    pub product_build_version: Option<String>,
    /// `SupportedTargets`: platform key → target properties
    /// (`TargetPlatform`, `TargetArchitecture`, `TargetVariant`, …).
    pub supported_targets: BTreeMap<String, BTreeMap<String, SdkValue>>,
    /// `DefaultDeploymentTarget`: platform key → minimum OS version.
    pub default_deployment_target: BTreeMap<String, String>,
    /// `DefaultProperties`: the SDK's default build settings.
    pub default_properties: BTreeMap<String, SdkValue>,
    /// Top-level keys present in the file but not modeled above (sorted) —
    /// the data-driven probe records what it did not understand (the
    /// HM-17 risk note: Apple layouts shift each Xcode release).
    pub ignored_keys: Vec<String>,
}

impl SdkSettings {
    /// Builds the model from a generic parsed JSON/plist dict: the five
    /// modeled fields are extracted, everything else lands in
    /// [`SdkSettings::ignored_keys`]. A dict that is not an object fails
    /// closed.
    ///
    /// # Errors
    ///
    /// [`ToolchainError::SdkSettings`] when a modeled field carries an
    /// unsupported shape (e.g. `CanonicalName` as a dict) — fail closed,
    /// never a silent guess.
    pub fn from_fields(fields: &BTreeMap<String, SdkValue>) -> ToolchainResult<Self> {
        let mut settings = SdkSettings::default();
        let string_of = |value: Option<&SdkValue>| -> ToolchainResult<Option<String>> {
            match value {
                None | Some(SdkValue::String(_)) => {
                    Ok(value.and_then(SdkValue::as_string).map(ToOwned::to_owned))
                }
                Some(other) => Err(ToolchainError::SdkSettings {
                    root: PathBuf::new(),
                    detail: format!("expected a string, got {other:?}"),
                }),
            }
        };
        settings.canonical_name = string_of(fields.get("CanonicalName"))?;
        settings.version = string_of(fields.get("Version"))?;
        settings.product_build_version = string_of(fields.get("ProductBuildVersion"))?;

        if let Some(SdkValue::Dict(targets)) = fields.get("SupportedTargets") {
            for (platform, props) in targets {
                let SdkValue::Dict(props) = props else {
                    return Err(ToolchainError::SdkSettings {
                        root: PathBuf::new(),
                        detail: format!("SupportedTargets.{platform} is not a dict"),
                    });
                };
                settings
                    .supported_targets
                    .insert(platform.clone(), props.clone());
            }
        }
        if let Some(SdkValue::Dict(deployment)) = fields.get("DefaultDeploymentTarget") {
            for (platform, version) in deployment {
                let Some(version_text) = version.as_string() else {
                    return Err(ToolchainError::SdkSettings {
                        root: PathBuf::new(),
                        detail: format!("DefaultDeploymentTarget.{platform} is not a string"),
                    });
                };
                settings
                    .default_deployment_target
                    .insert(platform.clone(), version_text.to_owned());
            }
        }
        if let Some(SdkValue::Dict(properties)) = fields.get("DefaultProperties") {
            settings.default_properties = properties.clone();
        }

        for key in fields.keys() {
            if !matches!(
                key.as_str(),
                "CanonicalName"
                    | "Version"
                    | "ProductBuildVersion"
                    | "SupportedTargets"
                    | "DefaultDeploymentTarget"
                    | "DefaultProperties"
            ) {
                settings.ignored_keys.push(key.clone());
            }
        }
        Ok(settings)
    }

    /// Parses `SDKSettings.json` (the modern Xcode form) with `serde_json`.
    ///
    /// # Errors
    ///
    /// [`ToolchainError::SdkSettings`] when the file is unreadable or the
    /// JSON root is not an object.
    pub fn from_json_bytes(bytes: &[u8]) -> ToolchainResult<Self> {
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|error| ToolchainError::SdkSettings {
                root: PathBuf::new(),
                detail: format!("SDKSettings.json is not valid JSON: {error}"),
            })?;
        let Some(object) = value.as_object() else {
            return Err(ToolchainError::SdkSettings {
                root: PathBuf::new(),
                detail: "SDKSettings.json root is not an object".to_owned(),
            });
        };
        let mut fields = BTreeMap::new();
        for (key, value) in object {
            if value.is_null() {
                continue; // JSON nulls carry no modeled value; not silently kept
            }
            fields.insert(key.clone(), json_to_value(value));
        }
        SdkSettings::from_fields(&fields)
    }

    /// Parses `SDKSettings.plist` (the XML subset; binary plists fail
    /// closed — see [`crate::plist`]).
    ///
    /// # Errors
    ///
    /// [`ToolchainError::SdkSettings`] when the plist does not parse or
    /// carries unsupported shapes.
    pub fn from_plist_bytes(bytes: &[u8]) -> ToolchainResult<Self> {
        let fields = parse_xml_plist(bytes)?;
        SdkSettings::from_fields(&fields)
    }

    /// The canonical fingerprint bytes: the modeled fields serialized as
    /// sorted, compact JSON (`Option::None` renders as `null`, maps are
    /// `BTreeMap`-sorted, unknown/ignored keys are excluded by
    /// construction — a new Apple key never changes the fingerprint).
    fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = String::from("{\"CanonicalName\":");
        push_json_string(&mut out, self.canonical_name.as_deref());
        out.push_str(",\"DefaultDeploymentTarget\":");
        push_string_map(&mut out, &self.default_deployment_target);
        out.push_str(",\"DefaultProperties\":");
        push_value_map(&mut out, &self.default_properties);
        out.push_str(",\"ProductBuildVersion\":");
        push_json_string(&mut out, self.product_build_version.as_deref());
        out.push_str(",\"SupportedTargets\":");
        push_target_map(&mut out, &self.supported_targets);
        out.push_str(",\"Version\":");
        push_json_string(&mut out, self.version.as_deref());
        out.push('}');
        out.into_bytes()
    }

    /// The short human description the doctor's sdk check renders as its
    /// note: canonical name, version and product build version.
    #[must_use]
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(name) = &self.canonical_name {
            parts.push(name.clone());
        }
        if let Some(version) = &self.version {
            parts.push(version.clone());
        }
        if let Some(build) = &self.product_build_version {
            parts.push(format!("build {build}"));
        }
        if parts.is_empty() {
            return "settings parsed (no identifying fields)".to_owned();
        }
        parts.join(", ")
    }
}

fn push_json_string(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => out.push_str(&serde_json::to_string(value).expect("string serializes")),
        None => out.push_str("null"),
    }
}

fn push_string_map(out: &mut String, map: &BTreeMap<String, String>) {
    out.push('{');
    for (index, (key, value)) in map.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(key).expect("string serializes"));
        out.push(':');
        push_json_string(out, Some(value));
    }
    out.push('}');
}

fn push_value_map(out: &mut String, map: &BTreeMap<String, SdkValue>) {
    out.push('{');
    for (index, (key, value)) in map.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(key).expect("string serializes"));
        out.push(':');
        value.canonical(out);
    }
    out.push('}');
}

fn push_target_map(out: &mut String, map: &BTreeMap<String, BTreeMap<String, SdkValue>>) {
    out.push('{');
    for (index, (key, value)) in map.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(key).expect("string serializes"));
        out.push(':');
        push_value_map(out, value);
    }
    out.push('}');
}

/// Converts a `serde_json` scalar/dict/array into the settings model.
fn json_to_value(value: &serde_json::Value) -> SdkValue {
    match value {
        serde_json::Value::Null => SdkValue::String(String::new()),
        serde_json::Value::Bool(value) => SdkValue::Boolean(*value),
        serde_json::Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                SdkValue::Integer(int)
            } else {
                SdkValue::Real(number.to_string())
            }
        }
        serde_json::Value::String(value) => SdkValue::String(value.clone()),
        serde_json::Value::Array(items) => {
            SdkValue::Array(items.iter().map(json_to_value).collect())
        }
        serde_json::Value::Object(object) => {
            let mut dict = BTreeMap::new();
            for (key, value) in object {
                dict.insert(key.clone(), json_to_value(value));
            }
            SdkValue::Dict(dict)
        }
    }
}

/// How deep an SDK fingerprint goes (HM-17 scope: cheap by default,
/// "optional deep fingerprint").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkFingerprintDepth {
    /// Settings only: `CanonicalName`, `Version`, `ProductBuildVersion`,
    /// `SupportedTargets`, `DefaultDeploymentTarget`, `DefaultProperties`.
    /// Stat-free — header bytes are never read.
    Settings,
    /// The settings fingerprint plus a BLAKE3 over the whole SDK tree
    /// (sorted relative paths + content digests). Detects header edits the
    /// settings do not carry, at full-walk cost.
    Deep,
}

/// One discovered SDK: the platform directory it lives under
/// (`MacOSX.platform` → `"MacOSX"`), its root and its parsed settings
/// (fail-closed: an SDK whose settings cannot be parsed carries the
/// [`ToolchainError`], and the doctor surfaces it — never a panic).
#[derive(Debug)]
pub struct Sdk {
    /// The platform directory stem (`"MacOSX"`, `"iPhoneOS"`, …).
    pub platform: String,
    /// The SDK root (`…/Developer/SDKs/MacOSX15.0.sdk`).
    pub root: PathBuf,
    /// The parsed settings, or the typed failure.
    pub settings: ToolchainResult<SdkSettings>,
}

impl Sdk {
    /// Opens one SDK at `root`, attributing it to `platform`. Prefers
    /// `SDKSettings.json`, falls back to `SDKSettings.plist`; missing or
    /// unparsable settings fail closed inside [`Sdk::settings`].
    #[must_use]
    pub fn open(platform: impl Into<String>, root: &Path) -> Sdk {
        let json = root.join("SDKSettings.json");
        let plist = root.join("SDKSettings.plist");
        let settings = if json.is_file() {
            read_settings(&json, SdkSettings::from_json_bytes)
        } else if plist.is_file() {
            read_settings(&plist, SdkSettings::from_plist_bytes)
        } else {
            Err(ToolchainError::SdkSettings {
                root: root.to_path_buf(),
                detail: "no SDKSettings.json or SDKSettings.plist under the SDK root".to_owned(),
            })
        };
        Sdk {
            platform: platform.into(),
            root: root.to_path_buf(),
            settings,
        }
    }

    /// The parsed settings, when they are present and valid.
    ///
    /// # Errors
    ///
    /// The SDK's stored [`ToolchainError::SdkSettings`] failure, if any.
    pub fn settings(&self) -> ToolchainResult<&SdkSettings> {
        self.settings.as_ref().map_err(Clone::clone)
    }

    /// The SDK's recorded minimum deployment OS version for the SDK
    /// spelling `sdk_name` (`"macosx"`, `"iphoneos"`, … — HM-66 scope:
    /// "minimum versions from SDK data"). The data comes from
    /// `SDKSettings.json`'s `DefaultDeploymentTarget` map, keyed by the
    /// SDK name; an SDK that records no floor for the name returns
    /// `None` and the caller keeps its target's own minimum.
    ///
    /// # Errors
    ///
    /// [`ToolchainError::SdkSettings`] when the SDK's settings did not
    /// parse (fail closed, never a silent fallback).
    pub fn default_deployment_target(&self, sdk_name: &str) -> ToolchainResult<Option<String>> {
        Ok(self
            .settings()?
            .default_deployment_target
            .get(sdk_name)
            .cloned())
    }
}

/// Reads and parses one settings file, attributing any shape/parse error
/// to the file it came from (shape errors are produced root-less so the
/// reader can stamp the concrete path).
fn read_settings(
    path: &Path,
    parse: fn(&[u8]) -> ToolchainResult<SdkSettings>,
) -> ToolchainResult<SdkSettings> {
    let bytes = std::fs::read(path).map_err(|error| ToolchainError::SdkSettings {
        root: path.to_path_buf(),
        detail: format!("settings file is unreadable: {error}"),
    })?;
    parse(&bytes).map_err(|error| match error {
        ToolchainError::SdkSettings { root, detail } if root.as_os_str().is_empty() => {
            ToolchainError::SdkSettings {
                root: path.to_path_buf(),
                detail,
            }
        }
        other => other,
    })
}

/// Discovers every SDK under `Platforms/*.platform/Developer/SDKs` of the
/// developer dir (HM-17 scope), sorted by `(platform, sdk root)` for a
/// deterministic order. SDK directories without settings are still
/// returned (with the fail-closed settings error inside): the doctor
/// reports them, never skips them silently.
#[must_use]
pub fn discover_sdks(developer_dir: &Path) -> Vec<Sdk> {
    let mut sdks = Vec::new();
    let platforms_dir = developer_dir.join("Platforms");
    let Ok(platforms) = std::fs::read_dir(&platforms_dir) else {
        return sdks;
    };
    let mut platform_dirs: Vec<PathBuf> = platforms
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| name.to_ascii_lowercase().ends_with(".platform"))
        })
        .collect();
    platform_dirs.sort();
    for platform_dir in platform_dirs {
        let Some(platform) = platform_dir
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .map(|name| name.trim_end_matches(".platform").to_owned())
        else {
            continue;
        };
        let sdks_dir = platform_dir.join("Developer/SDKs");
        let Ok(entries) = std::fs::read_dir(&sdks_dir) else {
            continue;
        };
        let mut sdk_dirs: Vec<PathBuf> = entries
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(std::ffi::OsStr::to_str)
                    .is_some_and(|name| {
                        name.to_ascii_lowercase().ends_with(".sdk") && path.is_dir()
                    })
            })
            .collect();
        sdk_dirs.sort();
        for sdk_dir in sdk_dirs {
            sdks.push(Sdk::open(platform.clone(), &sdk_dir));
        }
    }
    sdks.sort_by(|a, b| a.platform.cmp(&b.platform).then(a.root.cmp(&b.root)));
    sdks
}

/// Resolves one SDK through `SDKROOT=auto` (HM-66 scope): the newest
/// installed SDK for the requested SDK platform directory
/// (`"MacOSX"`, `"iPhoneOS"`, … — the model's
/// `hbr_model::Platform::sdk_platform_dir`). `discover_sdks` sorts by
/// `(platform, root)` for determinism, so the last matching SDK is the
/// highest version.
///
/// # Errors
///
/// [`ToolchainError::SdkUnresolved`] (`HBR-0314`) naming the platform
/// and the developer dir when no SDK of the platform is installed — a
/// typed refusal, never a silent fall-through to another platform.
pub fn resolve_sdk_auto(developer_dir: &Path, sdk_platform_dir: &str) -> ToolchainResult<Sdk> {
    discover_sdks(developer_dir)
        .into_iter()
        .rev()
        .find(|sdk| sdk.platform == sdk_platform_dir)
        .ok_or_else(|| ToolchainError::SdkUnresolved {
            platform: sdk_platform_dir.to_owned(),
            developer_dir: developer_dir.to_path_buf(),
        })
}

/// Fingerprints one SDK at the requested depth (HM-17 scope: "SDK
/// fingerprint from `SDKSettings`, version and product build version (not
/// every header); optional deep fingerprint"). Both depths are
/// domain-separated BLAKE3 digests over path-free canonical bytes, so they
/// ignore mtimes and install paths (A2).
///
/// # Errors
///
/// [`ToolchainError::SdkSettings`] when the SDK's settings did not parse
/// (both depths fingerprint the model), [`ToolchainError::Fingerprint`]
/// when the deep tree walk or a file hash fails I/O-wise.
pub fn sdk_fingerprint(sdk: &Sdk, depth: SdkFingerprintDepth) -> ToolchainResult<String> {
    let settings = sdk.settings()?;
    let shallow = Digest::domain(FINGERPRINT_DOMAIN, &settings.canonical_bytes()).to_hex();
    if depth == SdkFingerprintDepth::Settings {
        return Ok(shallow);
    }
    let tokens = walk_sorted(&sdk.root).map_err(|error| ToolchainError::Fingerprint {
        path: sdk.root.clone(),
        detail: format!("sorted walk failed: {error}"),
    })?;
    let cache = StatCache::new();
    let mut hasher = Hasher::new();
    hasher.update(shallow.as_bytes());
    for token in &tokens {
        let path = sdk.root.join(token.as_path());
        if !path.is_file() {
            continue; // directories contribute no bytes
        }
        let digest =
            cache
                .digest(&sdk.root, token)
                .map_err(|error| ToolchainError::Fingerprint {
                    path,
                    detail: format!("file digest failed: {error}"),
                })?;
        hasher.update(token.as_str().as_bytes());
        hasher.update(digest.as_bytes());
    }
    let deep_bytes = hasher.finalize();
    Ok(Digest::domain(FINGERPRINT_DEEP_DOMAIN, deep_bytes.as_bytes()).to_hex())
}
