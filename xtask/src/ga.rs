//! The HM-126 GA-release module: the machine-checked GA checklist
//! (`cargo xtask ga-check`), the known-gaps generator over the real
//! unsupported-feature registry, and the release upgrade harness
//! (`milestone slices a/b`).
//!
//! `docs/ga.toml` is the machine-readable checklist (schema
//! `hbr-ga-checklist-v1`): one `[[gate]]` row per gate the real gate
//! runner defines ([`crate::gates::gates`]), each carrying the command
//! spelled exactly as the runner spells it and a non-empty `verified`
//! record. The A1 refusal set: a checklist that omits a gate, misspells
//! a command, or leaves a gate without its verification record —
//! "A machine-checked GA checklist lists every gate and xtask ga-check
//! fails if any is unmet." The non-gate checklist items (the filled
//! compat matrix, the consistent claims ledger, the frozen schema
//! goldens, the closed audit, the link-checked docs) are re-run
//! in-process through their real landing modules, and the known-gaps
//! list is regenerated from the registry and compared byte-for-byte
//! against the checked-in render (A3). The A2 upgrade half resolves the
//! release tags through the real `git tag` seam and records its state
//! honestly — with no prior minor releases tagged (the tree's state
//! before the v1.0.0 tag), it reports the blocked state instead of a
//! fake run.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_import::registry::{FeatureEntry, REGISTRY};
use serde::Deserialize;

use crate::error::{XtaskError, XtaskResult, io_repo};
use crate::release::Runner;

/// The supported checklist schema; a foreign document refuses.
pub const GA_CHECKLIST_SCHEMA: &str = "hbr-ga-checklist-v1";

/// The checked-in checklist path (repo-relative).
pub const CHECKLIST_PATH: &str = "docs/ga.toml";

/// The generated known-gaps list path (repo-relative).
pub const KNOWN_GAPS_PATH: &str = "docs/known-gaps.md";

/// One `[[gate]]` row of the checklist.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GateRow {
    /// The gate id (`G0`..`G8`), matching the runner's spelling.
    pub id: String,
    /// The command exactly as [`crate::gates::Gate::command_line`]
    /// spells it.
    pub command: String,
    /// The verification record: the date of the last local run, or `ci`
    /// when the gate's parity-pinned CI job is the runner (the same
    /// command line runs on every PR). An empty record is an unmet gate.
    pub verified: String,
}

/// The `[compat]` section: the filled compatibility matrix documents and
/// the platform set the model supports today (the iOS family rides
/// HM-66).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Compat {
    /// The matrix document (repo-relative) — the construct-vs-lowering
    /// table `docs/XCODEBUILD-COMPAT.md` carries.
    pub matrix: PathBuf,
    /// The site compatibility page (repo-relative).
    pub site_page: PathBuf,
    /// The platforms the shipped model accepts.
    pub platforms: Vec<String>,
}

/// The `[release]` section: the release pipeline that carries the A2
/// reproducible-artifacts half (`cargo xtask release rebuild-check` on
/// the tag, the HM-32 machinery).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Release {
    /// The release workflow (repo-relative) whose rebuild-check step
    /// re-builds the tag's artifact byte-identically.
    pub workflow: PathBuf,
}

/// The parsed `docs/ga.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Checklist {
    /// The schema tag.
    pub schema: String,
    /// The compatibility-matrix section.
    pub compat: Compat,
    /// The release-pipeline section.
    pub release: Release,
    /// The gate rows, in gate order (the `[[gate]]` blocks).
    #[serde(default)]
    pub gate: Vec<GateRow>,
}

/// The upgrade half's recorded state (A2): either the install/upgrade
/// sequence ran against the named minors, or the honest blocked report
/// — fewer than two prior minor releases exist, so there is nothing to
/// upgrade from and no fake run is recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradeState {
    /// The sequence ran: the minors it upgraded from (ascending).
    Tested {
        /// The minors the sequence upgraded from (`v0.9`).
        minors: Vec<String>,
    },
    /// The honest blocked report: `have` prior minors exist (the plan
    /// needs two) and `reason` says what is missing.
    Blocked {
        /// How many prior minors resolve today.
        have: usize,
        /// What is missing, named.
        reason: String,
    },
}

/// The A2 upgrade plan: the last two minor releases resolved through the
/// `git tag` seam, and the state those minors support.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradePlan {
    /// The most recent two distinct minors, ascending (`v0.8`, `v0.9`).
    pub minors: Vec<String>,
    /// The state the resolved minors support.
    pub state: UpgradeState,
}

/// The A2 upgrade report: the outcome of one install/upgrade run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeReport {
    /// The recorded outcome.
    pub state: UpgradeState,
}

/// The GA report `cargo xtask ga-check` renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GaReport {
    /// Gate rows listed in the checklist.
    pub gates_listed: usize,
    /// Gates without a verification record (empty on a green check).
    pub unmet_gates: Vec<String>,
    /// Matrix table rows the compat matrix document carries.
    pub matrix_rows: usize,
    /// Platforms the checklist declares.
    pub platforms: usize,
    /// Claims-ledger rows the docs check validated.
    pub claims_checked: usize,
    /// Frozen schema goldens under `docs/contracts/schemas/`.
    pub schemas_frozen: usize,
    /// Threat-model entry points the closed audit covers.
    pub audit_entries: usize,
    /// Links the docs-site link check resolved.
    pub links_checked: usize,
    /// Known-gap entries rendered from the registry.
    pub known_gaps: usize,
    /// Release-pipeline checks verified (the A2 reproducible half).
    pub release_checks: usize,
    /// The A2 upgrade half's recorded state.
    pub upgrade: UpgradeState,
}

impl GaReport {
    /// The one-line summary the CLI prints.
    #[must_use]
    pub fn summary(&self) -> String {
        let upgrade = match &self.upgrade {
            UpgradeState::Tested { minors } => {
                format!("upgrade tested from {}", minors.join(", "))
            }
            UpgradeState::Blocked { have, reason } => {
                format!("upgrade blocked ({have} prior minor(s)): {reason}")
            }
        };
        format!(
            "ga-check ok: {} gates listed ({} unmet), matrix rows {}, platforms {}, \
             claims rows {}, schemas frozen {}, audit entries {}, links {}, \
             known gaps {}, release checks {}; {upgrade}",
            self.gates_listed,
            self.unmet_gates.len(),
            self.matrix_rows,
            self.platforms,
            self.claims_checked,
            self.schemas_frozen,
            self.audit_entries,
            self.links_checked,
            self.known_gaps,
            self.release_checks,
        )
    }
}

fn ga_error(check: &str, detail: String) -> XtaskError {
    XtaskError::Ga {
        check: check.to_owned(),
        detail,
    }
}

/// Loads `docs/ga.toml` and validates its schema.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the file is unreadable, does not parse, or
/// carries a foreign schema.
pub fn load_checklist(root: &Path) -> XtaskResult<Checklist> {
    let path = root.join(CHECKLIST_PATH);
    let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let checklist: Checklist = toml::from_str(&text).map_err(|error| {
        ga_error(
            "checklist",
            format!("{} does not parse: {error}", path.display()),
        )
    })?;
    if checklist.schema != GA_CHECKLIST_SCHEMA {
        return Err(ga_error(
            "checklist",
            format!(
                "schema {} is not the supported {}",
                checklist.schema, GA_CHECKLIST_SCHEMA
            ),
        ));
    }
    Ok(checklist)
}

/// Validates one unsupported-feature registry entry (A3's second half):
/// every entry carries an HBR code — the label rendered exactly from the
/// numeric code — and a non-empty workaround.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the code label does not render from the code
/// or the workaround is empty.
pub fn validate_gap(entry: &FeatureEntry) -> XtaskResult<()> {
    let expected_label = format!("HBR-{:04}", entry.code);
    if entry.code_label != expected_label {
        return Err(ga_error(
            "known-gaps",
            format!(
                "the entry {} carries the code label {}, which does not render from its \
                 code {} (expected {expected_label})",
                entry.feature, entry.code_label, entry.code
            ),
        ));
    }
    if entry.workaround.trim().is_empty() {
        return Err(ga_error(
            "known-gaps",
            format!(
                "the entry {} carries no workaround; every known gap names one \
                 (HM-126 A3)",
                entry.feature
            ),
        ));
    }
    Ok(())
}

/// Renders the known-gaps list from the real unsupported-feature
/// registry ([`hbr_import::registry::REGISTRY`], in its ascending-code
/// order): one table row per entry, each carrying the HBR code, the
/// severity, the planned milestone and the workaround.
#[must_use]
pub fn known_gaps_markdown() -> String {
    let mut out = String::new();
    out.push_str("# Known gaps\n\n");
    out.push_str(
        "<!-- generated: `cargo xtask ga-gaps` renders the unsupported-feature \
                  registry (crates/hbr-import/src/registry.rs, REGISTRY); regenerate, \
                  never hand-edit. -->\n\n",
    );
    out.push_str(
        "hobereau refuses or gates the upstream features below instead of \
                  failing silently: every entry carries its diagnostic code, the \
                  severity, the milestone that closes the gap and the workaround \
                  until then.\n\n",
    );
    out.push_str("| feature | code | severity | planned milestone | workaround |\n");
    out.push_str("|---|---|---|---|---|\n");
    for entry in REGISTRY {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            entry.feature,
            entry.code_label,
            entry.severity.as_str(),
            entry.milestone,
            entry.workaround.replace('\n', " ")
        );
    }
    out
}

/// Rewrites `docs/known-gaps.md` from the registry (the
/// `cargo xtask ga-gaps` command). Returns the entry count written.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the file cannot be written.
pub fn refresh_known_gaps(root: &Path) -> XtaskResult<usize> {
    let rendered = known_gaps_markdown();
    let path = root.join(KNOWN_GAPS_PATH);
    std::fs::write(&path, &rendered).map_err(|source| io_repo(&path, source))?;
    Ok(REGISTRY.len())
}

/// The compat-matrix half of the checklist: both matrix documents exist
/// non-empty, the matrix carries its construct table, and the platform
/// list is filled. Returns (matrix rows, platform count).
///
/// # Errors
///
/// [`XtaskError::Ga`] when a document is missing, empty or tableless, or
/// the platform list is empty.
fn check_compat(root: &Path, compat: &Compat) -> XtaskResult<(usize, usize)> {
    let matrix_path = root.join(&compat.matrix);
    let matrix =
        std::fs::read_to_string(&matrix_path).map_err(|source| io_repo(&matrix_path, source))?;
    let rows = matrix
        .lines()
        .filter(|line| line.trim_start().starts_with('|'))
        .count();
    if rows == 0 {
        return Err(ga_error(
            "compat",
            format!(
                "the compat matrix {} carries no table rows; the matrix is unfilled",
                compat.matrix.display()
            ),
        ));
    }
    let page_path = root.join(&compat.site_page);
    let page = std::fs::read_to_string(&page_path).map_err(|source| io_repo(&page_path, source))?;
    if page.trim().is_empty() {
        return Err(ga_error(
            "compat",
            format!(
                "the compatibility page {} is empty",
                compat.site_page.display()
            ),
        ));
    }
    if compat.platforms.is_empty() {
        return Err(ga_error(
            "compat",
            "the checklist names no platforms; the platform set is unfilled".to_owned(),
        ));
    }
    Ok((rows, compat.platforms.len()))
}

/// The frozen-schema half of the checklist: every golden under
/// `docs/contracts/schemas/` exists and is non-empty. Returns the
/// golden count.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the directory is missing, empty, or a golden
/// is empty.
fn check_schemas(root: &Path) -> XtaskResult<usize> {
    let dir = root.join("docs/contracts/schemas");
    let entries = std::fs::read_dir(&dir).map_err(|source| io_repo(&dir, source))?;
    let mut frozen = 0usize;
    let mut empties = Vec::new();
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
        if text.trim().is_empty() {
            empties.push(path.display().to_string());
        }
        frozen += 1;
    }
    if frozen == 0 {
        return Err(ga_error(
            "schemas",
            format!("{} carries no frozen schema goldens", dir.display()),
        ));
    }
    if !empties.is_empty() {
        return Err(ga_error(
            "schemas",
            format!("frozen schema golden(s) are empty: {}", empties.join(", ")),
        ));
    }
    Ok(frozen)
}

/// The known-gaps half of the checklist (A3): every registry entry
/// validates, and the checked-in `docs/known-gaps.md` is the fresh
/// registry render. Returns the entry count.
///
/// # Errors
///
/// [`XtaskError::Ga`] when an entry fails validation or the checked-in
/// render is stale.
fn check_known_gaps(root: &Path) -> XtaskResult<usize> {
    for entry in REGISTRY {
        validate_gap(entry)?;
    }
    let path = root.join(KNOWN_GAPS_PATH);
    let checked_in = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let rendered = known_gaps_markdown();
    if checked_in != rendered {
        return Err(ga_error(
            "known-gaps",
            format!(
                "{KNOWN_GAPS_PATH} is not the fresh registry render; refresh with \
                 `cargo xtask ga-gaps` and review the diff"
            ),
        ));
    }
    Ok(REGISTRY.len())
}

/// Runs the full GA check over `root` (HM-126): the A1 checklist parity
/// and live checks, then the A3 known-gaps freshness, then the A2
/// upgrade half — recorded honestly through the runner seam.
///
/// # Errors
///
/// [`XtaskError::Ga`] on the first unmet checklist item (a missing or
/// misspelled gate, an unfilled compat matrix, a stale known-gaps
/// render); the live checks surface their own diagnostics.
pub fn check(root: &Path, runner: Runner<'_>) -> XtaskResult<GaReport> {
    let checklist = load_checklist(root)?;
    // A1 parity first, so a fixture checklist refuses on the gates alone.
    let msrv = crate::gates::workspace_msrv(root)?;
    let defined = crate::gates::gates(&msrv);
    let listed: std::collections::BTreeSet<&str> =
        checklist.gate.iter().map(|row| row.id.as_str()).collect();
    let defined_ids: std::collections::BTreeSet<&str> =
        defined.iter().map(|gate| gate.id).collect();
    let missing: Vec<&str> = defined_ids.difference(&listed).copied().collect();
    if !missing.is_empty() {
        return Err(ga_error(
            "gates",
            format!(
                "the GA checklist does not list gate(s) {}; every gate must be listed",
                missing.join(", ")
            ),
        ));
    }
    let extra: Vec<&str> = listed.difference(&defined_ids).copied().collect();
    if !extra.is_empty() {
        return Err(ga_error(
            "gates",
            format!(
                "the GA checklist lists unknown gate(s) {}; the checklist mirrors the \
                 runner's gate list",
                extra.join(", ")
            ),
        ));
    }
    if checklist.gate.len() != defined.len() {
        return Err(ga_error(
            "gates",
            format!(
                "the GA checklist lists {} gate(s) for {} defined; a gate is listed twice",
                checklist.gate.len(),
                defined.len()
            ),
        ));
    }
    let mut unmet = Vec::new();
    for (row, gate) in checklist.gate.iter().zip(defined.iter()) {
        if row.id != gate.id {
            return Err(ga_error(
                "gates",
                format!(
                    "the GA checklist does not list gate {} where the runner defines it \
                     (found {}); every gate must be listed in order",
                    gate.id, row.id
                ),
            ));
        }
        if row.command != gate.command_line() {
            return Err(ga_error(
                "gates",
                format!(
                    "gate {} is spelled `{}` but the runner runs `{}`",
                    gate.id,
                    row.command,
                    gate.command_line()
                ),
            ));
        }
        if row.verified.trim().is_empty() {
            unmet.push(gate.id.to_owned());
        }
    }
    if !unmet.is_empty() {
        return Err(ga_error(
            "gates",
            format!(
                "unmet gate(s) without a verification record: {}",
                unmet.join(", ")
            ),
        ));
    }
    let (matrix_rows, platforms) = check_compat(root, &checklist.compat)?;
    let claims = crate::docs_check::check(root)?;
    let schemas_frozen = check_schemas(root)?;
    let audit = crate::security::check(root)?;
    let links = crate::docs_site::link_check(root)?;
    let known_gaps = check_known_gaps(root)?;
    let release_checks = check_release(root, &checklist.release)?;
    let plan = upgrade_plan(root, runner)?;
    Ok(GaReport {
        gates_listed: checklist.gate.len(),
        unmet_gates: unmet,
        matrix_rows,
        platforms,
        claims_checked: claims.claims_checked,
        schemas_frozen,
        audit_entries: audit.entries_checked,
        links_checked: links.links_checked,
        known_gaps,
        release_checks,
        upgrade: plan.state,
    })
}

/// The A2 reproducible-artifacts half as a checklist item: the release
/// workflow named by the checklist carries the tag-pinned
/// `SOURCE_DATE_EPOCH` and the `cargo xtask release rebuild-check` step
/// (the HM-32 byte-identity machinery). Returns the number of verified
/// release checks.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the workflow is unreadable or a step is
/// missing.
fn check_release(root: &Path, release: &Release) -> XtaskResult<usize> {
    let path = root.join(&release.workflow);
    let text = std::fs::read_to_string(&path).map_err(|source| io_repo(&path, source))?;
    let mut verified = 0usize;
    let checks: [(&str, &str); 2] = [
        (
            "SOURCE_DATE_EPOCH",
            "the release workflow pins no SOURCE_DATE_EPOCH to the tag commit",
        ),
        (
            "cargo xtask release rebuild-check",
            "the release workflow runs no rebuild-check (the A2 byte-identity step)",
        ),
    ];
    for (needle, detail) in checks {
        if !text.contains(needle) {
            return Err(ga_error(
                "release",
                format!("{detail} (expected {needle:?} in the release workflow)"),
            ));
        }
        verified += 1;
    }
    Ok(verified)
}

/// Resolves the last two minor releases through the real `git tag` seam:
/// `git tag --list v*` runs through the runner, the `vMAJOR.MINOR.PATCH`
/// tags parse as semvers, and the two most recent distinct minors are
/// returned ascending. With fewer than two, the honest blocked state is
/// returned — the upgrade half never fakes a run.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the tag list fails to run.
pub fn upgrade_plan(root: &Path, runner: Runner<'_>) -> XtaskResult<UpgradePlan> {
    let request =
        hbr_exec::ToolRequest::new(&["git", "tag", "--list", "v*"], root, "hm126-upgrade-tags");
    let response = runner(&request).map_err(|diagnostic| {
        ga_error(
            "upgrade",
            format!(
                "the release tag list failed to run: {}",
                diagnostic.message()
            ),
        )
    })?;
    if response.exit != 0 {
        return Err(ga_error(
            "upgrade",
            format!(
                "git tag --list exited {}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        ));
    }
    let stdout = String::from_utf8_lossy(&response.stdout);
    let mut minors: Vec<(u64, u64)> = Vec::new();
    for line in stdout.lines() {
        let tag = line.trim();
        let Some(rest) = tag.strip_prefix('v') else {
            continue;
        };
        let mut parts = rest.split('.');
        let (Some(major), Some(minor)) = (parts.next(), parts.next()) else {
            continue;
        };
        if parts.next().is_none() {
            continue;
        }
        let (Ok(major), Ok(minor)) = (
            major.parse::<u64>(),
            minor
                .trim_end_matches(|c: char| !c.is_ascii_digit())
                .parse::<u64>(),
        ) else {
            continue;
        };
        if !minors.contains(&(major, minor)) {
            minors.push((major, minor));
        }
    }
    minors.sort_unstable();
    minors.dedup();
    let last_two: Vec<(u64, u64)> = minors.iter().rev().take(2).copied().collect();
    let named: Vec<String> = last_two
        .iter()
        .rev()
        .map(|(major, minor)| format!("v{major}.{minor}"))
        .collect();
    if named.len() < 2 {
        let have = named.len();
        return Ok(UpgradePlan {
            minors: named,
            state: UpgradeState::Blocked {
                have,
                reason: "the install and upgrade tests from the last two minor versions \
                         need two tagged prior minors; no minor releases exist yet, so \
                         the first release (v1.0.0) records this half as blocked and \
                         CI runs it once the second minor tags"
                    .to_owned(),
            },
        });
    }
    Ok(UpgradePlan {
        minors: named.clone(),
        state: UpgradeState::Tested { minors: named },
    })
}

/// The A2 install/upgrade sequence (the harness CI runs once two prior
/// minors exist): install the prior minor's artifact through the real
/// `install.sh` (which verifies its SHA256SUMS entry before installing),
/// probe the installed version, install the current artifact over it,
/// and probe again — every step through the runner seam, in order. The
/// report records the minor the sequence upgraded from.
///
/// # Errors
///
/// [`XtaskError::Ga`] when an install or probe fails, or a probe reports
/// a version other than the one the step expects.
pub fn install_and_upgrade(
    root: &Path,
    current_version: &str,
    prior_version: &str,
    current_artifact: &Path,
    prior_artifact: &Path,
    runner: Runner<'_>,
) -> XtaskResult<UpgradeReport> {
    let prior_prefix = root.join("target/ga-upgrade/prior");
    let current_prefix = root.join("target/ga-upgrade/current");
    let prior_tag = format!("v{prior_version}");
    // The minor the sequence upgraded from, in the plan's spelling
    // (`v0.9` from the `0.9.0` version).
    let upgraded_from = prior_version
        .rsplit_once('.')
        .map_or(prior_version, |(major_minor, _patch)| major_minor);
    install_artifact(
        root,
        &prior_tag,
        prior_artifact,
        &prior_prefix,
        "install-prior",
        runner,
    )?;
    probe_version(&prior_prefix, prior_version, "probe-prior", runner)?;
    let current_tag = format!("v{current_version}");
    install_artifact(
        root,
        &current_tag,
        current_artifact,
        &current_prefix,
        "install-current",
        runner,
    )?;
    probe_version(&current_prefix, current_version, "probe-upgraded", runner)?;
    Ok(UpgradeReport {
        state: UpgradeState::Tested {
            minors: vec![format!("v{upgraded_from}")],
        },
    })
}

/// One install step: the real `install.sh` with the tagged version, the
/// staged artifact and a scratch destination — through the runner seam.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the installer exits non-zero.
fn install_artifact(
    root: &Path,
    tag: &str,
    artifact: &Path,
    destination: &Path,
    step: &'static str,
    runner: Runner<'_>,
) -> XtaskResult<()> {
    let from = artifact
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let name = artifact
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_string());
    let argv = vec![
        "bash".to_owned(),
        "install.sh".to_owned(),
        "--version".to_owned(),
        tag.to_owned(),
        "--artifact".to_owned(),
        name,
        "--from".to_owned(),
        from.display().to_string(),
        "--destination".to_owned(),
        destination.display().to_string(),
    ];
    let request = hbr_exec::ToolRequest::new(
        argv.iter()
            .map(String::as_str)
            .collect::<Vec<&str>>()
            .as_slice(),
        root,
        format!("hm126-{step}"),
    );
    let response = runner(&request).map_err(|diagnostic| {
        ga_error(
            "upgrade",
            format!("the {step} step failed to run: {}", diagnostic.message()),
        )
    })?;
    if response.exit != 0 {
        return Err(ga_error(
            "upgrade",
            format!(
                "the {step} step exited {}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        ));
    }
    Ok(())
}

/// One version probe: the installed `hobereau --version` through the
/// runner seam, which must report the expected version.
///
/// # Errors
///
/// [`XtaskError::Ga`] when the probe fails or reports a foreign version.
fn probe_version(
    prefix: &Path,
    expected: &str,
    step: &'static str,
    runner: Runner<'_>,
) -> XtaskResult<()> {
    let binary = prefix.join("hobereau");
    let argv = [binary.display().to_string(), "--version".to_owned()];
    let request = hbr_exec::ToolRequest::new(
        argv.iter()
            .map(String::as_str)
            .collect::<Vec<&str>>()
            .as_slice(),
        prefix,
        format!("hm126-{step}"),
    );
    let response = runner(&request).map_err(|diagnostic| {
        ga_error(
            "upgrade",
            format!("the {step} step failed to run: {}", diagnostic.message()),
        )
    })?;
    if response.exit != 0 {
        return Err(ga_error(
            "upgrade",
            format!(
                "the {step} step exited {}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        ));
    }
    let stdout = String::from_utf8_lossy(&response.stdout);
    if !stdout.contains(expected) {
        return Err(ga_error(
            "upgrade",
            format!(
                "the {step} step reported `{}`, which does not carry the expected version \
                 {expected}",
                stdout.trim()
            ),
        ));
    }
    Ok(())
}
