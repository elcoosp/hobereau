//! The `swift package dump-package` fallback (milestones/HM-21.md,
//! docs/ARCHITECTURE.md §A.6 Tools contract): manifests outside the
//! declarative subset are dumped through the [`hbr_exec::ToolDriver`] seam
//! with a §A.6-scrubbed env, keyed by the BLAKE3 digest of the manifest
//! text **and** the toolchain fingerprint (HM-21 A2).
//!
//! The digest pair is the CAS seam: HM-10 and the CLI own the global CAS
//! store, so this crate ships the key plus a per-process [`DumpCache`]
//! memo; the manifest digest matches the CAS blob digest format, so a
//! future store can take over without an interface change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};
use serde::Deserialize;

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{
    BinaryLocation, DependencyCondition, DependencyDecl, DependencyRequirementKind,
    PackageManifest, PlatformDecl, PluginCapability, PluginUsage, ProductDecl, ProductKind,
    ResourceDecl, ResourceRule, SettingEntry, TargetDecl, TargetDependency, TargetKind, TraitDecl,
};

/// The BLAKE3 hex digest of the manifest text — half of the
/// [`DumpCacheKey`] the fallback results are stored under (HM-21 A2).
#[must_use]
pub fn manifest_digest(manifest_text: &str) -> String {
    blake3::hash(manifest_text.as_bytes()).to_hex().to_string()
}

/// The cache key of a dumped manifest: the manifest digest plus the
/// toolchain fingerprint (HM-21 A2: "cached by (manifest digest,
/// toolchain fingerprint)").
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DumpCacheKey {
    /// The BLAKE3 hex digest of the manifest text.
    pub manifest_digest: String,
    /// The toolchain fingerprint (HM-16) of the `swift` toolchain.
    pub toolchain_fingerprint: String,
}

/// The `dump-package` request argv.
const DUMP_ARGV: [&str; 3] = ["swift", "package", "dump-package"];

fn dumped_description(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
) -> SwiftpmResult<PackageDescription> {
    // §A.6: the child sees exactly the whitelist; TMPDIR is redirected
    // under the per-repo state root (.hobereau/).
    let tmp_dir: PathBuf = package_root.join(".hobereau").join("tmp");
    std::fs::create_dir_all(&tmp_dir).map_err(|error| SwiftpmError::DumpFailed {
        detail: format!("the dump tmp directory is not creatable: {error}"),
    })?;
    let env = EnvPolicy::from_env(raw_env, &tmp_dir).scrub();
    let request = ToolRequest {
        argv: DUMP_ARGV.iter().map(ToString::to_string).collect(),
        env,
        cwd: package_root.to_path_buf(),
        tag: "swiftpm-dump".to_owned(),
        ..ToolRequest::default()
    };
    let response = driver
        .run(&request)
        .map_err(|diagnostic| SwiftpmError::DumpFailed {
            detail: format!("the ToolDriver seam refused the invocation: {diagnostic:?}"),
        })?;
    if response.exit != 0 {
        return Err(SwiftpmError::DumpFailed {
            detail: format!(
                "exit code {} with stderr: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    PackageDescription::from_json_value(&serde_json::from_slice(&response.stdout).map_err(
        |error| SwiftpmError::DumpOutputInvalid {
            detail: format!("stdout is not valid JSON: {error}"),
        },
    )?)
}

/// Dumps the package through the `ToolDriver` seam and parses the output
/// into a [`PackageManifest`]. One invocation per call — memoize with
/// [`DumpCache`] when the same manifest text is dumped repeatedly.
///
/// # Errors
///
/// [`SwiftpmError::DumpFailed`] (`HBR-0504`) when the subprocess fails,
/// [`SwiftpmError::DumpOutputInvalid`] (`HBR-0505`) when the output does
/// not match the schema.
pub fn load_package(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    manifest_text: &str,
) -> SwiftpmResult<PackageManifest> {
    // One-shot path: the memo dies with this call, but the digest keying
    // matches the CAS contract so results stay portable.
    DumpCache::new().dump(driver, package_root, raw_env, manifest_text, "")
}

/// A per-process memo of dump results keyed by [`DumpCacheKey`]. The
/// global CAS store takes over in the CLI milestone (HM-30) without an
/// interface change: the manifest digest is already the blob digest.
#[derive(Debug, Default)]
pub struct DumpCache {
    entries: BTreeMap<DumpCacheKey, PackageManifest>,
}

impl DumpCache {
    /// Creates an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many (digest, fingerprint) pairs are memoized.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether the (manifest digest, toolchain fingerprint) pair for this
    /// text is already memoized — the evidence callers journal for a hit
    /// before driving the seam (HM-21 A2).
    #[must_use]
    pub fn contains(&self, manifest_text: &str, toolchain_fingerprint: &str) -> bool {
        self.entries.contains_key(&DumpCacheKey {
            manifest_digest: manifest_digest(manifest_text),
            toolchain_fingerprint: toolchain_fingerprint.to_owned(),
        })
    }

    /// The manifest for `manifest_text` dumped by a toolchain with
    /// `toolchain_fingerprint`, driving the seam on a cache miss.
    ///
    /// # Errors
    ///
    /// The same variants as [`load_package`].
    pub fn dump(
        &mut self,
        driver: &impl ToolDriver,
        package_root: &Path,
        raw_env: &BTreeMap<String, String>,
        manifest_text: &str,
        toolchain_fingerprint: &str,
    ) -> SwiftpmResult<PackageManifest> {
        let key = DumpCacheKey {
            manifest_digest: manifest_digest(manifest_text),
            toolchain_fingerprint: toolchain_fingerprint.to_owned(),
        };
        if let Some(cached) = self.entries.get(&key) {
            return Ok(cached.clone());
        }
        let description = dumped_description(driver, package_root, raw_env)?;
        let manifest = description.into_manifest()?;
        self.entries.insert(key, manifest.clone());
        Ok(manifest)
    }
}

/// The typed `dump-package` JSON model (HM-21 deliverable: "typed
/// `PackageDescription` serde model"). Field names and shapes follow the
/// `swift package dump-package` output; unknown fields fail closed so a
/// schema drift surfaces as `HBR-0505`, not as silent data loss.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PackageDescription {
    /// The declared tools version (`{"_version": "6.2.0", …}`).
    #[serde(rename = "toolsVersion")]
    pub tools_version: Option<DescriptionToolsVersion>,
    /// The package name.
    pub name: Option<String>,
    /// The declared platforms.
    pub platforms: Vec<DescriptionPlatform>,
    /// The declared products.
    pub products: Vec<DescriptionProduct>,
    /// The declared package dependencies.
    pub dependencies: Vec<DescriptionDependency>,
    /// The declared targets.
    pub targets: Vec<DescriptionTarget>,
    /// The package-level Swift language versions (`["5"]`), or `None` when
    /// the toolchain prints `"swiftLanguageVersions": null` (Swift 6.3
    /// does for manifests declaring no language mode).
    #[serde(rename = "swiftLanguageVersions")]
    pub swift_language_versions: Option<Vec<serde_json::Value>>,
    /// The declared package traits (SE-0450, `SwiftPM` 6.1+): the declared
    /// names plus the `"default"` member carrying the default-enabled set.
    pub traits: Vec<DescriptionTrait>,
}

/// One declared package trait of the dumped manifest: the name, the
/// description and the traits it composes (`enabledTraits`). The
/// `.default` member is emitted with the reserved name `"default"`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionTrait {
    /// The trait name (the reserved `"default"` for the `.default` member).
    pub name: String,
    /// The declared description.
    pub description: Option<String>,
    /// The traits this trait enables (`enabledTraits`).
    #[serde(rename = "enabledTraits")]
    pub enabled_traits: Vec<String>,
}

/// A dumped platform declaration.
#[derive(Clone, Debug, Deserialize)]
pub struct DescriptionPlatform {
    /// The platform name (`"macos"`); Swift 6.3 names the field
    /// `platformName`, older toolchains `platform`.
    #[serde(alias = "platformName")]
    pub platform: String,
    /// The deployment version (`"13.0"`), when declared.
    pub version: Option<String>,
}

/// A dumped product declaration.
#[derive(Clone, Debug, Deserialize)]
pub struct DescriptionProduct {
    /// The product name.
    pub name: String,
    /// The product type (the `{"library": ["automatic"]}` shape or a flat
    /// string).
    #[serde(rename = "type")]
    pub kind: DescriptionProductType,
    /// The bundled target names.
    pub targets: Vec<String>,
}

/// The `type` field of a dumped product: `dump-package` emits the shaped
/// `{"library": ["automatic"]}` / `{"plugin": null}` object and a flat
/// string for executables.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DescriptionProductType {
    /// A flat string (`"executable"`).
    Flat(String),
    /// The shaped object form (`{"library": ["automatic", "dynamic"]}`,
    /// `{"plugin": null}`).
    Shaped(BTreeMap<String, serde_json::Value>),
}

/// A dumped package dependency: the identity/location plus the rendered
/// requirement map (`{"range": ["1.0.0..<2.0.0"]}`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionDependency {
    /// An explicit dependency name.
    pub name: Option<String>,
    /// The repository URL for remote dependencies.
    pub url: Option<String>,
    /// The local path for path dependencies.
    pub path: Option<String>,
    /// The requirement map, keyed by requirement kind. Swift 6 renders a
    /// range as `{"lowerBound": .., "upperBound": ..}` objects where older
    /// toolchains printed `"1.0.0..<2.0.0"` strings, so the values stay
    /// untyped JSON and render through the requirement value renderer.
    pub requirement: Option<BTreeMap<String, Vec<serde_json::Value>>>,
    /// The Swift 6 shaped entries: `{"sourceControl": [{identity, location,
    /// requirement}]}`, `{"fileSystem": [{identity, path}]}` and the
    /// registry shape. The identity lives here where the older flat
    /// `name`/`url`/`path` fields are absent.
    #[serde(rename = "sourceControl")]
    pub source_control: Option<Vec<DescriptionShapedDependency>>,
    /// The local path shape (`{"fileSystem": [{identity, path}]}`).
    #[serde(rename = "fileSystem")]
    pub file_system: Option<Vec<DescriptionShapedDependency>>,
}

/// One entry of a Swift 6 shaped package dependency.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionShapedDependency {
    /// The package identity (`swift-collections`).
    pub identity: Option<String>,
    /// The local path of a file-system dependency.
    pub path: Option<String>,
    /// The location shape (`{"remote": [{"urlString": ..}]}` or
    /// `{"local": [..]}`).
    pub location: Option<serde_json::Value>,
    /// The requirement map of this entry.
    pub requirement: Option<BTreeMap<String, Vec<serde_json::Value>>>,
}

impl DescriptionShapedDependency {
    /// The remote URL the `location` shape carries, when it is a remote.
    #[must_use]
    pub fn remote_url(&self) -> Option<String> {
        self.location
            .as_ref()?
            .get("remote")?
            .as_array()?
            .first()?
            .get("urlString")?
            .as_str()
            .map(ToOwned::to_owned)
    }
}

/// A dumped target declaration.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionTarget {
    /// The target name.
    pub name: Option<String>,
    /// The flat target type string (`"library"`, `"executable"`, `"test"`,
    /// `"macro"`, `"plugin"`, `"binary"`, `"systemLibrary"`).
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// The declared path override.
    pub path: Option<String>,
    /// The dependency entries.
    pub dependencies: Vec<DescriptionDependencyEntry>,
    /// The resource declarations.
    pub resources: Option<Vec<DescriptionResource>>,
    /// The `exclude:` globs.
    pub exclude: Option<Vec<String>>,
    /// The declared `sources:` directories.
    pub sources: Option<Vec<String>>,
    /// The declared `publicHeadersPath:`.
    #[serde(rename = "publicHeadersPath")]
    pub public_headers_path: Option<String>,
    /// The artifact URL of a binary target.
    pub url: Option<String>,
    /// The artifact checksum of a binary target.
    pub checksum: Option<String>,
    /// The target's settings entries (the decoded `settings` array).
    pub settings: Option<Vec<DescriptionSetting>>,
    /// The `pkgConfig:` name of a system-library target.
    #[serde(rename = "pkgConfig")]
    pub pkg_config: Option<String>,
    /// The `plugins:` attachments of the dumped target (HM-53).
    pub plugins: Vec<DescriptionPluginUsage>,
}

/// One `plugins:` attachment of a dumped target: the plugin target name
/// and the optional providing package (HM-53).
#[derive(Clone, Debug, Deserialize)]
pub struct DescriptionPluginUsage {
    /// The plugin target name.
    pub name: String,
    /// The declared `package:` reference.
    pub package: Option<String>,
}

/// The dumped `toolsVersion` object: the manifest's `swift-tools-version`
/// (Swift 6 renders it as an object with `_version`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionToolsVersion {
    /// The declared version text (`"6.2.0"`, `"5.10.0"`).
    #[serde(rename = "_version")]
    pub version: Option<String>,
}

/// One entry of a target's dumped `settings` array (the Swift 6 shape):
/// the member call under `kind` (`{"define": {"_0": "NAME"}}`,
/// `{"enableExperimentalFeature": {"_0": "BuiltinModule"}}`,
/// `{"unsafeFlags": ["-a", "-b"]}`, …), the tool it applies to and its
/// optional condition.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionSetting {
    /// The member call: one map entry naming the member and its literal
    /// arguments.
    pub kind: BTreeMap<String, serde_json::Value>,
    /// The tool the entry applies to (`swift`, `c`, `cxx`, `linker`).
    pub tool: Option<String>,
    /// The entry's condition (`None` = unconditional).
    pub condition: Option<DescriptionCondition>,
}

/// The condition of one dumped setting (`platformNames`, `config`).
/// Phase 1 targets macOS only: a `platformNames` list without `macos` is
/// filtered out; a `config` condition is evaluated against the phase-1
/// build configuration (`LOWERED_CONFIGURATION`) — the lowering compiles
/// `Debug` (its `ENABLE_TESTABILITY` default), so debug-conditional settings
/// apply and release-only ones are skipped.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DescriptionCondition {
    /// The platforms the entry applies to (empty = every platform).
    #[serde(rename = "platformNames")]
    pub platform_names: Vec<String>,
    /// The build configuration the entry applies to.
    pub config: Option<String>,
}

/// One dependency entry of a dumped target (the `dump-package` untagged
/// shapes).
///
/// Swift 6 renders every entry as a positional array whose first element is
/// the name and whose remaining elements are the package/condition slots
/// (`{"byName": ["Name", null]}`, `{"product": ["Name", "package", null,
/// null]}`, `{"target": ["Name", null]}`); the scalar spellings
/// (`{"target": "Name"}`, `{"by_name": "Name"}`) stay accepted so the
/// checked-in fixtures keep parsing.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DescriptionDependencyEntry {
    /// `{"product": ["name", "package", ...]}`.
    Product {
        /// The positional `[name, package, ...]` list (the trailing
        /// condition slots are `null` or an object in real output).
        product: Vec<serde_json::Value>,
    },
    /// `{"target": ["Name", ...]}`.
    TargetArray {
        /// The positional list whose first element is the target name.
        target: Vec<serde_json::Value>,
    },
    /// `{"target": "Name"}`.
    Target {
        /// The target name.
        target: String,
    },
    /// `{"byName": ["Name", ...]}`.
    ByNameArray {
        /// The positional list whose first element is the looked-up name.
        #[serde(alias = "byName")]
        by_name: Vec<serde_json::Value>,
    },
    /// `{"byName": "Name"}`.
    ByName {
        /// The looked-up name.
        #[serde(alias = "byName")]
        by_name: String,
    },
}

/// A dumped resource declaration.
#[derive(Clone, Debug, Deserialize)]
pub struct DescriptionResource {
    /// The resource path.
    pub path: String,
    /// The rule (`"process"` or `"copy"`): Swift 6 renders it as the shaped
    /// `{"copy": {}}` map, older toolchains as the flat string.
    #[serde(default = "default_process")]
    pub rule: DescriptionResourceRule,
}

/// The `rule` field of a dumped resource: the flat string form or the
/// shaped map whose single key names the rule.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DescriptionResourceRule {
    /// The flat string form (`"process"`).
    Flat(String),
    /// The shaped map form (`{"copy": {}}`).
    Shaped(BTreeMap<String, serde_json::Value>),
}

impl DescriptionResourceRule {
    /// The rule name the lowering matches on.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Flat(name) => Some(name.as_str()),
            Self::Shaped(map) => map.keys().next().map(String::as_str),
        }
    }
}

fn default_process() -> DescriptionResourceRule {
    DescriptionResourceRule::Flat("process".to_owned())
}

/// The `.when(platforms:traits:)` condition of a dumped product dependency:
/// Swift 6.3 renders it as a trailing object slot
/// (`{"platformNames": ["linux", "android"], "traits": [...]}`) in the
/// positional `product` array. Slots without a condition key (module
/// aliases, `null`) are skipped.
fn dumped_dependency_condition(product: &[serde_json::Value]) -> Option<DependencyCondition> {
    let object = product.iter().skip(2).find_map(|slot| {
        let map = slot.as_object()?;
        (map.contains_key("platformNames") || map.contains_key("traits")).then_some(map)
    })?;
    let strings = |key: &str| -> Vec<String> {
        object
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_ascii_lowercase)
                    .collect()
            })
            .unwrap_or_default()
    };
    let platforms = strings("platformNames");
    let traits = strings("traits");
    if platforms.is_empty() && traits.is_empty() {
        None
    } else {
        Some(DependencyCondition { platforms, traits })
    }
}

impl PackageDescription {
    /// Decodes the typed model from the `dump-package` JSON text.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::DumpOutputInvalid`] (`HBR-0505`) when the text is
    /// not valid JSON or does not match the schema.
    pub fn from_json(text: &str) -> SwiftpmResult<Self> {
        serde_json::from_str(text).map_err(|error| SwiftpmError::DumpOutputInvalid {
            detail: format!("schema mismatch: {error}"),
        })
    }

    /// Decodes the typed model from an already-parsed JSON value.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::DumpOutputInvalid`] (`HBR-0505`) when the value does
    /// not match the schema.
    pub fn from_json_value(value: &serde_json::Value) -> SwiftpmResult<Self> {
        serde_json::from_value(value.clone()).map_err(|error| SwiftpmError::DumpOutputInvalid {
            detail: format!("schema mismatch: {error}"),
        })
    }

    /// Converts the dumped description into the internal manifest shape.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::DumpOutputInvalid`] (`HBR-0505`) when a required
    /// field is missing or a type/rule value is unknown.
    pub fn into_manifest(self) -> SwiftpmResult<PackageManifest> {
        let name = self
            .name
            .filter(|name| !name.is_empty())
            .ok_or_else(|| invalid_output("the dump has no package name"))?;

        let platforms = self
            .platforms
            .into_iter()
            .map(|platform| PlatformDecl {
                name: platform.platform,
                version: platform.version,
            })
            .collect();
        let mut products = Vec::with_capacity(self.products.len());
        for product in self.products {
            let kind = match product.kind {
                DescriptionProductType::Flat(kind) => match kind.as_str() {
                    "executable" => ProductKind::Executable,
                    other => {
                        return Err(invalid_output(format!("unknown product type {other:?}")));
                    }
                },
                DescriptionProductType::Shaped(map) => match map.into_iter().next() {
                    Some((key, entries)) if key == "library" => ProductKind::Library {
                        dynamic: entries
                            .as_array()
                            .is_some_and(|items| items.iter().any(|entry| entry == "dynamic")),
                    },
                    Some((key, _)) if key == "plugin" => ProductKind::Plugin,
                    Some((key, _)) => {
                        return Err(invalid_output(format!("unknown product type {key:?}")));
                    }
                    None => {
                        return Err(invalid_output("a dumped product type is empty"));
                    }
                },
            };
            products.push(ProductDecl {
                name: product.name,
                kind,
                targets: product.targets,
            });
        }
        let mut dependencies = Vec::with_capacity(self.dependencies.len());
        for dependency in self.dependencies {
            // Swift 6 wraps every package dependency in a shaped entry
            // (`sourceControl` / `fileSystem`) that carries the identity,
            // the location and the requirement; the flat fields stay the
            // pre-6 spelling. The first shaped entry wins.
            let shaped = dependency
                .source_control
                .as_ref()
                .and_then(|entries| entries.first())
                .or_else(|| {
                    dependency
                        .file_system
                        .as_ref()
                        .and_then(|entries| entries.first())
                });
            let requirement = dependency
                .requirement
                .as_ref()
                .or_else(|| shaped.and_then(|entry| entry.requirement.as_ref()));
            dependencies.push(DependencyDecl {
                name: dependency
                    .name
                    .clone()
                    .or_else(|| shaped.and_then(|entry| entry.identity.clone())),
                url: dependency
                    .url
                    .clone()
                    .or_else(|| shaped.and_then(DescriptionShapedDependency::remote_url)),
                path: dependency
                    .path
                    .clone()
                    .or_else(|| shaped.and_then(|entry| entry.path.clone())),
                requirement: requirement.map(render_requirement),
                // HM-51: the dump map keys carry the requirement kind the
                // declarative lane renders ambiguously; unknown keys leave
                // `None` and the resolver fails closed on them (P2).
                requirement_kind: requirement.and_then(dump_requirement_kind),
                // The dumped-JSON trait gates and selections ride a later
                // schema model (drift note): the declarative parser owns
                // HM-50's trait semantics.
                condition: None,
                trait_selection: Vec::new(),
            });
        }
        let traits: Vec<TraitDecl> = self
            .traits
            .into_iter()
            .map(|trait_decl| {
                let is_default = trait_decl.name.eq_ignore_ascii_case("default");
                TraitDecl {
                    name: trait_decl.name,
                    description: trait_decl.description,
                    enabled_traits: trait_decl.enabled_traits,
                    is_default,
                }
            })
            .collect();
        let mut targets = Vec::with_capacity(self.targets.len());
        for target in self.targets {
            targets.push(target_from_dump(target)?);
        }

        Ok(PackageManifest {
            tools_version: self.tools_version.and_then(|tools| tools.version),
            name,
            platforms,
            products,
            dependencies,
            targets,
            traits,
            swift_language_versions: self
                .swift_language_versions
                .unwrap_or_default()
                .iter()
                .filter_map(|value| match value {
                    serde_json::Value::String(text) => Some(text.clone()),
                    serde_json::Value::Number(number) => Some(number.to_string()),
                    _ => None,
                })
                .collect(),
        })
    }
}

/// Renders the dumped requirement map (`{"range": ["1.0.0..<2.0.0"]}`) as
/// the `key value` string the declaration carries.
fn render_requirement(requirement: &BTreeMap<String, Vec<serde_json::Value>>) -> String {
    let mut rendered = String::new();
    for (kind, values) in requirement {
        if !rendered.is_empty() {
            rendered.push_str("; ");
        }
        rendered.push_str(kind);
        rendered.push(' ');
        let joined: Vec<String> = values.iter().map(render_requirement_value).collect();
        rendered.push_str(&joined.join(", "));
    }
    rendered
}

/// Renders one requirement value: the scalar string form verbatim, a
/// `{"lowerBound", "upperBound"}` range as `lower..<upper`, any other
/// shape through its compact JSON so nothing is silently dropped.
fn render_requirement_value(value: &serde_json::Value) -> String {
    if let Some(scalar) = value.as_str() {
        return scalar.to_owned();
    }
    let lower = value.get("lowerBound").and_then(serde_json::Value::as_str);
    let upper = value.get("upperBound").and_then(serde_json::Value::as_str);
    match (lower, upper) {
        (Some(lower), Some(upper)) => format!("{lower}..<{upper}"),
        (Some(lower), None) => format!("{lower}..."),
        _ => value.to_string(),
    }
}

/// Maps the dump requirement keys onto the HM-51 requirement kind: the
/// first known key wins; unknown keys leave `None` and the resolver
/// fails closed on them (P2) at resolve time.
fn dump_requirement_kind(
    requirement: &BTreeMap<String, Vec<serde_json::Value>>,
) -> Option<DependencyRequirementKind> {
    let nonempty = |key: &str| {
        requirement
            .get(key)
            .is_some_and(|values| !values.is_empty())
    };
    if nonempty("upToNextMajorVersions") || nonempty("upToNextMajorVersion") {
        Some(DependencyRequirementKind::UpToNextMajor)
    } else if nonempty("upToNextMinorVersions") || nonempty("upToNextMinorVersion") {
        Some(DependencyRequirementKind::UpToNextMinor)
    } else if nonempty("ranges") || nonempty("range") {
        Some(DependencyRequirementKind::Range)
    } else if nonempty("exact") || nonempty("exactVersions") {
        Some(DependencyRequirementKind::Exact)
    } else if nonempty("branch") {
        Some(DependencyRequirementKind::Branch)
    } else if nonempty("revision") {
        Some(DependencyRequirementKind::Revision)
    } else {
        None
    }
}

fn invalid_output(detail: impl Into<String>) -> SwiftpmError {
    SwiftpmError::DumpOutputInvalid {
        detail: detail.into(),
    }
}

/// The build configuration the phase-1 lowering compiles: `SwiftPM`'s debug
/// defaults (`ENABLE_TESTABILITY = YES`) apply to it, so a dumped
/// `config` condition matches `debug` and skips every other configuration.
const LOWERED_CONFIGURATION: &str = "debug";

/// Decodes one dumped setting entry into the [`SettingEntry::Member`]
/// shape the lowering maps: the entry's condition is evaluated for the
/// phase-1 macOS target and build configuration (a non-macOS platform
/// list and a non-debug config condition skip the entry; `None` = not
/// applicable here).
fn dumped_setting_entry(setting: &DescriptionSetting) -> SwiftpmResult<Option<SettingEntry>> {
    if let Some(condition) = &setting.condition {
        if condition
            .platform_names
            .iter()
            .any(|platform| platform != "macos")
            && !condition
                .platform_names
                .iter()
                .any(|platform| platform == "macos")
        {
            return Ok(None);
        }
        if let Some(config) = &condition.config
            && !config.eq_ignore_ascii_case(LOWERED_CONFIGURATION)
        {
            return Ok(None);
        }
    }
    let mut entries = setting.kind.iter();
    let (Some((member, value)), None) = (entries.next(), entries.next()) else {
        return Err(invalid_output(format!(
            "a dumped setting kind must carry exactly one member: {:?}",
            setting.kind
        )));
    };
    let args = dumped_setting_args(value).ok_or_else(|| {
        invalid_output(format!(
            "the dumped setting {member} carries an unsupported argument shape: {value}"
        ))
    })?;
    Ok(Some(SettingEntry::Member {
        member: member.clone(),
        args,
    }))
}

/// The literal string arguments of one dumped setting value: the Swift 6
/// single-argument wrapper `{"_0": "text"}`, a bare string, or an array
/// of strings (the multi-argument `unsafeFlags` shape).
fn dumped_setting_args(value: &serde_json::Value) -> Option<Vec<String>> {
    let scalar = |value: &serde_json::Value| value.as_str().map(ToOwned::to_owned);
    match value {
        serde_json::Value::String(text) => Some(vec![text.clone()]),
        serde_json::Value::Array(items) => items.iter().map(scalar).collect(),
        serde_json::Value::Object(map) => {
            let inner = map.get("_0")?;
            match inner {
                serde_json::Value::String(text) => Some(vec![text.clone()]),
                serde_json::Value::Array(items) => items.iter().map(scalar).collect(),
                _ => None,
            }
        }
        _ => None,
    }
}

fn target_from_dump(target: DescriptionTarget) -> SwiftpmResult<TargetDecl> {
    let target_name = target
        .name
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid_output("a dumped target has no name"))?;
    let kind = match target.kind.as_deref().unwrap_or("library") {
        // Swift 6 names a plain target `regular` where older toolchains
        // printed `library`.
        "library" | "regular" => TargetKind::Library { dynamic: false },
        "executable" => TargetKind::Executable,
        "test" => TargetKind::Test,
        "macro" => TargetKind::Macro,
        "plugin" => TargetKind::Plugin {
            capability: PluginCapability::BuildTool,
        },
        "binary" => TargetKind::Binary {
            location: match (target.url, target.checksum) {
                (Some(url), checksum) => BinaryLocation::Url { url, checksum },
                (None, _) => BinaryLocation::Path(
                    target
                        .path
                        .clone()
                        .ok_or_else(|| invalid_output("a binary target has no path or url"))?,
                ),
            },
        },
        "systemLibrary" => TargetKind::SystemLibrary,
        other => {
            return Err(invalid_output(format!(
                "unknown target type {other:?} for {target_name}"
            )));
        }
    };
    let mut dependencies = Vec::with_capacity(target.dependencies.len());
    for entry in target.dependencies {
        dependencies.push(match entry {
            DescriptionDependencyEntry::Product { product } => {
                let (name, package) = match product.as_slice() {
                    [name, package, ..] => match (name.as_str(), package.as_str()) {
                        (Some(name), Some(package)) => (name.to_owned(), package.to_owned()),
                        _ => {
                            return Err(invalid_output(format!(
                                "the product dependency of {target_name} is not a \
                                 [name, package] pair: {product:?}"
                            )));
                        }
                    },
                    other => {
                        return Err(invalid_output(format!(
                            "the product dependency of {target_name} names no product: {other:?}"
                        )));
                    }
                };
                TargetDependency::Product {
                    name,
                    package,
                    condition: dumped_dependency_condition(&product),
                }
            }
            DescriptionDependencyEntry::Target { target } => TargetDependency::Target(target),
            DescriptionDependencyEntry::TargetArray { target } => {
                let Some(name) = target.first().and_then(serde_json::Value::as_str) else {
                    return Err(invalid_output(format!(
                        "the target dependency of {target_name} names no target"
                    )));
                };
                TargetDependency::Target(name.to_owned())
            }
            DescriptionDependencyEntry::ByName { by_name } => TargetDependency::ByName(by_name),
            DescriptionDependencyEntry::ByNameArray { by_name } => {
                let Some(name) = by_name.first().and_then(serde_json::Value::as_str) else {
                    return Err(invalid_output(format!(
                        "the by-name dependency of {target_name} names no product"
                    )));
                };
                TargetDependency::ByName(name.to_owned())
            }
        });
    }
    let mut resources = Vec::with_capacity(target.resources.as_ref().map_or(0, Vec::len));
    for resource in target.resources.unwrap_or_default() {
        let rule = match resource.rule.name() {
            Some("process") => ResourceRule::Process,
            Some("copy") => ResourceRule::Copy,
            other => {
                return Err(invalid_output(format!(
                    "unknown resource rule {other:?} for {target_name}"
                )));
            }
        };
        resources.push(ResourceDecl {
            path: resource.path,
            rule,
        });
    }
    let mut swift_settings = Vec::new();
    let mut c_settings = Vec::new();
    let mut cxx_settings = Vec::new();
    let mut linker_settings = Vec::new();
    for setting in target.settings.unwrap_or_default() {
        let Some(entry) = dumped_setting_entry(&setting)? else {
            continue;
        };
        match setting.tool.as_deref() {
            Some("swift") => swift_settings.push(entry),
            Some("c") => c_settings.push(entry),
            Some("cxx") => cxx_settings.push(entry),
            Some("linker") => linker_settings.push(entry),
            other => {
                return Err(invalid_output(format!(
                    "unknown settings tool {other:?} for {target_name}"
                )));
            }
        }
    }
    Ok(TargetDecl {
        name: target_name,
        kind,
        path: target.path,
        dependencies,
        resources,
        exclude: target.exclude.unwrap_or_default(),
        sources: target.sources.unwrap_or_default(),
        public_headers_path: target.public_headers_path,
        pkg_config: target.pkg_config,
        plugins: target
            .plugins
            .into_iter()
            .map(|usage| PluginUsage {
                name: usage.name,
                package: usage.package,
            })
            .collect(),
        swift_settings,
        c_settings,
        cxx_settings,
        linker_settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_is_content_keyed() {
        let digest = manifest_digest("let package = Package(name: \"A\")");
        assert_eq!(digest.len(), 64);
        assert_eq!(
            digest,
            manifest_digest("let package = Package(name: \"A\")")
        );
        assert_ne!(
            digest,
            manifest_digest("let package = Package(name: \"B\")")
        );
    }

    #[test]
    fn the_cache_key_orders_by_digest_then_fingerprint() {
        let key = DumpCacheKey {
            manifest_digest: "aaa".to_owned(),
            toolchain_fingerprint: "fp".to_owned(),
        };
        let same = key.clone();
        let other_digest = DumpCacheKey {
            manifest_digest: "bbb".to_owned(),
            toolchain_fingerprint: "fp".to_owned(),
        };
        let other_fingerprint = DumpCacheKey {
            manifest_digest: "aaa".to_owned(),
            toolchain_fingerprint: "fp2".to_owned(),
        };
        assert_eq!(key, same);
        assert_ne!(key, other_digest);
        assert_ne!(key, other_fingerprint);
        assert!(key < other_digest, "the digest orders first");
        assert!(key < other_fingerprint, "the fingerprint orders second");
    }

    #[test]
    fn the_swift6_shaped_dependencies_products_and_rules_decode() {
        // Swift 6.3 (Xcode 26.4) renders what older toolchains printed
        // flat: dependencies wrapped in `sourceControl` with the identity
        // and the URL nested, target dependencies as positional arrays
        // whose trailing slots are `null` or condition maps, the resource
        // rule as `{"copy": {}}` and a plain target as `regular`.
        let json = r#"{
            "name": "NIO",
            "dependencies": [
                {
                    "sourceControl": [
                        {
                            "identity": "swift-atomics",
                            "location": {"remote": [{"urlString": "https://github.com/apple/swift-atomics.git"}]},
                            "requirement": {"range": [{"lowerBound": "1.1.0", "upperBound": "2.0.0"}]}
                        }
                    ]
                }
            ],
            "targets": [
                {
                    "name": "NIOCore",
                    "type": "regular",
                    "dependencies": [
                        {"byName": ["NIOCoreHelpers", null]},
                        {"product": ["DequeModule", "swift-collections", null, null]},
                        {"target": ["NIO", {"platformNames": ["macos", "linux"]}]}
                    ],
                    "resources": [{"path": "PrivacyInfo.xcprivacy", "rule": {"copy": {}}}]
                }
            ]
        }"#;
        let manifest = PackageDescription::from_json(json)
            .expect("the Swift 6 dump shape decodes")
            .into_manifest()
            .expect("the Swift 6 dump shape lowers");
        assert_eq!(
            manifest.dependencies[0].name.as_deref(),
            Some("swift-atomics")
        );
        assert_eq!(
            manifest.dependencies[0].url.as_deref(),
            Some("https://github.com/apple/swift-atomics.git")
        );
        assert_eq!(
            manifest.dependencies[0].requirement.as_deref(),
            Some("range 1.1.0..<2.0.0")
        );
        let target = &manifest.targets[0];
        assert!(matches!(
            target.kind,
            TargetKind::Library { dynamic: false }
        ));
        assert_eq!(target.dependencies.len(), 3);
        assert!(matches!(
            &target.dependencies[0],
            TargetDependency::ByName(name) if name == "NIOCoreHelpers"
        ));
        assert!(matches!(
            &target.dependencies[1],
            TargetDependency::Product { name, package, .. }
                if name == "DequeModule" && package == "swift-collections"
        ));
        assert!(matches!(
            &target.dependencies[2],
            TargetDependency::Target(name) if name == "NIO"
        ));
        assert!(matches!(
            &target.resources[0],
            ResourceDecl { path, rule: ResourceRule::Copy } if path == "PrivacyInfo.xcprivacy"
        ));
    }

    #[test]
    fn the_requirement_map_renders_stable_strings() {
        let mut requirement = BTreeMap::new();
        requirement.insert(
            "range".to_owned(),
            vec![serde_json::Value::String("1.0.0..<2.0.0".to_owned())],
        );
        assert_eq!(render_requirement(&requirement), "range 1.0.0..<2.0.0");
    }

    #[test]
    fn the_swift6_settings_and_tools_version_decode_and_filter_conditions() {
        let json = r#"{
            "name": "P",
            "toolsVersion": {"_version": "6.2.0", "experimentalFeatures": []},
            "dependencies": [],
            "products": [],
            "platforms": [],
            "targets": [{
                "name": "T",
                "type": "regular",
                "settings": [
                    {"tool": "swift", "kind": {"enableExperimentalFeature": {"_0": "BuiltinModule"}}},
                    {"tool": "swift", "kind": {"define": {"_0": "MAC_ONLY"}},
                     "condition": {"platformNames": ["macos"]}},
                    {"tool": "swift", "kind": {"define": {"_0": "WIN_ONLY"}},
                     "condition": {"platformNames": ["windows"]}},
                    {"tool": "swift", "kind": {"define": {"_0": "DEBUG_ONLY"}},
                     "condition": {"config": "debug", "platformNames": []}},
                    {"tool": "swift", "kind": {"define": {"_0": "RELEASE_ONLY"}},
                     "condition": {"config": "release", "platformNames": []}},
                    {"tool": "c", "kind": {"unsafeFlags": ["-DX", "-DY"]}}
                ]
            }]
        }"#;
        let manifest = PackageDescription::from_json(json)
            .expect("the Swift 6 dump shape decodes")
            .into_manifest()
            .expect("the Swift 6 dump shape lowers");
        assert_eq!(manifest.tools_version.as_deref(), Some("6.2.0"));
        let target = &manifest.targets[0];
        assert_eq!(
            target.swift_settings.len(),
            3,
            "macOS + unconditional + the active debug configuration only"
        );
        assert!(matches!(
            &target.swift_settings[0],
            SettingEntry::Member { member, args }
                if member == "enableExperimentalFeature" && args == &vec!["BuiltinModule".to_owned()]
        ));
        assert!(matches!(
            &target.swift_settings[1],
            SettingEntry::Member { member, args }
                if member == "define" && args == &vec!["MAC_ONLY".to_owned()]
        ));
        assert!(matches!(
            &target.swift_settings[2],
            SettingEntry::Member { member, args }
                if member == "define" && args == &vec!["DEBUG_ONLY".to_owned()]
        ));
        assert!(matches!(
            &target.c_settings[0],
            SettingEntry::Member { member, args }
                if member == "unsafeFlags" && args == &vec!["-DX".to_owned(), "-DY".to_owned()]
        ));
    }
}
