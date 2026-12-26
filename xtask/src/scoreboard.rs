//! The HM-120 compatibility scoreboard (`cargo xtask corpus report` /
//! `cargo xtask corpus gaps`): the pass/known-gap/fail scoreboard over the
//! corpus ledger rows and the known-gaps ratchet.
//!
//! HM-120 A2: "The nightly report publishes per-project status, R0 result
//! and speedup vs xcodebuild, generated from ledger rows." — enforced by
//! [`build_report`] (the pure decision core over the ledger rows the
//! HM-33/HM-120 run appends) and [`render_markdown`] (the published
//! `corpus/report.md`, schema [`REPORT_SCHEMA`]). The speedup is the timed
//! `xcodebuild` reference row's seconds (the manifest's `reference` argv,
//! recorded by the run as one [`crate::corpus::REFERENCE_CLAIM`] row) over
//! the passing attempt's seconds; an entry without either side publishes
//! `n/a` honestly.
//!
//! HM-120 A3: "A failure without an assigned gap or HBR code breaks the
//! report check." — a regressed project with no `corpus/gaps.toml`
//! entry fails the check (the verdict's `ReportVerdict::ok` is `false`,
//! the command exits non-zero).
//!
//! HM-120 A4: "Known gaps reference milestone IDs and shrink
//! monotonically (ratchet)." — a gap names a real `milestones/HM-NN.md`
//! (a ghost reference fails the check), and a gap on a project whose
//! latest ledger rows pass is stale: the check breaks (the set may only
//! shrink) and [`refresh_gaps`] removes it without ever adding one
//! (adding a gap is a human edit, the HM-39 `Ratchet` pattern).
//!
//! Failure mapping (HM-120 allocates no diagnostic block — the front
//! matter's recorded constraint): an unparsable or stale-foreign-schema
//! gaps file is [`XtaskError::FrontMatter`] with the gaps path in the
//! milestone slot (the HM-33 manifest precedent), an unwritable report is
//! [`XtaskError::RepoFile`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::corpus::{CorpusEntry, LedgerRow};
use crate::error::{XtaskError, XtaskResult, io_repo};
use crate::parity::{self, ParityReport};

/// The reference-build claim (`xcodebuild-ref`), re-exported from the
/// corpus ledger (the scoreboard classifies the rows by it).
pub use crate::corpus::REFERENCE_CLAIM;

/// The gaps ratchet's schema (`corpus-gaps-v1`).
pub const GAPS_SCHEMA: &str = "corpus-gaps-v1";

/// The checked-in gaps ratchet path (the `report`/`gaps` default).
pub const DEFAULT_GAPS: &str = "corpus/gaps.toml";

/// The published scoreboard's schema (`corpus-report-v1`).
pub const REPORT_SCHEMA: &str = "corpus-report-v1";

/// The published scoreboard path (the `report` default; the nightly job
/// uploads it as the `corpus-report` artifact).
pub const DEFAULT_REPORT: &str = "corpus/report.md";

/// The report command label.
pub const REPORT_COMMAND: &str = "corpus-report";

/// The project statuses the scoreboard publishes (HM-120 A2). `pass` —
/// the project's latest ledger attempt reproduced; `known-gap` — it
/// regressed and carries an assigned gap (A3's assignment); `fail` — it
/// regressed without an assignment (breaks the check); `not-run` — the
/// ledger carries no rows for it yet.
pub const STATUS_PASS: &str = "pass";
pub const STATUS_KNOWN_GAP: &str = "known-gap";
pub const STATUS_FAIL: &str = "fail";
pub const STATUS_NOT_RUN: &str = "not-run";

/// The R0 results the scoreboard publishes: `ok` (reproduced),
/// `regressed` or `not-run`.
pub const R0_OK: &str = "ok";
pub const R0_REGRESSED: &str = "regressed";
pub const R0_NOT_RUN: &str = "not-run";

/// One known-gap assignment of `corpus/gaps.toml`: the corpus entry it
/// covers, the milestone ID that owns the gap (A4: the reference is a real
/// `milestones/HM-NN.md`), and the optional HBR code the failure maps to
/// (A3's alternative assignment).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapEntry {
    /// The corpus entry id the gap covers.
    pub id: String,
    /// The milestone ID that owns the gap (`HM-42` — the file must exist).
    pub milestone: String,
    /// The optional HBR diagnostic code the failure maps to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hbr: Option<String>,
    /// The optional human note (the ratchet's rationale).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Deserialize)]
struct GapsFile {
    schema: String,
    #[serde(default)]
    gap: Vec<GapEntry>,
}

/// One project's published scoreboard row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectReport {
    /// The corpus entry id.
    pub id: String,
    /// The entry's HM-120 category.
    pub category: String,
    /// The entry's recorded license (the scope's "license check per
    /// entry" — the metadata rides the published row).
    pub license: String,
    /// The project status (`pass` / `known-gap` / `fail` / `not-run`).
    pub status: String,
    /// The R0 result (`ok` / `regressed` / `not-run`).
    pub r0: String,
    /// The speedup vs the timed xcodebuild reference (`reference seconds
    /// over the passing attempt's seconds`, 2-decimal rounded); `None`
    /// publishes `n/a` (no reference row or no passing attempt yet).
    pub speedup: Option<f64>,
    /// The rendered assignment (the gap's milestone ID, with the HBR code
    /// when recorded, or `-`).
    pub assigned: String,
}

/// The scoreboard verdict: the per-project rows (A2), the check findings
/// (A3/A4) and the overall verdict the command's exit code carries.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportVerdict {
    /// The command label (`corpus-report`).
    pub command: String,
    /// The report schema (`corpus-report-v1`).
    pub schema: String,
    /// The projects' published rows (manifest order).
    pub projects: Vec<ProjectReport>,
    /// The failing projects without an assigned gap or HBR code (A3: a
    /// non-empty list breaks the report check).
    pub unassigned_failures: Vec<String>,
    /// The stale gaps — a gap on a project whose latest ledger rows pass
    /// (A4: the ratchet can only shrink; refresh removes them).
    pub stale_gaps: Vec<String>,
    /// The gap milestone references without a `milestones/HM-NN.md` file
    /// (A4: the reference is a real milestone ID or nothing).
    pub ghost_milestones: Vec<String>,
    /// The per-project oracle parity table (HM-55) when the report was
    /// built over the oracle inputs ([`ReportVerdict::with_parity`]);
    /// `None` over the ledger rows alone (the HM-120 pins).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parity: Option<ParityReport>,
    /// The overall check verdict (`true` when all three finding lists are
    /// empty and no parity regression exists — the `--check` exit code
    /// carries this).
    pub ok: bool,
}

impl ReportVerdict {
    /// Attaches the per-project parity table (HM-55) to the verdict: the
    /// table rides the published markdown and the JSON verdict, and a
    /// parity regression breaks the check exactly like an unassigned
    /// failure.
    #[must_use]
    pub fn with_parity(mut self, parity: ParityReport) -> Self {
        self.ok = self.ok && parity.ok;
        self.parity = Some(parity);
        self
    }
}

/// The gaps-file failure: the registered front-matter code with the gaps
/// path in the milestone slot (the HM-33 manifest precedent — HM-120
/// allocates no diagnostic block).
fn gaps_error(detail: String) -> XtaskError {
    XtaskError::FrontMatter {
        milestone: String::from(DEFAULT_GAPS),
        detail,
    }
}

/// `true` when the text is the milestone-ID shape (`HM-` + digits) A4's
/// references use.
fn is_milestone_id(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("HM-") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit())
}

/// Parses and validates the gaps ratchet text: the schema header must
/// match [`GAPS_SCHEMA`], every gap names a non-empty entry id and a
/// milestone-ID-shaped `HM-NN` reference, and an optional HBR code is
/// non-empty. (The milestone FILE's existence is the check's business —
/// [`build_report`] needs the repository root for it.)
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for a non-parsable file, a foreign schema
/// or a malformed gap.
pub fn parse_gaps(text: &str) -> XtaskResult<Vec<GapEntry>> {
    let file: GapsFile = toml::from_str(text)
        .map_err(|detail| gaps_error(format!("the gaps ratchet is not valid TOML: {detail}")))?;
    if file.schema != GAPS_SCHEMA {
        return Err(gaps_error(format!(
            "schema {:?} is not {:?}",
            file.schema, GAPS_SCHEMA
        )));
    }
    for gap in &file.gap {
        if gap.id.trim().is_empty() {
            return Err(gaps_error(String::from("a gap carries no entry id")));
        }
        if !is_milestone_id(&gap.milestone) {
            return Err(gaps_error(format!(
                "gap {} carries milestone {:?} which is not an HM-NN milestone ID",
                gap.id, gap.milestone
            )));
        }
        if gap.hbr.as_deref().is_some_and(|hbr| hbr.trim().is_empty()) {
            return Err(gaps_error(format!(
                "gap {} carries an empty HBR code",
                gap.id
            )));
        }
    }
    Ok(file.gap)
}

/// The final R0 attempt of one entry over the ledger rows (`None` when
/// the ledger has no rows for it): the highest attempt number wins.
fn final_r0_attempt<'row>(entry_id: &str, rows: &'row [LedgerRow]) -> Option<&'row LedgerRow> {
    rows.iter()
        .filter(|row| row.entry == entry_id && row.claim.starts_with("r0-"))
        .max_by_key(|row| row.attempt)
}

/// Builds the scoreboard over the manifest entries, the ledger rows the
/// run appended and the parsed gaps ratchet. Pure over its inputs except
/// the A4 milestone-FILE existence check (the repository root is the
/// only environmental fact). The verdict's `ok` field IS the report
/// check: a failure without an assignment (A3), a stale gap or a ghost
/// milestone reference (A4) makes it `false`.
#[must_use]
pub fn build_report(
    entries: &[CorpusEntry],
    rows: &[LedgerRow],
    gaps: &[GapEntry],
    root: &Path,
) -> ReportVerdict {
    let mut projects: Vec<ProjectReport> = Vec::with_capacity(entries.len());
    let mut unassigned_failures: Vec<String> = Vec::new();
    for entry in entries {
        let gap = gaps.iter().find(|gap| gap.id == entry.id);
        let final_attempt = final_r0_attempt(&entry.id, rows);
        let (status, r0) = match final_attempt {
            None => (STATUS_NOT_RUN, R0_NOT_RUN),
            Some(row) if row.reproducible => (STATUS_PASS, R0_OK),
            Some(_) => {
                if gap.is_some() {
                    (STATUS_KNOWN_GAP, R0_REGRESSED)
                } else {
                    unassigned_failures.push(entry.id.clone());
                    (STATUS_FAIL, R0_REGRESSED)
                }
            }
        };
        // The speedup (A2): the timed reference row's seconds over the
        // passing attempt's seconds, both the minimum over the entry's
        // rows (the recorded retry policy may produce several attempts;
        // the reference may have been re-run). 2-decimal rounded.
        let hobereau_secs = rows
            .iter()
            .filter(|row| row.entry == entry.id && row.claim.starts_with("r0-") && row.reproducible)
            .filter_map(|row| row.seconds)
            .min_by(f64::total_cmp);
        let reference_secs = rows
            .iter()
            .filter(|row| row.entry == entry.id && row.claim == REFERENCE_CLAIM && row.reproducible)
            .filter_map(|row| row.seconds)
            .min_by(f64::total_cmp);
        let speedup = hobereau_secs
            .zip(reference_secs)
            .map(|(hob, reference)| (reference / hob * 100.0).round() / 100.0);
        let assigned = gap.map_or_else(
            || String::from("-"),
            |gap| match &gap.hbr {
                Some(hbr) => format!("{} ({hbr})", gap.milestone),
                None => gap.milestone.clone(),
            },
        );
        projects.push(ProjectReport {
            id: entry.id.clone(),
            category: entry.category.clone(),
            license: entry.license.clone(),
            status: status.to_owned(),
            r0: r0.to_owned(),
            speedup,
            assigned,
        });
    }
    // A4: the gap references are real milestone files, and no gap survives
    // a project that now passes (the ratchet can only shrink).
    let mut stale_gaps: Vec<String> = Vec::new();
    let mut ghost_milestones: Vec<String> = Vec::new();
    for gap in gaps {
        let milestone_file = root
            .join("milestones")
            .join(format!("{}.md", gap.milestone));
        if !is_milestone_id(&gap.milestone) || !milestone_file.is_file() {
            ghost_milestones.push(gap.milestone.clone());
        }
        if final_r0_attempt(&gap.id, rows).is_some_and(|row| row.reproducible) {
            stale_gaps.push(gap.id.clone());
        }
    }
    let ok = unassigned_failures.is_empty() && stale_gaps.is_empty() && ghost_milestones.is_empty();
    ReportVerdict {
        command: String::from(REPORT_COMMAND),
        schema: String::from(REPORT_SCHEMA),
        projects,
        unassigned_failures,
        stale_gaps,
        ghost_milestones,
        parity: None,
        ok,
    }
}

/// Renders the published scoreboard markdown: the schema-versioned header
/// comment, the per-project table with the A2 columns (status, R0 result,
/// speedup vs xcodebuild) and the assignment column. Deterministic —
/// golden-pinned by the HM-120 tests.
#[must_use]
pub fn render_markdown(verdict: &ReportVerdict) -> String {
    use std::fmt::Write as _;
    let mut markdown = String::new();
    let _ = writeln!(
        markdown,
        "<!-- {REPORT_SCHEMA}: generated by `cargo xtask corpus report` from the corpus \
         ledger rows; do not edit by hand (HM-120 A2). -->"
    );
    markdown.push_str("# hobereau compatibility scoreboard (HM-120)\n\n");
    let _ = writeln!(
        markdown,
        "Generated from {} ledger rows. Statuses: pass / known-gap / fail / not-run; a \
         failure without an assigned gap or HBR code breaks the report check (HM-120 \
         A3); known gaps reference milestone IDs and shrink monotonically (HM-120 \
         A4).",
        verdict.projects.len()
    );
    markdown.push('\n');
    markdown.push_str(
        "| project | category | license | status | R0 | speedup vs xcodebuild | assigned |\n",
    );
    markdown.push_str("|---|---|---|---|---|---|---|\n");
    for project in &verdict.projects {
        let speedup = project
            .speedup
            .map_or_else(|| String::from("n/a"), |speedup| format!("{speedup:.2}x"));
        let _ = writeln!(
            markdown,
            "| {} | {} | {} | {} | {} | {} | {} |",
            project.id,
            project.category,
            project.license,
            project.status,
            project.r0,
            speedup,
            project.assigned
        );
    }
    if let Some(parity) = &verdict.parity {
        markdown.push('\n');
        markdown.push_str(&parity::render_markdown(parity));
    }
    markdown
}

/// Writes the published scoreboard to `corpus/report.md` (or the `--out`
/// override, workspace-relative).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the file cannot be written.
pub fn write_report(root: &Path, out: Option<&Path>, markdown: &str) -> XtaskResult<PathBuf> {
    let path = out.map_or_else(|| root.join(DEFAULT_REPORT), Path::to_path_buf);
    std::fs::write(&path, markdown).map_err(|source| io_repo(&path, source))?;
    Ok(path)
}

/// Renders the canonical gaps ratchet text: the schema header and one
/// `[[gap]]` block per remaining gap in id order, fields in a fixed order
/// (id, milestone, hbr, note). The refresh and the human edits both land
/// in this shape, so the file stays deterministic and diffable.
#[must_use]
fn render_gaps(gaps: &[GapEntry]) -> String {
    use std::fmt::Write as _;
    let mut text = format!("schema = \"{GAPS_SCHEMA}\"\n");
    for gap in gaps {
        let _ = writeln!(text, "\n[[gap]]\nid = \"{}\"", gap.id);
        let _ = writeln!(text, "milestone = \"{}\"", gap.milestone);
        if let Some(hbr) = &gap.hbr {
            let _ = writeln!(text, "hbr = \"{hbr}\"");
        }
        if let Some(note) = &gap.note {
            let _ = writeln!(text, "note = \"{note}\"");
        }
    }
    text
}

/// The gaps ratchet's shrink step (HM-120 A4): reads the ledger and the
/// gaps file, removes every gap whose project's latest ledger rows pass,
/// rewrites the file canonically and returns the removed entry ids. Never
/// adds a gap — a failing project without an assignment stays unassigned
/// (adding one is a human edit; the report check breaks until it happens).
///
/// A missing ledger or gaps file is an empty set (nothing to shrink), the
/// honest fresh-corpus state.
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] when the gaps file does not parse,
/// [`XtaskError::RepoFile`] when the ledger or the ratchet cannot be read
/// or written.
pub fn refresh_gaps(ledger: &Path, gaps: &Path) -> XtaskResult<Vec<String>> {
    let rows = if ledger.is_file() {
        crate::corpus::read_ledger(ledger)?
    } else {
        Vec::new()
    };
    let parsed = if gaps.is_file() {
        let text = std::fs::read_to_string(gaps).map_err(|source| io_repo(gaps, source))?;
        parse_gaps(&text)?
    } else {
        Vec::new()
    };
    let mut removed: Vec<String> = Vec::new();
    let mut kept: Vec<GapEntry> = Vec::new();
    for gap in parsed {
        if final_r0_attempt(&gap.id, &rows).is_some_and(|row| row.reproducible) {
            removed.push(gap.id.clone());
        } else {
            kept.push(gap);
        }
    }
    kept.sort_by(|left, right| left.id.cmp(&right.id));
    std::fs::write(gaps, render_gaps(&kept)).map_err(|source| io_repo(gaps, source))?;
    Ok(removed)
}
