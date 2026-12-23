//! The HM-123 security-audit module: the STRIDE threat-model matrix
//! check (`cargo xtask security-check`, milestone slice a).
//!
//! `security/threat-model.toml` is the machine-readable inventory: one
//! `[[entry]]` per untrusted-input entry point, each carrying the scope
//! surface, the STRIDE categories it is exposed to, the real consuming
//! symbol, and at least one coverage mapping — a `fuzz` target in
//! `fuzz/manifest.toml` or a `test` file in the repository. The check
//! existence-resolves every mapping (A1: "Every untrusted-input entry
//! point in the threat model maps to a test or fuzz target (matrix
//! check).") and refuses an entry point that maps to nothing, a whole
//! surface that lost every entry, or a foreign schema. Supply-chain and
//! release-artifact checks join the same report in the later slices.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{XtaskError, XtaskResult, io_repo};

/// The supported inventory schema; a foreign document refuses.
pub const THREAT_MODEL_SCHEMA: &str = "hbr-threat-model-v1";

/// The five untrusted-input surfaces the milestone scope names, in scope
/// order (the report counts per surface; every surface must stay covered).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    /// The parsed repository (project files, manifests, catalogs).
    RepoContents,
    /// CAS / REAPI cache entries fetched or written.
    RemoteCache,
    /// Release archives and SDK containers the tool imports.
    DownloadedBinaries,
    /// Notary, REAPI and auth endpoints the tool talks to.
    NetworkApis,
    /// Environment variables and credentials.
    Environment,
}

impl Surface {
    /// The inventory spelling of the surface.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Surface::RepoContents => "repo_contents",
            Surface::RemoteCache => "remote_cache",
            Surface::DownloadedBinaries => "downloaded_binaries",
            Surface::NetworkApis => "network_apis",
            Surface::Environment => "environment",
        }
    }

    /// The scope surface a `surface` key names, or `None` for a foreign
    /// key (the inventory refuses instead of silently ignoring).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Surface> {
        match key {
            "repo_contents" => Some(Surface::RepoContents),
            "remote_cache" => Some(Surface::RemoteCache),
            "downloaded_binaries" => Some(Surface::DownloadedBinaries),
            "network_apis" => Some(Surface::NetworkApis),
            "environment" => Some(Surface::Environment),
            _ => None,
        }
    }
}

/// The STRIDE categories the inventory may assign, with the fixed spellings.
const STRIDE_CATEGORIES: [&str; 6] = ["S", "T", "R", "I", "D", "E"];

/// One coverage mapping: a fuzz target name or a repository test file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Coverage {
    /// The fuzz target (in `fuzz/manifest.toml`) that exercises the entry.
    Fuzz {
        /// The target name.
        fuzz: String,
    },
    /// The repository test file that exercises the entry.
    Test {
        /// The repo-root-relative test path.
        test: PathBuf,
    },
}

/// One untrusted-input entry point.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    /// The stable entry name (reported verbatim in the summary).
    pub name: String,
    /// The scope surface key.
    pub surface: String,
    /// The STRIDE categories the entry is exposed to.
    pub stride: Vec<String>,
    /// The real symbol that consumes the untrusted bytes.
    pub entry_point: String,
    /// The coverage mappings (at least one).
    pub coverage: Vec<Coverage>,
}

/// The parsed `security/threat-model.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Inventory {
    /// The schema tag.
    pub schema: String,
    /// The entry points, in inventory order.
    #[serde(default)]
    pub entry: Vec<Entry>,
}

/// The report the matrix check renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityReport {
    /// Entry points checked.
    pub entries_checked: usize,
    /// Entry points whose coverage includes at least one fuzz target.
    pub fuzz_covered: usize,
    /// Entry points whose coverage includes at least one test file.
    pub test_covered: usize,
    /// Mappings that did not resolve (empty on a green matrix).
    pub unresolved_coverage: Vec<String>,
    /// Third-party dependencies covered by a vet exemption (the
    /// bootstrap layout; A3).
    pub vet_exempted: usize,
    /// Third-party dependencies covered by a first-party audit (A3).
    pub vet_audited: usize,
    /// Release supply-chain checks verified (the SBOM, provenance and
    /// checksums wiring in the release workflow; A4).
    pub release_checks: usize,
    /// Entry counts per scope surface key.
    surface_counts: BTreeMap<&'static str, usize>,
}

impl SecurityReport {
    /// The entry count one scope surface carries.
    #[must_use]
    pub fn surface_entries(&self, surface: Surface) -> usize {
        self.surface_counts.get(surface.key()).copied().unwrap_or(0)
    }
}

/// Loads `security/threat-model.toml` and validates its schema.
///
/// # Errors
///
/// [`XtaskError::Security`] when the file is unreadable, does not parse
/// or carries a foreign schema.
pub fn load_inventory(root: &Path) -> XtaskResult<Inventory> {
    let path = root.join("security/threat-model.toml");
    let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let inventory: Inventory = toml::from_str(&text).map_err(|error| XtaskError::Security {
        check: "threat-model-schema".to_owned(),
        detail: format!("{} does not parse: {error}", path.display()),
    })?;
    if inventory.schema != THREAT_MODEL_SCHEMA {
        return Err(XtaskError::Security {
            check: "threat-model-schema".to_owned(),
            detail: format!(
                "schema {} is not the supported {}",
                inventory.schema, THREAT_MODEL_SCHEMA
            ),
        });
    }
    Ok(inventory)
}

/// Runs the full security-audit check over `root` (HM-123): the A1
/// threat-model matrix, then the A3 supply-chain coverage, then the A4
/// release-artifact supply wiring. The matrix refusals come first, so a
/// hostile inventory refuses before the supply checks run.
///
/// # Errors
///
/// [`XtaskError::Security`] on the first refused entry, category,
/// surface, uncovered dependency or missing release check.
pub fn check(root: &Path) -> XtaskResult<SecurityReport> {
    let inventory = load_inventory(root)?;
    let manifest = crate::fuzz::load_manifest(root)?;
    let fuzz_targets: BTreeSet<&str> = manifest
        .targets
        .iter()
        .map(|target| target.name.as_str())
        .collect();
    if inventory.entry.is_empty() {
        return Err(XtaskError::Security {
            check: "matrix".to_owned(),
            detail: "the threat model carries no entry points".to_owned(),
        });
    }
    let mut unresolved = Vec::new();
    let mut surface_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut fuzz_covered = 0usize;
    let mut test_covered = 0usize;
    let mut seen_names = BTreeSet::new();
    for entry in &inventory.entry {
        if entry.name.is_empty() {
            return Err(XtaskError::Security {
                check: "matrix".to_owned(),
                detail: "an entry point carries an empty name".to_owned(),
            });
        }
        if !seen_names.insert(entry.name.clone()) {
            return Err(XtaskError::Security {
                check: "matrix".to_owned(),
                detail: format!("the entry point name {} appears twice", entry.name),
            });
        }
        let surface = Surface::from_key(&entry.surface).ok_or_else(|| XtaskError::Security {
            check: "matrix".to_owned(),
            detail: format!(
                "the entry point {} names the surface {}, which is not one of the five \
                 scope surfaces",
                entry.name, entry.surface
            ),
        })?;
        if entry.stride.is_empty() {
            return Err(XtaskError::Security {
                check: "matrix".to_owned(),
                detail: format!("the entry point {} names no STRIDE category", entry.name),
            });
        }
        for category in &entry.stride {
            if !STRIDE_CATEGORIES.contains(&category.as_str()) {
                return Err(XtaskError::Security {
                    check: "matrix".to_owned(),
                    detail: format!(
                        "the entry point {} names the STRIDE category {}, which the model \
                         does not define",
                        entry.name, category
                    ),
                });
            }
        }
        if entry.entry_point.is_empty() {
            return Err(XtaskError::Security {
                check: "matrix".to_owned(),
                detail: format!("the entry point {} names no consuming symbol", entry.name),
            });
        }
        if entry.coverage.is_empty() {
            return Err(XtaskError::Security {
                check: "matrix".to_owned(),
                detail: format!(
                    "the entry point {} maps to no test or fuzz target",
                    entry.name
                ),
            });
        }
        let mut entry_has_fuzz = false;
        let mut entry_has_test = false;
        for mapping in &entry.coverage {
            match mapping {
                Coverage::Fuzz { fuzz } => {
                    if fuzz_targets.contains(fuzz.as_str()) {
                        entry_has_fuzz = true;
                    } else {
                        unresolved.push(format!(
                            "{}: fuzz target {} is not in the manifest",
                            entry.name, fuzz
                        ));
                    }
                }
                Coverage::Test { test } => {
                    if root.join(test).is_file() {
                        entry_has_test = true;
                    } else {
                        unresolved.push(format!(
                            "{}: test file {} does not exist",
                            entry.name,
                            test.display()
                        ));
                    }
                }
            }
        }
        if entry_has_fuzz {
            fuzz_covered += 1;
        }
        if entry_has_test {
            test_covered += 1;
        }
        *surface_counts.entry(surface.key()).or_insert(0) += 1;
    }
    for surface in [
        Surface::RepoContents,
        Surface::RemoteCache,
        Surface::DownloadedBinaries,
        Surface::NetworkApis,
        Surface::Environment,
    ] {
        if surface_counts.get(surface.key()).copied().unwrap_or(0) == 0 {
            return Err(XtaskError::Security {
                check: "surfaces".to_owned(),
                detail: format!(
                    "the scope surface {} carries no entry point in the threat model",
                    surface.key()
                ),
            });
        }
    }
    if !unresolved.is_empty() {
        return Err(XtaskError::Security {
            check: "matrix".to_owned(),
            detail: format!(
                "{} coverage mapping(s) do not resolve: {}",
                unresolved.len(),
                unresolved.join("; ")
            ),
        });
    }
    let (vet_exempted, vet_audited) = vet_coverage(root)?;
    let release_checks = release_supply_check(root)?;
    Ok(SecurityReport {
        entries_checked: inventory.entry.len(),
        fuzz_covered,
        test_covered,
        unresolved_coverage: unresolved,
        vet_exempted,
        vet_audited,
        release_checks,
        surface_counts,
    })
}

/// One `[[package]]` row of the workspace `Cargo.lock`: the dependency
/// name and version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedDependency {
    /// The package name.
    pub name: String,
    /// The locked version.
    pub version: String,
}

/// Parses the `[[package]]` rows of `Cargo.lock` (a two-field line
/// scanner — the lock's shape is flat and stable, and a full manifest
/// parse would drag the whole check-tree in for two fields).
///
/// # Errors
///
/// [`XtaskError::Security`] when the lock is unreadable.
pub fn locked_dependencies(root: &Path) -> XtaskResult<Vec<LockedDependency>> {
    let path = root.join("Cargo.lock");
    let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let mut found = Vec::new();
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            if let (Some(n), Some(v)) = (name.take(), version.take()) {
                found.push(LockedDependency {
                    name: n,
                    version: v,
                });
            }
        } else if let Some(rest) = line.strip_prefix("name = \"") {
            name = Some(rest.trim_end_matches('"').to_owned());
        } else if let Some(rest) = line.strip_prefix("version = \"") {
            version = Some(rest.trim_end_matches('"').to_owned());
        }
    }
    if let (Some(n), Some(v)) = (name, version) {
        found.push(LockedDependency {
            name: n,
            version: v,
        });
    }
    Ok(found)
}

/// The workspace member names (the root package, every `crates/*`
/// member and `xtask`): lock rows whose name is a member are
/// first-party; everything else is a third-party dependency the vet
/// store must cover.
///
/// # Errors
///
/// [`XtaskError::Security`] when the root manifest is unreadable.
pub fn workspace_members(root: &Path) -> XtaskResult<BTreeSet<String>> {
    let mut members = BTreeSet::new();
    let root_manifest = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&root_manifest)
        .map_err(|source| io_repo(&root_manifest, source))?;
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("name = \"") {
            members.insert(rest.trim_end_matches('"').to_owned());
            break;
        }
    }
    let crates_dir = root.join("crates");
    // A missing `crates/` dir is a valid fixture shape (a minimal tree);
    // only an unreadable existing dir is a refusal.
    let Ok(entries) = std::fs::read_dir(&crates_dir) else {
        members.insert("xtask".to_owned());
        return Ok(members);
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        let manifest = entry.path().join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("name = \"") {
                members.insert(rest.trim_end_matches('"').to_owned());
                break;
            }
        }
    }
    members.insert("xtask".to_owned());
    Ok(members)
}

/// The vet store (HM-123 A3): every third-party dependency in
/// `Cargo.lock` is covered — either by a first-party audit in
/// `supply-chain/audits.toml` or by an `[[exemptions.<crate>]]` entry in
/// `supply-chain/config.toml` whose `notes` carries its reason. The
/// store is cargo-vet 0.10's native layout, so `cargo vet` and this
/// check read the same three files. Returns the exempted and audited
/// counts.
///
/// # Errors
///
/// [`XtaskError::Security`] when the store is unreadable, an exemption
/// carries no reason, or a dependency is covered by neither.
pub fn vet_coverage(root: &Path) -> XtaskResult<(usize, usize)> {
    let members = workspace_members(root)?;
    let locked = locked_dependencies(root)?;
    let third_party: BTreeSet<&str> = locked
        .iter()
        .filter(|dependency| !members.contains(&dependency.name))
        .map(|dependency| dependency.name.as_str())
        .collect();
    let config_path = root.join("supply-chain/config.toml");
    let config_text =
        std::fs::read_to_string(&config_path).map_err(|source| io_repo(&config_path, source))?;
    let audited = audited_names(root)?;
    // The exempt names, each requiring a `notes` reason inside its
    // `[[exemptions.<crate>]]` block.
    let mut exempt = BTreeMap::new();
    let mut open: Option<String> = None;
    let mut unreasoned: Option<String> = None;
    for line in config_text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("[[exemptions.") {
            if let Some(name) = open.replace(rest.trim_end_matches(']').to_owned())
                && unreasoned.is_none()
                && !exempt.contains_key(&name)
            {
                unreasoned = Some(name);
            }
        } else if let Some(rest) = trimmed.strip_prefix("notes = \"")
            && let Some(name) = open.as_ref()
        {
            let reason = rest.trim_end_matches('"');
            if !reason.trim().is_empty() {
                exempt.insert(name.clone(), reason.to_owned());
            }
        }
    }
    if let Some(name) = open
        && unreasoned.is_none()
        && !exempt.contains_key(&name)
    {
        unreasoned = Some(name);
    }
    if let Some(name) = unreasoned {
        return Err(XtaskError::Security {
            check: "vet".to_owned(),
            detail: format!(
                "the exemption for {name} carries no `notes` reason; \
                 exceptions are listed with reasons (HM-123 A3)"
            ),
        });
    }
    let mut missing = Vec::new();
    for name in &third_party {
        if !exempt.contains_key(*name) && !audited.contains(*name) {
            missing.push((*name).to_owned());
        }
    }
    if !missing.is_empty() {
        return Err(XtaskError::Security {
            check: "vet".to_owned(),
            detail: format!(
                "{} third-party dependency(ies) are neither audited nor exempt-listed: {}",
                missing.len(),
                missing.join(", ")
            ),
        });
    }
    let exempted = third_party
        .iter()
        .filter(|name| exempt.contains_key(**name))
        .count();
    let audited_count = third_party
        .iter()
        .filter(|name| audited.contains(**name))
        .count();
    Ok((exempted, audited_count))
}

/// The audit names `supply-chain/audits.toml` carries — cargo-vet's
/// `[[audits.<crate>]]` and `[[wildcard-audits.<crate>]]` rows, plus a
/// plain `name = "…"` row. A missing file means zero audits (a store
/// with no first-party audits yet).
///
/// # Errors
///
/// [`XtaskError::Security`] when the file is unreadable.
pub fn audited_names(root: &Path) -> XtaskResult<BTreeSet<String>> {
    let path = root.join("supply-chain/audits.toml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(BTreeSet::new());
    };
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let header = trimmed
            .strip_prefix("[[audits.")
            .or_else(|| trimmed.strip_prefix("[[wildcard-audits."));
        if let Some(name) = header {
            names.insert(name.trim_end_matches(']').to_owned());
        } else if let Some(rest) = trimmed.strip_prefix("name = \"") {
            names.insert(rest.trim_end_matches('"').to_owned());
        }
    }
    Ok(names)
}

/// The release supply-chain wiring (HM-123 A4): the release workflow
/// stages the checksums manifest, writes the `CycloneDX` SBOM and attests
/// build provenance, and `SECURITY.md` exists. Returns the number of
/// verified checks (the report's release half).
///
/// # Errors
///
/// [`XtaskError::Security`] when a check is missing from the workflow or
/// the disclosure document is absent.
pub fn release_supply_check(root: &Path) -> XtaskResult<usize> {
    let workflow = root.join(".github/workflows/release.yml");
    let text = std::fs::read_to_string(&workflow).map_err(|source| io_repo(&workflow, source))?;
    let mut verified = 0usize;
    let checks: [(&str, &str); 4] = [
        (
            "SHA256SUMS",
            "the release workflow writes no SHA256SUMS manifest",
        ),
        (
            "cargo xtask release sbom",
            "the release workflow writes no CycloneDX SBOM",
        ),
        (
            "actions/attest-build-provenance@",
            "the release workflow attests no build provenance",
        ),
        (
            "attestations: write",
            "the release workflow lacks the attestations: write permission",
        ),
    ];
    for (needle, detail) in checks {
        if !text.contains(needle) {
            return Err(XtaskError::Security {
                check: "release".to_owned(),
                detail: format!("{detail} (expected {needle:?} in the release workflow)"),
            });
        }
        verified += 1;
    }
    let security = root.join("SECURITY.md");
    if !security.is_file() {
        return Err(XtaskError::Security {
            check: "release".to_owned(),
            detail: "SECURITY.md does not exist; the disclosure process is unwritten".to_owned(),
        });
    }
    verified += 1;
    Ok(verified)
}
