//! The per-project oracle parity table (HM-55): the scoreboard's
//! aggregator over the differential-oracle milestones that just went
//! `done` (HM-39 settings parity, HM-40 argv conformance, and the
//! real-project capability rows HM-55 depends on: HM-38, HM-42, HM-44,
//! HM-45, HM-46, HM-47, HM-48, HM-49, HM-53, HM-54).
//!
//! The scoreboard ([`crate::scoreboard`]) publishes the table next to the
//! corpus rows (`corpus/report.md` and the JSON verdict): one row per
//! project, one column per differential oracle. [`aggregate`] is the pure
//! aggregation over the two oracle reports and their tuples manifests (the
//! T1/T2 seam); [`collect`] is the repository-side composer that runs the
//! two oracles through their real resolution seams over the checked-in
//! captures, exactly as `cargo xtask oracle diff` / `argv-oracle diff` do.
//!
//! Failure mapping (HM-55 allocates no diagnostic block — its front matter
//! names the CLI block HBR-09xx, whose codes belong to `hbr-cli`): a
//! hostile or missing project path, an unknown tuple id or an unreadable
//! oracle input is [`XtaskError::FrontMatter`] with the parity label in
//! the milestone slot (the HM-33 manifest precedent).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::argv_oracle::{self, ArgvReport};
use crate::corpus::{self, CorpusEntry};
use crate::error::{XtaskError, XtaskResult};
use crate::oracle::{self, OracleReport, Tuple, TupleSummary};

/// The per-project parity table's schema (`corpus-parity-v1`).
pub const PARITY_SCHEMA: &str = "corpus-parity-v1";

/// The parity report's command label.
pub const PARITY_COMMAND: &str = "corpus-parity";

/// The dimension state: no regression exists.
pub const DIMENSION_OK: &str = "ok";

/// The dimension state: at least one unexplained mismatch exists.
pub const DIMENSION_REGRESSION: &str = "regression";

/// The dimension state: no captured tuple covers the project.
pub const DIMENSION_NOT_CAPTURED: &str = "not-captured";

/// The two differential-oracle milestones the table aggregates, in the
/// order the columns publish: the milestone id and its evidence noun.
pub const ORACLE_MILESTONES: [(&str, &str); 2] =
    [("HM-39", "settings parity"), ("HM-40", "argv conformance")];

/// The parity-table failure: the registered front-matter code with the
/// parity command label in the milestone slot (the HM-33 manifest
/// precedent — HM-55 allocates no diagnostic block).
fn parity_error(detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: String::from(PARITY_COMMAND),
        detail,
    }
}

/// A project path is a workspace-relative path: non-empty, not absolute
/// and free of `..` / root / prefix components. Anything else refuses
/// (P2: a hostile path escape never reaches the published table).
fn validate_project(project: &str) -> XtaskResult<()> {
    let path = Path::new(project);
    let hostile = project.trim().is_empty()
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir
                    | Component::RootDir
                    | Component::Prefix(_)
                    | Component::CurDir
            )
        });
    if hostile {
        return Err(parity_error(format!(
            "project path {project:?} is not a workspace-relative path"
        )));
    }
    Ok(())
}

/// One oracle dimension's aggregate for one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DimensionParity {
    /// The dimension state: `ok`, `regression` or `not-captured`.
    pub status: String,
    /// How many captured tuples of the project this dimension covered.
    pub tuples: usize,
    /// How many units were compared (settings: non-allowlisted keys;
    /// argv: flags).
    pub compared: usize,
    /// How many compared units matched the oracle.
    pub matched: usize,
    /// How many mismatches a ratchet entry covers.
    pub ratcheted: usize,
    /// How many unexplained mismatches (the regressions).
    pub regressions: usize,
    /// `true` when no regression exists (a not-captured dimension carries
    /// no evidence of divergence: `ok`).
    pub ok: bool,
}

impl DimensionParity {
    /// The honest empty state: nothing captured for the project.
    fn not_captured() -> Self {
        Self {
            status: String::from(DIMENSION_NOT_CAPTURED),
            tuples: 0,
            compared: 0,
            matched: 0,
            ratcheted: 0,
            regressions: 0,
            ok: true,
        }
    }

    /// Seals the aggregates into the published state: a non-zero
    /// regression count is a regression, any captured comparison without
    /// one is `ok` (an uncaptured dimension keeps `not-captured`).
    fn finish(mut self) -> Self {
        if self.regressions > 0 {
            self.status = String::from(DIMENSION_REGRESSION);
            self.ok = false;
        } else if self.tuples > 0 || self.compared > 0 {
            self.status = String::from(DIMENSION_OK);
            self.ok = true;
        }
        self
    }
}

/// One project's published parity row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectParity {
    /// The workspace-relative project path (`examples/hello-macos`).
    pub project: String,
    /// The corpus manifest entry id when the project is listed in
    /// `corpus/manifest.toml`; `None` for an oracle sample the corpus does
    /// not list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corpus: Option<String>,
    /// The settings-oracle aggregate (HM-39).
    pub settings: DimensionParity,
    /// The argv-conformance aggregate (HM-40).
    pub argv: DimensionParity,
}

/// The per-project parity report the scoreboard publishes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParityReport {
    /// The command label ([`PARITY_COMMAND`]).
    pub command: String,
    /// The report schema ([`PARITY_SCHEMA`]).
    pub schema: String,
    /// The projects' rows (sorted by project path).
    pub projects: Vec<ProjectParity>,
    /// `true` when no project carries a regression in either dimension.
    pub ok: bool,
}

impl ParityReport {
    /// The report as a JSON value (the golden rendering).
    #[must_use]
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// Maps every tuple id to its project, refusing a hostile project path
/// and a duplicate tuple id (fail closed before any aggregation).
fn tuple_projects<'tuple>(
    tuples: &'tuple [Tuple],
    oracle_label: &str,
) -> XtaskResult<BTreeMap<&'tuple str, &'tuple str>> {
    let mut projects: BTreeMap<&'tuple str, &'tuple str> = BTreeMap::new();
    for tuple in tuples {
        validate_project(&tuple.project)?;
        if projects
            .insert(tuple.id.as_str(), tuple.project.as_str())
            .is_some()
        {
            return Err(parity_error(format!(
                "{oracle_label} tuple id {} appears twice",
                tuple.id
            )));
        }
    }
    Ok(projects)
}

/// Aggregates the two oracle reports into the per-project parity table.
///
/// The project set is the union of the workspace corpus entries (their
/// `repo` path) and every tuple's `project` — so a project the corpus
/// lists without a capture publishes `not-captured` honestly, and a
/// captured sample the corpus does not list still appears (with no
/// `corpus` id). Every report tuple id must resolve to a tuple in the
/// manifest: an unknown id refuses rather than silently dropping evidence
/// (P2).
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a hostile project path, a duplicate
/// tuple id or a report tuple id absent from the tuples manifest.
pub fn aggregate(
    entries: &[CorpusEntry],
    settings_tuples: &[Tuple],
    settings: &OracleReport,
    argv_tuples: &[Tuple],
    argv: &ArgvReport,
) -> XtaskResult<ParityReport> {
    let settings_projects = tuple_projects(settings_tuples, "settings-oracle")?;
    let argv_projects = tuple_projects(argv_tuples, "argv-oracle")?;
    for summary in &settings.tuples {
        if !settings_projects.contains_key(summary.tuple.as_str()) {
            return Err(parity_error(format!(
                "the settings-oracle report carries tuple {} with no tuples-manifest entry",
                summary.tuple
            )));
        }
    }
    for summary in &argv.tuples {
        if !argv_projects.contains_key(summary.tuple.as_str()) {
            return Err(parity_error(format!(
                "the argv-oracle report carries tuple {} with no tuples-manifest entry",
                summary.tuple
            )));
        }
    }

    // The published project set: workspace corpus entries (path entries)
    // plus every captured/declared tuple project, sorted (BTreeSet).
    let mut projects: BTreeSet<String> = BTreeSet::new();
    let mut corpus_ids: BTreeMap<String, String> = BTreeMap::new();
    for entry in entries {
        if entry.source == "workspace" {
            validate_project(&entry.repo)?;
            corpus_ids.insert(entry.repo.clone(), entry.id.clone());
            projects.insert(entry.repo.clone());
        }
    }
    for project in settings_projects.values().chain(argv_projects.values()) {
        projects.insert((*project).to_owned());
    }

    let settings_by_id: BTreeMap<&str, &TupleSummary> = settings
        .tuples
        .iter()
        .map(|summary| (summary.tuple.as_str(), summary))
        .collect();
    let mut rows: Vec<ProjectParity> = Vec::with_capacity(projects.len());
    for project in &projects {
        let mut settings_dimension = DimensionParity::not_captured();
        for (tuple_id, tuple_project) in &settings_projects {
            if *tuple_project != project.as_str() {
                continue;
            }
            if let Some(summary) = settings_by_id.get(tuple_id) {
                settings_dimension.tuples += 1;
                settings_dimension.compared += summary.keys_compared;
                settings_dimension.matched += summary.matched;
                settings_dimension.ratcheted += summary.ratcheted;
            }
        }
        let mut argv_dimension = DimensionParity::not_captured();
        for summary in &argv.tuples {
            if argv_projects.get(summary.tuple.as_str()).copied() != Some(project.as_str()) {
                continue;
            }
            argv_dimension.tuples += 1;
            argv_dimension.compared += summary.flags_compared;
            argv_dimension.matched += summary.matched;
            argv_dimension.ratcheted += summary.ratcheted;
            argv_dimension.regressions += summary.oracle_only;
        }
        let settings_dimension = settings_dimension.finish();
        let argv_dimension = argv_dimension.finish();
        rows.push(ProjectParity {
            project: project.clone(),
            corpus: corpus_ids.get(project).cloned(),
            settings: settings_dimension,
            argv: argv_dimension,
        });
    }
    let ok = rows.iter().all(|row| row.settings.ok && row.argv.ok);
    Ok(ParityReport {
        command: String::from(PARITY_COMMAND),
        schema: String::from(PARITY_SCHEMA),
        projects: rows,
        ok,
    })
}

/// Renders one dimension's markdown cell: `not-captured` with no
/// evidence, otherwise the state plus the aggregate counts.
fn render_dimension(dimension: &DimensionParity) -> String {
    if dimension.status == DIMENSION_NOT_CAPTURED {
        return String::from(DIMENSION_NOT_CAPTURED);
    }
    format!(
        "{}: {} tuples, {}/{} matched, {} ratcheted, {} regressions",
        dimension.status,
        dimension.tuples,
        dimension.matched,
        dimension.compared,
        dimension.ratcheted,
        dimension.regressions
    )
}

/// Renders the per-project parity table markdown (the scoreboard append;
/// deterministic and golden-pinned by the HM-55 parity tests).
#[must_use]
pub fn render_markdown(report: &ParityReport) -> String {
    use std::fmt::Write as _;
    let mut markdown = String::new();
    let _ = writeln!(
        markdown,
        "<!-- {PARITY_SCHEMA}: generated by `cargo xtask corpus report` from the oracle \
         reports; do not edit by hand (HM-55). -->"
    );
    markdown.push_str("## Per-project oracle parity (HM-55)\n\n");
    let _ = writeln!(
        markdown,
        "Aggregated per project from the {} and {} ({}): a project with no \
         captured tuple publishes `not-captured` honestly; a regression makes the report \
         check fail.",
        ORACLE_MILESTONES[0].1, ORACLE_MILESTONES[1].1, PARITY_SCHEMA
    );
    markdown.push('\n');
    let _ = writeln!(
        markdown,
        "| project | corpus | {} ({}) | {} ({}) |",
        ORACLE_MILESTONES[0].1,
        ORACLE_MILESTONES[0].0,
        ORACLE_MILESTONES[1].1,
        ORACLE_MILESTONES[1].0
    );
    markdown.push_str("|---|---|---|---|\n");
    for row in &report.projects {
        let _ = writeln!(
            markdown,
            "| {} | {} | {} | {} |",
            row.project,
            row.corpus.as_deref().unwrap_or("-"),
            render_dimension(&row.settings),
            render_dimension(&row.argv)
        );
    }
    markdown
}

/// Composes the parity report from the repository's checked-in oracle
/// inputs: the tuple manifests, the captures and the ratchets under
/// `tools/oracle/` and `tools/argv-oracle/`, the real resolution seams
/// (`oracle::resolve_tuple_settings`, `argv_oracle::planned_invocations`)
/// and the corpus manifest the project ids join against. The exact same
/// inputs the nightly `oracle diff` / `argv-oracle diff` steps read.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when an input cannot be read,
/// [`XtaskError::FrontMatter`] when an input does not validate,
/// [`XtaskError::OracleStep`] when a resolution step fails, and the
/// aggregation refusals documented on [`aggregate`].
pub fn collect(root: &Path) -> XtaskResult<ParityReport> {
    let entries = corpus::load_manifest(root, None)?;
    let settings_tuples = oracle::load_tuples(root, &root.join(oracle::DEFAULT_TUPLES))?;
    let settings_captures = oracle::load_captures(&root.join(oracle::DEFAULT_CAPTURES_DIR))?;
    let settings_ratchet = oracle::load_ratchet(&root.join(oracle::DEFAULT_RATCHET))?;
    let settings = oracle::diff(&settings_captures, &settings_ratchet, &mut |capture| {
        oracle::resolve_tuple_settings(root, capture)
    })?;
    let argv_tuples = argv_oracle::load_tuples(root, &root.join(argv_oracle::DEFAULT_TUPLES))?;
    let argv_captures = argv_oracle::load_captures(&root.join(argv_oracle::DEFAULT_CAPTURES_DIR))?;
    let argv_ratchet = argv_oracle::load_ratchet(&root.join(argv_oracle::DEFAULT_RATCHET))?;
    let argv = argv_oracle::diff(&argv_captures, &argv_ratchet, &mut |capture| {
        argv_oracle::planned_invocations(root, capture, "oracle-fingerprint")
    })?;
    aggregate(&entries, &settings_tuples, &settings, &argv_tuples, &argv)
}
