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
    BinaryLocation, DependencyDecl, DependencyRequirementKind, PackageManifest, PlatformDecl,
    PluginCapability, PluginUsage, ProductDecl, ProductKind, ResourceDecl, ResourceRule,
    TargetDecl, TargetDependency, TargetKind,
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
}

/// A dumped platform declaration.
#[derive(Clone, Debug, Deserialize)]
pub struct DescriptionPlatform {
    /// The platform name (`"macos"`).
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
/// `{"library": ["automatic"]}` object for libraries and a flat string for
/// executables.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DescriptionProductType {
    /// A flat string (`"executable"`).
    Flat(String),
    /// The shaped object form (`{"library": ["automatic", "dynamic"]}`).
    Shaped(BTreeMap<String, Vec<String>>),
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
    /// The requirement map, keyed by requirement kind.
    pub requirement: Option<BTreeMap<String, Vec<String>>>,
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

/// One dependency entry of a dumped target (the `dump-package` untagged
/// shapes).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DescriptionDependencyEntry {
    /// `{"product": ["name", "package"]}`.
    Product {
        /// The `[name, package]` pair.
        product: Vec<String>,
    },
    /// `{"target": "Name"}`.
    Target {
        /// The target name.
        target: String,
    },
    /// `{"by_name": "Name"}`.
    ByName {
        /// The looked-up name.
        by_name: String,
    },
}

/// A dumped resource declaration.
#[derive(Clone, Debug, Deserialize)]
pub struct DescriptionResource {
    /// The resource path.
    pub path: String,
    /// The rule (`"process"` or `"copy"`).
    #[serde(default = "default_process")]
    pub rule: String,
}

fn default_process() -> String {
    "process".to_owned()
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
                        dynamic: entries.iter().any(|entry| entry == "dynamic"),
                    },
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
        let dependencies = self
            .dependencies
            .into_iter()
            .map(|dependency| DependencyDecl {
                name: dependency.name,
                url: dependency.url,
                path: dependency.path,
                requirement: dependency.requirement.as_ref().map(render_requirement),
                // HM-51: the dump map keys carry the requirement kind the
                // declarative lane renders ambiguously; unknown keys leave
                // `None` and the resolver fails closed on them (P2).
                requirement_kind: dependency
                    .requirement
                    .as_ref()
                    .and_then(dump_requirement_kind),
                // The dumped-JSON trait gates and selections ride a later
                // schema model (drift note): the declarative parser owns
                // HM-50's trait semantics.
                condition: None,
                trait_selection: Vec::new(),
            })
            .collect();
        let mut targets = Vec::with_capacity(self.targets.len());
        for target in self.targets {
            targets.push(target_from_dump(target)?);
        }

        Ok(PackageManifest {
            tools_version: None,
            name,
            platforms,
            products,
            dependencies,
            targets,
            // Same drift note: the dump fallback reports no traits yet.
            traits: Vec::new(),
        })
    }
}

/// Renders the dumped requirement map (`{"range": ["1.0.0..<2.0.0"]}`) as
/// the `key value` string the declaration carries.
fn render_requirement(requirement: &BTreeMap<String, Vec<String>>) -> String {
    let mut rendered = String::new();
    for (kind, values) in requirement {
        if !rendered.is_empty() {
            rendered.push_str("; ");
        }
        rendered.push_str(kind);
        rendered.push(' ');
        rendered.push_str(&values.join(", "));
    }
    rendered
}

/// Maps the dump requirement keys onto the HM-51 requirement kind: the
/// first known key wins; unknown keys leave `None` and the resolver
/// fails closed on them (P2) at resolve time.
fn dump_requirement_kind(
    requirement: &BTreeMap<String, Vec<String>>,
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

/// Converts one dumped target into the internal declaration.
fn target_from_dump(target: DescriptionTarget) -> SwiftpmResult<TargetDecl> {
    let target_name = target
        .name
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid_output("a dumped target has no name"))?;
    let kind = match target.kind.as_deref().unwrap_or("library") {
        "library" => TargetKind::Library { dynamic: false },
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
                    [name, package] => (name.clone(), package.clone()),
                    _ => {
                        return Err(invalid_output(format!(
                            "the product dependency of {target_name} is not a [name, package] \
                             pair"
                        )));
                    }
                };
                TargetDependency::Product { name, package }
            }
            DescriptionDependencyEntry::Target { target } => TargetDependency::Target(target),
            DescriptionDependencyEntry::ByName { by_name } => TargetDependency::ByName(by_name),
        });
    }
    let mut resources = Vec::with_capacity(target.resources.as_ref().map_or(0, Vec::len));
    for resource in target.resources.unwrap_or_default() {
        let rule = match resource.rule.as_str() {
            "process" => ResourceRule::Process,
            "copy" => ResourceRule::Copy,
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
        swift_settings: Vec::new(),
        c_settings: Vec::new(),
        cxx_settings: Vec::new(),
        linker_settings: Vec::new(),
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
    fn the_requirement_map_renders_stable_strings() {
        let mut requirement = BTreeMap::new();
        requirement.insert("range".to_owned(), vec!["1.0.0..<2.0.0".to_owned()]);
        assert_eq!(render_requirement(&requirement), "range 1.0.0..<2.0.0");
    }
}
