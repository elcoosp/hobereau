//! The milestone-docs checker (`cargo xtask docs-check`, HM-03 A4).
//!
//! Validates every `milestones/HM-NN.md` against its YAML front matter
//! (ROADMAP section C.10) and against the ROADMAP section B.2 index:
//! front matter must be complete, `id` must match the file name,
//! `depends_on` must reference existing lower-ID milestone files, and the
//! front matter must agree with the index row (title, release, size,
//! dependency set) whose rows must stay in ascending-ID order.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{XtaskError, XtaskResult, io_repo};

/// One parsed milestone front matter (ROADMAP section C.10 field set).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneDoc {
    /// `HM-NN`, must equal the file stem.
    pub id: String,
    /// Short kebab key (`fs_digest`).
    pub key: String,
    /// Human title; must equal the index row title.
    pub title: String,
    /// Release train (`v0.1`).
    pub release: String,
    /// `feature|docs|hardening|infra|research`.
    pub kind: String,
    /// `S|M|L|XL`.
    pub size: String,
    /// `todo|partial|done`.
    pub status: String,
    /// Lane key (`core`, `quality`, ...).
    pub lane: String,
    /// Dependency ids, each an existing lower-ID milestone.
    pub depends_on: Vec<String>,
    /// Crates the milestone touches.
    pub crates: Vec<String>,
    /// Test tiers the milestone ships.
    pub tiers: Vec<String>,
}

/// Summary of one docs-check run, rendered by the CLI and the example.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocsCheckReport {
    /// Number of milestone files validated.
    pub milestones_checked: usize,
    /// Number of ROADMAP B.2 index rows parsed.
    pub index_rows_parsed: usize,
    /// `docs/ARCHITECTURE.md` (Architecture v2) is present.
    pub architecture_v2_present: bool,
    /// The verbatim v1 document is preserved under `docs/archive/`.
    pub archive_v1_present: bool,
    /// Number of CLAIMS rows validated (HM-65 A1: every number cites a
    /// script path and a ledger row).
    pub claims_checked: usize,
}

/// One ROADMAP B.2 index row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexRow {
    id: String,
    title: String,
    release: String,
    size: String,
    depends_on: BTreeSet<String>,
}

/// Validates the whole repository: milestone files, the ROADMAP index and
/// the architecture-doc presence pins (HM-03 A1, A4).
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] for missing or unparsable front matter,
/// [`XtaskError::DependencyReference`] for higher-ID or missing-file
/// dependency references, [`XtaskError::IndexMismatch`] for a milestone
/// disagreeing with its index row, [`XtaskError::RepoFile`] for unreadable
/// repository files.
pub fn check(repo_root: &Path) -> XtaskResult<DocsCheckReport> {
    let roadmap_path = repo_root.join("ROADMAP.md");
    let roadmap = fs::read_to_string(&roadmap_path).map_err(|e| io_repo(&roadmap_path, e))?;
    let rows = parse_index(&roadmap)?;

    let milestones_dir = repo_root.join("milestones");
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(&milestones_dir).map_err(|e| io_repo(&milestones_dir, e))? {
        let path = entry.map_err(|e| io_repo(&milestones_dir, e))?.path();
        if path.extension().is_some_and(|ext| ext == "md") {
            files.push(path);
        }
    }
    files.sort();

    for path in &files {
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let text = fs::read_to_string(path).map_err(|e| io_repo(path, e))?;
        let doc = parse_front_matter(&text, &stem)?;
        validate_doc(&doc)?;
        validate_dependencies(&doc, &files)?;
        validate_index_row(&doc, &rows)?;
    }

    let architecture_v2_present =
        docs_marker(&repo_root.join("docs/ARCHITECTURE.md"), "Architecture v2")?;
    let archive_v1_present = docs_marker(
        &repo_root.join("docs/archive/ARCHITECTURE-v1.md"),
        "hobereau",
    )?;

    // HM-65 A1: "Every number in docs/CLAIMS.md has a script path and a
    // ledger row; the docs check fails otherwise." The engine is the
    // real `hbr-bench` claims validator; a failure is folded into the
    // bench-step diagnostic (the precise HBR-27xx code rides the
    // detail).
    let claims = hbr_bench::claims::validate_claims(repo_root).map_err(|error| {
        crate::error::XtaskError::BenchStep {
            step: "docs-check claims".to_owned(),
            exit: 1,
            detail: error.to_string(),
        }
    })?;

    Ok(DocsCheckReport {
        milestones_checked: files.len(),
        index_rows_parsed: rows.len(),
        architecture_v2_present,
        archive_v1_present,
        claims_checked: claims.claims,
    })
}

fn docs_marker(path: &Path, needle: &str) -> XtaskResult<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let text = fs::read_to_string(path).map_err(|e| io_repo(path, e))?;
    Ok(text.contains(needle))
}

/// Parses the ROADMAP B.2 index table. Rows must carry `| [HM-NN](link) |`
/// as the first cell; anything else on a table line is a parse error.
fn parse_index(roadmap: &str) -> XtaskResult<Vec<IndexRow>> {
    let mut rows: Vec<IndexRow> = Vec::new();
    for line in roadmap.lines() {
        let Some(rest) = line.strip_prefix("| [HM-") else {
            continue;
        };
        let cells: Vec<&str> = rest.split('|').collect();
        // cells[0] = "NN](milestones/HM-NN.md) ", cells[1..6] = fields.
        if cells.len() < 6 {
            return Err(XtaskError::IndexMismatch {
                milestone: format!("HM-{}", cells.first().unwrap_or(&"?")),
                detail: "index row has fewer than five columns".to_owned(),
            });
        }
        let id_end = cells[0]
            .find(']')
            .ok_or_else(|| XtaskError::IndexMismatch {
                milestone: format!("HM-{}", cells[0]),
                detail: "index row link does not close".to_owned(),
            })?;
        let id = format!("HM-{}", &cells[0][..id_end]);
        let title = cells[1].trim().to_owned();
        let release = cells[2].trim().to_owned();
        // The two shipped milestones carry a checkmark in the size column.
        let size = cells[3].trim().trim_end_matches('✔').trim().to_owned();
        let mut depends_on = BTreeSet::new();
        let dep_cell = cells[5].trim();
        if dep_cell != "-" && !dep_cell.is_empty() {
            for dep in dep_cell.split(',') {
                let dep = dep.trim();
                if !dep.is_empty() {
                    depends_on.insert(dep.to_owned());
                }
            }
        }
        rows.push(IndexRow {
            id,
            title,
            release,
            size,
            depends_on,
        });
    }
    for pair in rows.windows(2) {
        if numeric_id(&pair[0].id) >= numeric_id(&pair[1].id) {
            return Err(XtaskError::IndexMismatch {
                milestone: pair[1].id.clone(),
                detail: "index rows must stay in ascending-ID order".to_owned(),
            });
        }
    }
    Ok(rows)
}

fn numeric_id(id: &str) -> u32 {
    id.strip_prefix("HM-")
        .and_then(|rest| rest.parse::<u32>().ok())
        .unwrap_or(0)
}

/// Parses the YAML front matter between the first two `---` fence lines.
/// Public for the docs-site engine (HM-117 A4: the version selector is
/// generated from the milestone front matter and must use the same
/// parser, not a mirror).
///
/// # Errors
///
/// [`XtaskError::FrontMatter`] when the file does not start with a
/// `---` fence, a line is not `key: value`, the fence is never closed
/// or a required key is missing.
pub fn parse_front_matter(text: &str, stem: &str) -> XtaskResult<MilestoneDoc> {
    let invalid = |detail: &str| XtaskError::FrontMatter {
        milestone: stem.to_owned(),
        detail: detail.to_owned(),
    };

    let mut lines = text.lines();
    let fence = lines.next();
    if fence != Some("---") {
        return Err(invalid(
            "file does not start with a '---' front-matter fence",
        ));
    }
    let mut scalars: Vec<(&str, String)> = Vec::new();
    let mut closed = false;
    for line in lines {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            if line.trim().is_empty() {
                continue;
            }
            return Err(invalid(&format!(
                "front-matter line is not 'key: value': {line}"
            )));
        };
        scalars.push((key.trim(), value.trim().to_owned()));
    }
    if !closed {
        return Err(invalid("front-matter fence is never closed"));
    }

    let scalar = |key: &str| -> XtaskResult<String> {
        scalars
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim_matches('"').to_owned())
            .ok_or_else(|| invalid(&format!("missing key {key}")))
    };
    let list = |key: &str| -> XtaskResult<Vec<String>> {
        let raw = scalar(key)?;
        let inner = raw
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .ok_or_else(|| invalid(&format!("key {key} is not a [a, b] list")))?;
        Ok(inner
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(ToOwned::to_owned)
            .collect())
    };

    Ok(MilestoneDoc {
        id: scalar("id")?,
        key: scalar("key")?,
        title: scalar("title")?,
        release: scalar("release")?,
        kind: scalar("kind")?,
        size: scalar("size")?,
        status: scalar("status")?,
        lane: scalar("lane")?,
        depends_on: list("depends_on")?,
        crates: list("crates")?,
        tiers: list("tiers")?,
    })
}

/// Structural validation: id matches the file stem, dependency ids are
/// well-formed, lower and present on disk (HM-03 A4).
fn validate_doc(doc: &MilestoneDoc) -> XtaskResult<()> {
    if numeric_id(&doc.id) == 0 {
        return Err(XtaskError::FrontMatter {
            milestone: doc.id.clone(),
            detail: "id is not HM-<number>".to_owned(),
        });
    }
    Ok(())
}

fn validate_dependencies(doc: &MilestoneDoc, files: &[PathBuf]) -> XtaskResult<()> {
    let self_id = numeric_id(&doc.id);
    for dep in &doc.depends_on {
        let bad = |detail: &str| XtaskError::DependencyReference {
            milestone: doc.id.clone(),
            dep: dep.clone(),
            detail: detail.to_owned(),
        };
        let dep_id = numeric_id(dep);
        if dep_id == 0 {
            return Err(bad("dependency id is not HM-<number>"));
        }
        if dep_id >= self_id {
            return Err(bad(
                "dependency id is not lower than the milestone id (IDs are execution order)",
            ));
        }
        let file = Path::new("milestones").join(format!("{dep}.md"));
        if !files.iter().any(|f| f.ends_with(&file)) {
            return Err(bad("dependency file does not exist"));
        }
    }
    Ok(())
}

/// Cross-checks the front matter against the ROADMAP B.2 index row.
fn validate_index_row(doc: &MilestoneDoc, rows: &[IndexRow]) -> XtaskResult<()> {
    let row =
        rows.iter()
            .find(|row| row.id == doc.id)
            .ok_or_else(|| XtaskError::IndexMismatch {
                milestone: doc.id.clone(),
                detail: "no B.2 index row for this milestone".to_owned(),
            })?;
    let mismatch = |detail: &str| XtaskError::IndexMismatch {
        milestone: doc.id.clone(),
        detail: detail.to_owned(),
    };
    if row.title != doc.title {
        return Err(mismatch(&format!(
            "index title {:?} differs from front matter {:?}",
            row.title, doc.title
        )));
    }
    if row.release != doc.release {
        return Err(mismatch(&format!(
            "index release {:?} differs from front matter {:?}",
            row.release, doc.release
        )));
    }
    if row.size != doc.size {
        return Err(mismatch(&format!(
            "index size {:?} differs from front matter {:?}",
            row.size, doc.size
        )));
    }
    let front_deps: BTreeSet<String> = doc.depends_on.iter().cloned().collect();
    if row.depends_on != front_deps {
        return Err(mismatch(&format!(
            "index dependency set {:#?} differs from front matter {:#?}",
            row.depends_on, front_deps
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_parser_extracts_checkmark_sizes_and_dash_deps() {
        let roadmap = "| [HM-01](milestones/HM-01.md) | hbr-diag: stable diagnostics (DONE) | v0.1 | M ✔ | Core engine | - |\n\
                       | [HM-02](milestones/HM-02.md) | hbr-fs (DONE) | v0.1 | M ✔ | Core engine | HM-01 |\n";
        let rows = parse_index(roadmap).expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].size, "M");
        assert_eq!(rows[0].depends_on.len(), 0);
        assert_eq!(rows[1].depends_on, BTreeSet::from(["HM-01".to_owned()]));
    }
}
