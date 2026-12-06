//! The `swift package dump-package` fallback (docs/ARCHITECTURE.md §12,
//! HM-08 A1): manifests outside the declarative subset are dumped through
//! the [`ToolDriver`](hbr_toolchain::`ToolDriver`) seam with a §6-scrubbed
//! env, keyed by the BLAKE3 digest of the manifest text.
//!
//! The digest is the CAS seam: HM-09+ and the CLI own the global CAS
//! store, so this crate ships the digest plus a per-process
//! [`DumpCache`] memo keyed on it; the key format matches the CAS blob
//! digest exactly, so a future store can take over without an interface
//! change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};
use serde::Deserialize;

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{
    DependencyDecl, PackageManifest, PlatformDecl, ProductDecl, ProductKind, ResourceDecl,
    ResourceRule, TargetDecl, TargetDependency, TargetKind,
};

/// The BLAKE3 hex digest of the manifest text — the key the CAS stores
/// dump results under (HM-08 plan: "CAS-cached by manifest digest").
#[must_use]
pub fn manifest_digest(manifest_text: &str) -> String {
    blake3::hash(manifest_text.as_bytes()).to_hex().to_string()
}

/// The `dump-package` request argv.
const DUMP_ARGV: [&str; 3] = ["swift", "package", "dump-package"];

fn dumped_manifest(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
) -> SwiftpmResult<serde_json::Value> {
    // §6: the child sees exactly the whitelist; TMPDIR is redirected under
    // the per-repo state root (.hobereau/, §7).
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
    serde_json::from_slice(&response.stdout).map_err(|error| SwiftpmError::DumpOutputInvalid {
        detail: format!("stdout is not valid JSON: {error}"),
    })
}

/// Dumps the package through the `ToolDriver` seam and parses the output
/// into a [`PackageManifest`]. One invocation per call — memoize with
/// [`DumpCache`] when the same manifest text is dumped repeatedly.
///
/// # Errors
///
/// [`SwiftpmError::DumpFailed`] (`HBR-0504`) when the subprocess fails,
/// [`SwiftpmError::DumpOutputInvalid`] (`HBR-0505`) when the output does
/// not match the dump schema.
pub fn load_package(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    manifest_text: &str,
) -> SwiftpmResult<PackageManifest> {
    // One-shot path: the memo dies with this call, but the digest keying
    // matches the CAS contract so results stay portable.
    DumpCache::new().dump(driver, package_root, raw_env, manifest_text)
}

/// A per-process memo of dump results keyed by [`manifest_digest`]. The
/// global CAS store takes over in the CLI milestone (HM-12) without an
/// interface change: the key is already the blob digest.
#[derive(Debug, Default)]
pub struct DumpCache {
    entries: BTreeMap<String, PackageManifest>,
}

impl DumpCache {
    /// Creates an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The manifest for `manifest_text`, dumped through the seam on a
    /// cache miss.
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
    ) -> SwiftpmResult<PackageManifest> {
        let digest = manifest_digest(manifest_text);
        if let Some(cached) = self.entries.get(&digest) {
            return Ok(cached.clone());
        }
        let dumped = dumped_manifest(driver, package_root, raw_env)?;
        let manifest = manifest_from_dump(&dumped)?;
        self.entries.insert(digest, manifest.clone());
        Ok(manifest)
    }
}

/// The `dump-package` JSON schema subset this crate parses.
#[derive(Deserialize, Default)]
#[serde(default)]
struct DumpJson {
    name: Option<String>,
    platforms: Vec<DumpPlatform>,
    products: Vec<DumpProduct>,
    dependencies: Vec<DumpDependency>,
    targets: Vec<DumpTarget>,
}

#[derive(Deserialize)]
struct DumpPlatform {
    platform: String,
    version: Option<String>,
}

#[derive(Deserialize)]
struct DumpProduct {
    name: String,
    #[serde(default = "default_library")]
    r#type: String,
    #[serde(default)]
    targets: Vec<String>,
}

fn default_library() -> String {
    "library".to_owned()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DumpDependency {
    name: Option<String>,
    url: Option<String>,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(default)]
struct DumpTarget {
    name: Option<String>,
    #[serde(rename = "type", default = "default_library")]
    r#type: String,
    path: Option<String>,
    dependencies: Vec<DumpDependencyEntry>,
    resources: Option<Vec<DumpResource>>,
}

impl Default for DumpTarget {
    fn default() -> Self {
        DumpTarget {
            name: None,
            r#type: default_library(),
            path: None,
            dependencies: Vec::new(),
            resources: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DumpDependencyEntry {
    Product { product: Vec<String> },
    Target { target: String },
    ByName { by_name: String },
}

#[derive(Deserialize)]
struct DumpResource {
    path: String,
    #[serde(default = "default_process")]
    rule: String,
}

fn default_process() -> String {
    "process".to_owned()
}

/// Converts one dumped target into the internal declaration.
fn target_from_dump(target: DumpTarget) -> SwiftpmResult<TargetDecl> {
    let target_name = target
        .name
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid_output("a dumped target has no name"))?;
    let kind = match target.r#type.as_str() {
        "library" => TargetKind::Library { dynamic: false },
        "executable" => TargetKind::Executable,
        "test" => TargetKind::Test,
        other => {
            return Err(invalid_output(format!(
                "unknown target type {other:?} for {target_name}"
            )));
        }
    };
    let mut dependencies = Vec::with_capacity(target.dependencies.len());
    for entry in target.dependencies {
        dependencies.push(match entry {
            DumpDependencyEntry::Product { product } => {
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
            DumpDependencyEntry::Target { target } => TargetDependency::Target(target),
            DumpDependencyEntry::ByName { by_name } => TargetDependency::ByName(by_name),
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
        exclude: Vec::new(),
    })
}

fn invalid_output(detail: impl Into<String>) -> SwiftpmError {
    SwiftpmError::DumpOutputInvalid {
        detail: detail.into(),
    }
}

/// Converts the dumped JSON into the internal manifest shape.
fn manifest_from_dump(dump: &serde_json::Value) -> SwiftpmResult<PackageManifest> {
    let parsed: DumpJson = serde_json::from_value(dump.clone())
        .map_err(|error| invalid_output(format!("schema mismatch: {error}")))?;
    let name = parsed
        .name
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid_output("the dump has no package name"))?;

    let platforms = parsed
        .platforms
        .into_iter()
        .map(|platform| PlatformDecl {
            name: platform.platform,
            version: platform.version,
        })
        .collect();
    let mut products = Vec::with_capacity(parsed.products.len());
    for product in parsed.products {
        let kind = match product.r#type.as_str() {
            "library" => ProductKind::Library { dynamic: false },
            "executable" => ProductKind::Executable,
            other => {
                return Err(invalid_output(format!("unknown product type {other:?}")));
            }
        };
        products.push(ProductDecl {
            name: product.name,
            kind,
            targets: product.targets,
        });
    }
    let dependencies = parsed
        .dependencies
        .into_iter()
        .map(|dependency| DependencyDecl {
            name: dependency.name,
            url: dependency.url,
            path: dependency.path,
            requirement: None,
        })
        .collect();
    let mut targets = Vec::with_capacity(parsed.targets.len());
    for target in parsed.targets {
        targets.push(target_from_dump(target)?);
    }

    Ok(PackageManifest {
        tools_version: None,
        name,
        platforms,
        products,
        dependencies,
        targets,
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
}
