//! The dependency resolution and fetch seam (HM-22, docs/ARCHITECTURE.md
//! §A.6 Tools contract): remote dependencies resolve through
//! `Package.resolved` pins (HM-22 A2: unpinned fails closed), fetch runs
//! as real `git` invocations through the [`hbr_exec::ToolDriver`] seam
//! with a §A.6-scrubbed env into `<cache>/repos` (HM-22 A3), the checkout
//! is verified against the pinned revision (HM-22 A1), and a checkout
//! whose (url, revision) digest is already in the [`CheckoutLedger`]
//! performs zero subprocess calls (HM-22 A3: "skipped when the checkout
//! digest matches the pin").
//!
//! Local path dependencies need no pin and no fetch (HM-22 scope). The
//! ledger is the CAS hand-off seam (the [`DumpCache`](crate::DumpCache)
//! precedent): HM-30 and the global CAS store take over persistence
//! without an interface change, because the digest is already the BLAKE3
//! blob digest format.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};

use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::PackageManifest;
use crate::resolved::{PackageResolved, PinKind, identity_for_url};

/// The fetch request tag recorded on every git invocation (the journal
/// evidence that fetch is the only network I/O, HM-22 A3).
const FETCH_TAG: &str = "swiftpm-fetch";

/// The BLAKE3 hex digest of a checkout's immutable identity: the
/// (url, revision) pair. An immutable revision fetched from the same URL
/// produces the same bytes, so the digest is the skip key (HM-22 A3).
#[must_use]
pub fn checkout_digest(url: &str, revision: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(url.as_bytes());
    hasher.update(b"\0");
    hasher.update(revision.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// The ledger record of one verified checkout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckoutRecord {
    /// The repository URL the checkout came from.
    pub url: String,
    /// The revision the checkout was verified against.
    pub revision: String,
    /// The [`checkout_digest`] of the (url, revision) pair.
    pub digest: String,
    /// The checkout directory under `<cache>/repos`.
    pub path: PathBuf,
}

/// The per-process ledger of verified checkouts, keyed by package
/// identity (`SwiftPM` keys pins by identity too). A resolve whose pin
/// matches a recorded (url, revision) digest skips the fetch entirely —
/// zero subprocess calls (HM-22 A3). The global CAS store takes over
/// persistence in the CLI milestone (HM-30) without an interface change.
#[derive(Debug, Default)]
pub struct CheckoutLedger {
    records: BTreeMap<String, CheckoutRecord>,
}

impl CheckoutLedger {
    /// Creates an empty ledger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many identities have verified checkouts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the ledger is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The record for an identity, when one is verified.
    #[must_use]
    pub fn record_for(&self, identity: &str) -> Option<&CheckoutRecord> {
        self.records.get(identity)
    }

    /// Whether a checkout with exactly this (url, revision) identity is
    /// already verified — the skip evidence callers journal before driving
    /// the seam (HM-22 A3).
    #[must_use]
    pub fn contains(&self, url: &str, revision: &str) -> bool {
        let digest = checkout_digest(url, revision);
        self.records.values().any(|record| record.digest == digest)
    }

    fn record(
        &mut self,
        identity: &str,
        url: &str,
        revision: &str,
        path: PathBuf,
    ) -> CheckoutRecord {
        let record = CheckoutRecord {
            url: url.to_owned(),
            revision: revision.to_owned(),
            digest: checkout_digest(url, revision),
            path,
        };
        self.records.insert(identity.to_owned(), record.clone());
        record
    }
}

/// One resolved dependency of a package (HM-22 scope).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedDependency {
    /// A local path dependency: no pin required, no fetch performed.
    Local {
        /// The lowercase identity derived from the path.
        identity: String,
        /// The declared path (resolved against the package root).
        path: String,
    },
    /// A remote dependency honored through its pin.
    Pinned {
        /// The lowercase identity the pin is keyed by.
        identity: String,
        /// The repository URL.
        url: String,
        /// The pinned revision the checkout was verified against.
        revision: String,
        /// The checkout directory under `<cache>/repos`.
        checkout: PathBuf,
        /// Whether this resolve performed the fetch (`false` = the
        /// checkout digest matched the pin and the fetch was skipped).
        fetched: bool,
    },
}

/// The outcome of resolving a package manifest against its pins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolution {
    /// One entry per resolved dependency: the declared dependencies in
    /// declaration order, then (from
    /// [`resolve_transitive_checkouts`]) the transitively pinned
    /// packages in pin-file order.
    pub dependencies: Vec<ResolvedDependency>,
}

/// The §A.6-scrubbed spawn context: driver, package root and raw env ride
/// together so every git helper takes one context argument instead of
/// three.
struct GitSeam<'a> {
    driver: &'a dyn ToolDriver,
    package_root: &'a Path,
    raw_env: &'a BTreeMap<String, String>,
}

impl GitSeam<'_> {
    /// Runs one git invocation through the seam with the §A.6-scrubbed env.
    fn run(&self, argv: &[&str], cwd: &Path) -> SwiftpmResult<Vec<u8>> {
        // §A.6: the child sees exactly the whitelist; TMPDIR is redirected
        // under the per-repo state root (.hobereau/).
        let tmp_dir = self.package_root.join(".hobereau").join("tmp");
        let env = EnvPolicy::from_env(self.raw_env, &tmp_dir).scrub();
        let request = ToolRequest {
            argv: argv.iter().map(ToString::to_string).collect(),
            env,
            cwd: cwd.to_path_buf(),
            tag: FETCH_TAG.to_owned(),
            ..ToolRequest::default()
        };
        let stage = argv.first().map_or("", |argv0| argv0.as_ref());
        let response =
            self.driver
                .run(&request)
                .map_err(|diagnostic| SwiftpmError::FetchFailed {
                    detail: format!(
                        "git {stage}: the ToolDriver seam refused the invocation: {diagnostic:?}"
                    ),
                })?;
        if response.exit != 0 {
            return Err(SwiftpmError::FetchFailed {
                detail: format!(
                    "git {} exited {} with stderr: {}",
                    stage,
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            });
        }
        Ok(response.stdout)
    }
}

/// Fetches `url` and verifies the checkout sits at `revision` (HM-22 A1):
/// a checkout directory already holding a git working tree is re-verified
/// in place — a working tree already at the pin needs no network
/// (`git rev-parse HEAD` only), a tree at another revision is checked out
/// onto the pin (fetching first when the object is missing). A fresh
/// checkout clones with `git clone --no-checkout`, then
/// `git checkout --detach --force <revision>` and `git rev-parse HEAD`.
/// Returns whether any fetch/clone/checkout ran (`false` = the existing
/// checkout already sat at the pin).
fn fetch_and_verify(
    seam: &GitSeam<'_>,
    identity: &str,
    url: &str,
    revision: &str,
    checkout: &Path,
    ledger: &mut CheckoutLedger,
) -> SwiftpmResult<bool> {
    if let Some(record) = ledger.record_for(identity)
        && record.url != url
    {
        return Err(SwiftpmError::FetchFailed {
            detail: format!(
                "the identity {identity} already holds a checkout from {} and cannot be \
                 re-pointed at {url}",
                record.url
            ),
        });
    }
    if checkout.join(".git").exists() {
        if let Ok(head) = seam.run(&["git", "rev-parse", "HEAD"], checkout)
            && String::from_utf8_lossy(&head).trim() == revision
        {
            ledger.record(identity, url, revision, checkout.to_path_buf());
            return Ok(false);
        }
        if seam
            .run(
                &["git", "checkout", "--detach", "--force", revision],
                checkout,
            )
            .is_err()
        {
            seam.run(&["git", "fetch", "--force", "--", "origin"], checkout)?;
            seam.run(
                &["git", "checkout", "--detach", "--force", revision],
                checkout,
            )?;
        }
    } else {
        seam.run(
            &[
                "git",
                "clone",
                "--no-checkout",
                "--",
                url,
                &checkout.display().to_string(),
            ],
            seam.package_root,
        )?;
        seam.run(
            &["git", "checkout", "--detach", "--force", revision],
            checkout,
        )?;
    }
    let head = seam.run(&["git", "rev-parse", "HEAD"], checkout)?;
    let observed = String::from_utf8_lossy(&head).trim().to_owned();
    if observed != revision {
        return Err(SwiftpmError::CheckoutRevisionMismatch {
            detail: format!(
                "the pin is {revision} but the checkout at {} reports HEAD {observed}",
                checkout.display()
            ),
        });
    }
    ledger.record(identity, url, revision, checkout.to_path_buf());
    Ok(true)
}

/// Resolves one remote dependency against the pin file (HM-22 A2: an
/// unusable pin fails closed before any subprocess runs).
fn resolve_pin<'pin>(
    identity: &str,
    url: &str,
    resolved: &'pin PackageResolved,
) -> SwiftpmResult<&'pin crate::resolved::Pin> {
    let pin = resolved
        .pin_for(identity)
        .or_else(|| resolved.pin_for(url))
        .ok_or_else(|| SwiftpmError::DependencyUnpinned {
            detail: format!("{identity} ({url}) has no pin in Package.resolved"),
        })?;
    if pin.kind == PinKind::Registry {
        return Err(SwiftpmError::RegistryPinUnsupported {
            detail: format!("{identity} is registry-backed; there is no git location to fetch"),
        });
    }
    if pin.revision.is_none() {
        return Err(SwiftpmError::DependencyUnpinned {
            detail: format!(
                "the pin for {identity} carries no revision; version-only pins need version \
                 resolution (HM-51)"
            ),
        });
    }
    Ok(pin)
}

/// Resolves every declared dependency of `manifest` against `resolved`
/// (HM-22): local path dependencies pass through without a pin, remote
/// dependencies must be pinned with a revision (A2), pinned checkouts
/// already in `ledger` skip the fetch (A3), and every fresh checkout is
/// verified against its pin (A1).
///
/// # Errors
///
/// [`SwiftpmError::DependencyUnpinned`] (`HBR-0508`) when a remote
/// dependency has no usable pin, [`SwiftpmError::RegistryPinUnsupported`]
/// (`HBR-0509`) for a registry-backed pin, [`SwiftpmError::FetchFailed`]
/// (`HBR-0510`) when a git step fails, and
/// [`SwiftpmError::CheckoutRevisionMismatch`] (`HBR-0511`) when the
/// verified checkout is not at the pinned revision.
pub fn resolve_checkouts(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    manifest: &PackageManifest,
    resolved: &PackageResolved,
    repos_root: &Path,
    ledger: &mut CheckoutLedger,
) -> SwiftpmResult<Resolution> {
    let mut dependencies = Vec::with_capacity(manifest.dependencies.len());
    for declaration in &manifest.dependencies {
        if let Some(path) = &declaration.path {
            // Local path dependencies: no pin, no fetch (HM-22 scope).
            let identity = declaration
                .name
                .clone()
                .unwrap_or_else(|| identity_for_url(path));
            dependencies.push(ResolvedDependency::Local {
                identity,
                path: path.clone(),
            });
            continue;
        }
        let url = declaration
            .url
            .as_deref()
            .ok_or_else(|| SwiftpmError::DependencyUnpinned {
                detail: "a dependency declares neither url nor path".to_owned(),
            })?;
        let identity = declaration
            .name
            .clone()
            .unwrap_or_else(|| identity_for_url(url));
        let pin = resolve_pin(&identity, url, resolved)?;
        let revision = pin.revision.as_deref().unwrap_or_default();
        let checkout = repos_root.join(&identity);
        let mut fetched = false;
        if !ledger.contains(url, revision) {
            let seam = GitSeam {
                driver,
                package_root,
                raw_env,
            };
            fetched = fetch_and_verify(&seam, &identity, url, revision, &checkout, ledger)?;
        }
        dependencies.push(ResolvedDependency::Pinned {
            identity,
            url: url.to_owned(),
            revision: revision.to_owned(),
            checkout,
            fetched,
        });
    }
    Ok(Resolution { dependencies })
}

/// Resolves the pins of `resolved` that no declared dependency of
/// `manifest` covers — the transitively pinned packages (`SwiftPM`
/// records every package of the resolved graph in `Package.resolved`,
/// and the manifest names only the root's direct dependencies). Each
/// transitive pin passes the same gate as a declared remote dependency:
/// a usable revision before any subprocess, the verified checkout at the
/// pinned revision under `repos_root/<identity>`, and the ledger's
/// digest skip when that checkout is already verified.
///
/// # Errors
///
/// [`SwiftpmError::DependencyUnpinned`] (`HBR-0508`) when a transitive
/// pin carries no revision (or no location),
/// [`SwiftpmError::RegistryPinUnsupported`] (`HBR-0509`) for a
/// registry-backed pin, [`SwiftpmError::FetchFailed`] (`HBR-0510`) when
/// a git step fails, and [`SwiftpmError::CheckoutRevisionMismatch`]
/// (`HBR-0511`) when the verified checkout is not at its pin.
pub fn resolve_transitive_checkouts(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    manifest: &PackageManifest,
    resolved: &PackageResolved,
    repos_root: &Path,
    ledger: &mut CheckoutLedger,
) -> SwiftpmResult<Resolution> {
    let mut declared_identities = BTreeSet::new();
    let mut declared_urls = BTreeSet::new();
    for declaration in &manifest.dependencies {
        if let Some(url) = &declaration.url {
            let identity = declaration
                .name
                .clone()
                .unwrap_or_else(|| identity_for_url(url));
            declared_identities.insert(identity);
            declared_urls.insert(url.clone());
        } else if let Some(path) = &declaration.path {
            let identity = declaration
                .name
                .clone()
                .unwrap_or_else(|| identity_for_url(path));
            declared_identities.insert(identity);
        }
    }
    let mut dependencies = Vec::new();
    for candidate in &resolved.pins {
        if declared_identities.contains(&candidate.identity)
            || declared_urls.contains(&candidate.location)
        {
            continue;
        }
        if candidate.location.is_empty() {
            let identity = &candidate.identity;
            return Err(SwiftpmError::DependencyUnpinned {
                detail: format!(
                    "the pin for {identity} carries no location; a transitive pin needs a \
                     repository location"
                ),
            });
        }
        let pin = resolve_pin(&candidate.identity, &candidate.location, resolved)?;
        let revision = pin.revision.as_deref().unwrap_or_default();
        let checkout = repos_root.join(&pin.identity);
        let mut fetched = false;
        if !ledger.contains(&pin.location, revision) {
            let seam = GitSeam {
                driver,
                package_root,
                raw_env,
            };
            fetched = fetch_and_verify(
                &seam,
                &pin.identity,
                &pin.location,
                revision,
                &checkout,
                ledger,
            )?;
        }
        dependencies.push(ResolvedDependency::Pinned {
            identity: pin.identity.clone(),
            url: pin.location.clone(),
            revision: revision.to_owned(),
            checkout,
            fetched,
        });
    }
    Ok(Resolution { dependencies })
}
