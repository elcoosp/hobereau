//! The binary-target consumption seam (HM-50, milestones/HM-50.md):
//! remote `.binaryTarget` artifacts resolve through their declared
//! SHA-256 checksum (A1: "A binary target download is verified against
//! its declared checksum before use; mismatch is a typed diagnostic and
//! nothing is extracted"), download over the [`hbr_exec::ToolDriver`]
//! seam (`curl` — the §5.4-sanctioned spawn path, so the network edge is
//! a real tool invocation, never an in-process client), cache in the
//! [`hbr_cas::CasStore`] content family (HM-10: "Downloads cached in
//! CAS"), extract with the real `unzip` driven through the same seam,
//! and skip both steps when the artifact is already cached (A3:
//! "Network access occurs only for declared URLs and is skipped on cache
//! hit" — the declared URL is the only URL the seam ever names, and the
//! cache is the ledger record plus the content-addressed artifact
//! directory).
//!
//! The cache layout mirrors the [`CheckoutLedger`](crate::CheckoutLedger)
//! precedent: a per-process ledger keyed by the artifact identity
//! (BLAKE3 over `url` + checksum — the declared SHA-256 pins the bytes,
//! the BLAKE3 digest keys the directory) whose bytes live in the CAS
//! content family; the global-store persistence story is the same
//! HM-30 hand-off the checkout ledger documented.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_cas::CasStore;
use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};
use sha2::{Digest as _, Sha256};

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{BinaryLocation, PackageManifest, TargetKind};

/// The request tag recorded on every binary-lane invocation (the journal
/// evidence that download and extraction are the only network/filesystem
/// tool calls, HM-50 A3).
const BINARY_TAG: &str = "swiftpm-binary";

/// The extension `SwiftPM` requires of a vendored (path) binary target.
const XCFRAMEWORK_EXT: &str = "xcframework";

/// The other artifact layout `SwiftPM` accepts for a remote binary target
/// (SE-0305's artifact bundle). The phase-1 binary lane does not consume
/// it yet, so it is named in the fail-closed diagnostic.
const ARTIFACT_BUNDLE_EXT: &str = "artifactbundle";

/// The BLAKE3 hex digest of a remote artifact's immutable identity: the
/// (url, checksum) pair. The declared checksum pins the exact bytes, so
/// the identity is the skip key and the artifact directory name (the
/// [`CheckoutLedger`](crate::CheckoutLedger) `checkout_digest`
/// precedent).
#[must_use]
pub fn binary_artifact_digest(url: &str, checksum: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(url.as_bytes());
    hasher.update(b"\0");
    hasher.update(checksum.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// The ledger record of one verified binary artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactRecord {
    /// The URL the archive was downloaded from.
    pub url: String,
    /// The declared SHA-256 checksum the archive verified against.
    pub checksum: String,
    /// The CAS content digest (BLAKE3 hex) of the verified archive bytes.
    pub content_digest: String,
    /// The extracted artifact directory under the artifacts root, named
    /// by [`binary_artifact_digest`].
    pub artifact_dir: PathBuf,
}

/// The per-process ledger of verified binary artifacts, keyed by binary
/// target name (`SwiftPM` keys binary targets by name too). A resolve
/// whose (url, checksum) matches a recorded identity skips the download
/// and the extraction entirely — zero subprocess calls (HM-50 A3).
#[derive(Debug, Default)]
pub struct ArtifactLedger {
    records: BTreeMap<String, ArtifactRecord>,
}

impl ArtifactLedger {
    /// Creates an empty ledger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many binary targets hold verified artifacts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the ledger is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The record for a binary target, when one is verified.
    #[must_use]
    pub fn record_for(&self, identity: &str) -> Option<&ArtifactRecord> {
        self.records.get(identity)
    }

    /// Whether an artifact with exactly this (url, checksum) identity is
    /// already verified — the skip evidence callers journal before
    /// driving the seam (HM-50 A3).
    #[must_use]
    pub fn contains(&self, url: &str, checksum: &str) -> bool {
        self.records
            .values()
            .any(|record| record.url == url && record.checksum == checksum)
    }

    fn record(
        &mut self,
        identity: &str,
        url: &str,
        checksum: &str,
        content_digest: &str,
        artifact_dir: PathBuf,
    ) {
        self.records.insert(
            identity.to_owned(),
            ArtifactRecord {
                url: url.to_owned(),
                checksum: checksum.to_owned(),
                content_digest: content_digest.to_owned(),
                artifact_dir,
            },
        );
    }
}

/// One resolved binary target of a package (HM-50 scope).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BinaryArtifact {
    /// A vendored artifact next to the package: verified for existence,
    /// never fetched.
    Path {
        /// The binary target's name.
        identity: String,
        /// The declared path, resolved against the package root.
        path: PathBuf,
    },
    /// A remote artifact honored through its declared checksum.
    Verified {
        /// The binary target's name.
        identity: String,
        /// The declared URL (the only URL the seam ever names, A3).
        url: String,
        /// The declared SHA-256 checksum the bytes verified against.
        checksum: String,
        /// Whether this resolve performed the fetch (`false` = the
        /// ledger record or the extracted artifact directory hit).
        fetched: bool,
        /// The extracted artifact directory under the artifacts root.
        artifact_dir: PathBuf,
        /// The CAS content digest (BLAKE3 hex) of the verified archive.
        content_digest: String,
    },
}

/// The outcome of resolving a package manifest's binary targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactResolution {
    /// One entry per declared binary target, in declaration order.
    pub artifacts: Vec<BinaryArtifact>,
}

/// The §A.6-scrubbed spawn context for the binary lane: driver, package
/// root and raw env ride together (the `GitSeam` precedent).
struct BinarySeam<'a> {
    driver: &'a dyn ToolDriver,
    package_root: &'a Path,
    raw_env: &'a BTreeMap<String, String>,
}

impl BinarySeam<'_> {
    /// Runs one tool invocation through the seam with the §A.6-scrubbed
    /// env.
    fn run(&self, argv: &[&str], cwd: &Path) -> SwiftpmResult<Vec<u8>> {
        let tmp_dir = self.package_root.join(".hobereau").join("tmp");
        let env = EnvPolicy::from_env(self.raw_env, &tmp_dir).scrub();
        let request = ToolRequest {
            argv: argv.iter().map(ToString::to_string).collect(),
            env,
            cwd: cwd.to_path_buf(),
            tag: BINARY_TAG.to_owned(),
            ..ToolRequest::default()
        };
        let stage = argv.first().map_or("", |argv0| argv0.as_ref());
        let response = self.driver.run(&request).map_err(|diagnostic| {
            SwiftpmError::BinaryArtifactInvalid {
                detail: format!(
                    "{stage}: the ToolDriver seam refused the invocation: {diagnostic:?}"
                ),
            }
        })?;
        if response.exit != 0 {
            return Err(SwiftpmError::BinaryArtifactInvalid {
                detail: format!(
                    "{} exited {} with stderr: {}",
                    stage,
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            });
        }
        Ok(response.stdout)
    }
}

/// Validates a declared checksum's form: 64 hexadecimal characters (the
/// SHA-256 digest hex `SwiftPM` requires). Returns the normalized form.
fn normalize_checksum(raw: &str) -> SwiftpmResult<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let hex_ok = trimmed.len() == 64
        && trimmed
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !hex_ok {
        return Err(SwiftpmError::BinaryArtifactInvalid {
            detail: format!(
                "the declared checksum {raw:?} is not 64 hexadecimal SHA-256 characters"
            ),
        });
    }
    Ok(trimmed)
}

/// The SHA-256 hex of the downloaded bytes (the declared-checksum
/// recipe).
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Downloads the archive for `url` through the seam and verifies it
/// against `checksum` (HM-50 A1): the mismatch is a typed diagnostic and
/// nothing is extracted. On match the verified bytes ride the CAS
/// content family (HM-10) and the returned content digest keys the
/// record.
fn download_and_verify(
    seam: &BinarySeam<'_>,
    identity: &str,
    url: &str,
    checksum: &str,
    cas: &CasStore,
) -> SwiftpmResult<(String, Vec<u8>)> {
    let body = seam.run(
        &[
            "curl",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--",
            url,
        ],
        seam.package_root,
    )?;
    if body.is_empty() {
        return Err(SwiftpmError::BinaryArtifactInvalid {
            detail: format!("the download for {identity} from {url} came back empty"),
        });
    }
    let observed = sha256_hex(&body);
    if observed != checksum {
        return Err(SwiftpmError::BinaryChecksumMismatch {
            detail: format!(
                "the download for {identity} from {url} hashes to {observed} but the manifest \
                 declares {checksum}"
            ),
        });
    }
    let digest = cas
        .put_content(&body)
        .map_err(|error| SwiftpmError::BinaryArtifactInvalid {
            detail: format!("the verified archive could not enter the CAS: {error}"),
        })?;
    Ok((digest.to_hex(), body))
}

/// Extracts the verified archive into the artifacts root under the
/// identity digest: the real `unzip` runs through the seam into a
/// `.partial` staging directory that renames into place only on success
/// (a failed extraction never leaves a half-cache behind). The hardened
/// zip hardening (entry-name sanitization, symlink and bomb policy) is
/// the shared safe extractor HM-123 lands; this seam drives the platform
/// `unzip` and stages atomically around it.
fn extract_verified(
    seam: &BinarySeam<'_>,
    artifacts_root: &Path,
    identity_digest: &str,
    archive: &[u8],
) -> SwiftpmResult<PathBuf> {
    let final_dir = artifacts_root.join(identity_digest);
    if final_dir.is_dir() {
        return Ok(final_dir); // the extracted artifact IS the cache hit
    }
    let tmp_dir = seam.package_root.join(".hobereau").join("tmp");
    std::fs::create_dir_all(&tmp_dir).map_err(|error| SwiftpmError::BinaryArtifactInvalid {
        detail: format!("the staging directory could not be created: {error}"),
    })?;
    let archive_path = tmp_dir.join(format!("artifact-{identity_digest}.zip"));
    std::fs::write(&archive_path, archive).map_err(|error| {
        SwiftpmError::BinaryArtifactInvalid {
            detail: format!("the verified archive could not be staged: {error}"),
        }
    })?;
    let staging = artifacts_root.join(format!("{identity_digest}.partial"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|error| SwiftpmError::BinaryArtifactInvalid {
        detail: format!("the extraction directory could not be created: {error}"),
    })?;
    // The extraction runs with its cwd AT the artifacts root: the
    // destination directory is relative to it, so the invocation carries
    // no layout knowledge beyond the identity digest.
    let outcome = seam.run(
        &[
            "unzip",
            "-q",
            "-o",
            &archive_path.display().to_string(),
            "-d",
            &staging.display().to_string(),
        ],
        artifacts_root,
    );
    if let Err(error) = outcome {
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_file(&archive_path);
        return Err(error);
    }
    std::fs::rename(&staging, &final_dir).map_err(|error| {
        let _ = std::fs::remove_dir_all(&staging);
        SwiftpmError::BinaryArtifactInvalid {
            detail: format!("the extracted artifact could not move into place: {error}"),
        }
    })?;
    Ok(final_dir)
}

/// Resolves every declared `.binaryTarget` of `manifest` (HM-50): vendored
/// path targets verify their `.xcframework` on disk (no network), remote
/// targets verify their declared SHA-256 checksum before use (A1) and
/// cache in the CAS (HM-10), and any resolve whose identity is already in
/// `ledger` — or whose extracted artifact directory already sits in
/// `artifacts_root` — skips the fetch entirely (A3).
///
/// # Errors
///
/// [`SwiftpmError::BinaryArtifactInvalid`] (`HBR-0518`) for a malformed
/// checksum, a missing or mis-typed vendored path, or a failed
/// download/extraction step, and
/// [`SwiftpmError::BinaryChecksumMismatch`] (`HBR-0517`) when the
/// downloaded bytes do not hash to the declared checksum (nothing is
/// extracted, nothing cached).
pub fn resolve_binary_artifacts(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    manifest: &PackageManifest,
    cas: &CasStore,
    artifacts_root: &Path,
    ledger: &mut ArtifactLedger,
) -> SwiftpmResult<ArtifactResolution> {
    let seam = BinarySeam {
        driver,
        package_root,
        raw_env,
    };
    let mut artifacts = Vec::new();
    for target in &manifest.targets {
        let TargetKind::Binary { location } = &target.kind else {
            continue;
        };
        match location {
            BinaryLocation::Path(path) => {
                let resolved = package_root.join(path);
                let is_framework = resolved
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(XCFRAMEWORK_EXT));
                if !is_framework || !resolved.is_dir() {
                    return Err(SwiftpmError::BinaryArtifactInvalid {
                        detail: format!(
                            "the vendored binary target {} declares {} which is not an \
                             .xcframework directory next to the package",
                            target.name, path
                        ),
                    });
                }
                artifacts.push(BinaryArtifact::Path {
                    identity: target.name.clone(),
                    path: resolved,
                });
            }
            BinaryLocation::Url { url, checksum } => {
                let checksum = normalize_checksum(checksum.as_deref().unwrap_or_default())?;
                let identity_digest = binary_artifact_digest(url, &checksum);
                let artifact_dir = artifacts_root.join(&identity_digest);
                let hit = ledger.contains(url, &checksum) || artifact_dir.is_dir();
                if hit {
                    let content_digest = ledger
                        .record_for(&target.name)
                        .map(|record| record.content_digest.clone())
                        .unwrap_or_default();
                    artifacts.push(BinaryArtifact::Verified {
                        identity: target.name.clone(),
                        url: url.clone(),
                        checksum,
                        fetched: false,
                        artifact_dir,
                        content_digest,
                    });
                    continue;
                }
                let (content_digest, body) =
                    download_and_verify(&seam, &target.name, url, &checksum, cas)?;
                let artifact_dir =
                    extract_verified(&seam, artifacts_root, &identity_digest, &body)?;
                ledger.record(
                    &target.name,
                    url,
                    &checksum,
                    &content_digest,
                    artifact_dir.clone(),
                );
                artifacts.push(BinaryArtifact::Verified {
                    identity: target.name.clone(),
                    url: url.clone(),
                    checksum,
                    fetched: true,
                    artifact_dir,
                    content_digest,
                });
            }
        }
    }
    Ok(ArtifactResolution { artifacts })
}

/// Locates the `.xcframework` a verified binary artifact extracted
/// (`SwiftPM`'s layout rule: the archive root carries exactly one
/// `.xcframework` — or, per SE-0305, one `.artifactbundle`, never both).
///
/// # Errors
///
/// [`SwiftpmError::BinaryArtifactLayoutUnsupported`] (`HBR-0529`) when the
/// extracted directory carries no `.xcframework` at its root (the entries
/// found are named), several, both an `.xcframework` and an
/// `.artifactbundle`, or an `.artifactbundle` — the phase-1 binary lane
/// consumes only the `.xcframework` layout, so the bundle fails closed
/// naming the missing capability.
pub fn locate_xcframework(artifact_dir: &Path, identity: &str) -> SwiftpmResult<PathBuf> {
    let listing =
        std::fs::read_dir(artifact_dir).map_err(|error| SwiftpmError::BinaryArtifactInvalid {
            detail: format!(
                "the extracted artifact directory of {identity} could not be listed: {error}"
            ),
        })?;
    let mut entries: Vec<PathBuf> = listing
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    let kind = |ext: &str| -> Vec<PathBuf> {
        entries
            .iter()
            .filter(|entry| {
                entry.is_dir()
                    && entry
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case(ext))
            })
            .cloned()
            .collect()
    };
    let frameworks = kind(XCFRAMEWORK_EXT);
    let bundles = kind(ARTIFACT_BUNDLE_EXT);
    let names = |paths: &[PathBuf]| -> String {
        paths
            .iter()
            .map(|path| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    if frameworks.len() == 1 && bundles.is_empty() {
        return Ok(frameworks[0].clone());
    }
    let detail = if !frameworks.is_empty() && !bundles.is_empty() {
        format!(
            "{identity} carries both an .xcframework ({}) and an .artifactbundle ({}); \
             SwiftPM allows one artifact per binary target",
            names(&frameworks),
            names(&bundles)
        )
    } else if !bundles.is_empty() {
        format!(
            "{identity} ships an .artifactbundle ({}); artifact bundles are not consumed by \
             the phase-1 binary lane — export an .xcframework instead",
            names(&bundles)
        )
    } else if frameworks.len() > 1 {
        format!(
            "{identity} carries several .xcframework directories ({}); SwiftPM requires \
             exactly one at the archive root",
            names(&frameworks)
        )
    } else {
        let entries: Vec<String> = entries
            .iter()
            .map(|path| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        format!(
            "{identity} carries no .xcframework directory at the archive root (entries: [{}])",
            entries.join(", ")
        )
    };
    Err(SwiftpmError::BinaryArtifactLayoutUnsupported { detail })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch artifact root named per test (no wall-clock in anything).
    fn scratch(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("hbr-swiftpm-binary-{label}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch root");
        root
    }

    #[test]
    fn locate_xcframework_accepts_one_xcframework_at_the_root() {
        let root = scratch("layout-ok");
        std::fs::create_dir_all(root.join("Sparkle.xcframework/macos-arm64")).expect("slice");
        std::fs::create_dir_all(root.join("bin")).expect("sibling");
        let found = locate_xcframework(&root, "Sparkle").expect("the xcframework is located");
        assert_eq!(found, root.join("Sparkle.xcframework"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn locate_xcframework_names_the_missing_xcframework() {
        let root = scratch("layout-none");
        std::fs::create_dir_all(root.join("bin")).expect("sibling");
        let error = locate_xcframework(&root, "Sparkle").expect_err("no xcframework fails closed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0529");
        let message = error.diagnostic().message().to_owned();
        assert!(
            message.contains("Sparkle") && message.contains("no .xcframework"),
            "{message}"
        );
    }

    #[test]
    fn locate_xcframework_refuses_an_artifact_bundle_naming_the_capability() {
        let root = scratch("layout-bundle");
        std::fs::create_dir_all(root.join("Sparkle.artifactbundle/info.json")).expect("bundle");
        let error =
            locate_xcframework(&root, "Sparkle").expect_err("an artifact bundle fails closed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0529");
        let message = error.diagnostic().message().to_owned();
        assert!(
            message.contains(".artifactbundle") && message.contains("not consumed"),
            "{message}"
        );
    }

    #[test]
    fn locate_xcframework_refuses_both_layouts_and_several_xcframeworks() {
        let both = scratch("layout-both");
        std::fs::create_dir_all(both.join("A.xcframework")).expect("xcframework");
        std::fs::create_dir_all(both.join("B.artifactbundle")).expect("bundle");
        let error = locate_xcframework(&both, "Pkg").expect_err("both layouts fail closed");
        assert!(
            error
                .diagnostic()
                .message()
                .contains("both an .xcframework")
        );
        let _ = std::fs::remove_dir_all(&both);

        let several = scratch("layout-several");
        std::fs::create_dir_all(several.join("A.xcframework")).expect("first");
        std::fs::create_dir_all(several.join("B.xcframework")).expect("second");
        let error = locate_xcframework(&several, "Pkg").expect_err("several fail closed");
        let message = error.diagnostic().message().to_owned();
        assert!(
            message.contains("several .xcframework") && message.contains("A.xcframework"),
            "{message}"
        );
        let _ = std::fs::remove_dir_all(&several);
    }
}
