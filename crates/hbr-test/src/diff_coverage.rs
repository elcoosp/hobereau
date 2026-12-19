//! The diff-coverage lane (HM-93 A4 and the scope's diff base): the
//! changed-line set parses from a unified diff — the documented `git
//! diff -U0 --no-color <base>` shape, planned over the sanctioned
//! [`hbr_exec::ToolDriver`] seam (git exists on every host the run
//! lane runs) — and the coverage report narrows to the changed lines:
//! a line the diff does not name contributes nothing, whatever its
//! coverage.
//!
//! The reader walks `diff --git` sections and `@@ -l,c +l,c @@` hunk
//! headers (the counts are optional in git's spelling — `+6` is one
//! line — and a zero count marks a pure deletion with no `+` side);
//! the changed set carries the `+` side: the lines as they stand
//! after the change, which is what the coverage profile maps onto.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hbr_exec::{ToolDriver, ToolRequest};

use crate::coverage::{CoverageExport, line_counts};
use crate::error::{TestError, TestResult};

/// The changed-line set: one sorted line set per changed file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedSet {
    files: BTreeMap<String, BTreeSet<u32>>,
}

impl ChangedSet {
    /// Whether the diff changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.values().all(BTreeSet::is_empty)
    }

    /// The changed files, sorted.
    #[must_use]
    pub fn changed_files(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    /// One file's changed lines (`None` when the diff does not touch
    /// the file).
    #[must_use]
    pub fn changed_lines(&self, file: &str) -> Option<&BTreeSet<u32>> {
        self.files.get(file)
    }
}

/// Parses a unified diff (the `git diff -U0 --no-color` shape) into
/// the changed-line set: the `+` side hunk ranges, one entry per
/// touched file.
///
/// # Errors
///
/// [`TestError::DiffUnreadable`] when a hunk header appears outside a
/// file section, a hunk range is malformed or non-numeric, or a
/// content line appears outside any section.
pub fn parse_unified_diff(diff: &str) -> TestResult<ChangedSet> {
    let mut files: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for raw_line in diff.lines() {
        if let Some(path) = raw_line.strip_prefix("diff --git ") {
            current = Some(file_path_from_header(path)?);
        }
        if raw_line.starts_with("@@ ") {
            let Some(owner) = current.as_ref() else {
                return Err(TestError::DiffUnreadable {
                    detail: format!("a hunk header ({raw_line}) has no diff --git section"),
                });
            };
            let lines = plus_side_lines(raw_line)?;
            files.entry(owner.clone()).or_default().extend(lines);
        }
        // Section-local content and headers (---, +++, index, hunks'
        // +/- lines) carry no further shape the reader needs.
    }
    Ok(ChangedSet { files })
}

/// The file path a `diff --git a/<x> b/<x>` header names (the `b/`
/// side — the lines as they stand after the change).
fn file_path_from_header(header: &str) -> TestResult<String> {
    // The two sides are the header's two remaining words; the b/ side
    // is last (a path may contain spaces — git quotes none of the
    // fixture shapes; the recorded fixture and the git base form stay
    // single-word).
    let words: Vec<&str> = header.split_whitespace().collect();
    let last = words.last().ok_or_else(|| TestError::DiffUnreadable {
        detail: format!("a diff --git header carries no b/ side: {header}"),
    })?;
    last.strip_prefix("b/")
        .map(str::to_owned)
        .ok_or_else(|| TestError::DiffUnreadable {
            detail: format!("the diff --git header's second path does not carry b/: {header}"),
        })
}

/// The `+` side line numbers one `@@ -l,c +l,c @@` hunk header names
/// (1-based, inclusive; a missing count is one line).
fn plus_side_lines(header: &str) -> TestResult<Vec<u32>> {
    // The header's first @@-bounded field carries both ranges (" -l,c
    // +l,c "); the + range is its second word (git omits a count of
    // one: "+6").
    let ranges = header
        .split("@@")
        .nth(1)
        .ok_or_else(|| TestError::DiffUnreadable {
            detail: format!("a hunk header carries no range field: {header}"),
        })?;
    let plus = ranges
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| TestError::DiffUnreadable {
            detail: format!("a hunk header carries no + range: {header}"),
        })?;
    let plus = plus
        .strip_prefix('+')
        .ok_or_else(|| TestError::DiffUnreadable {
            detail: format!("the hunk's second range does not start with +: {header}"),
        })?;
    let mut parts = plus.split(',');
    let start_text = parts.next().ok_or_else(|| TestError::DiffUnreadable {
        detail: format!("the hunk's + range is empty: {header}"),
    })?;
    let start: u32 = start_text.parse().map_err(|_| TestError::DiffUnreadable {
        detail: format!("the hunk's + start is not a number: {header}"),
    })?;
    let count: u32 = match parts.next() {
        Some(text) => text.parse().map_err(|_| TestError::DiffUnreadable {
            detail: format!("the hunk's + count is not a number: {header}"),
        })?,
        None => 1,
    };
    if parts.next().is_some() {
        return Err(TestError::DiffUnreadable {
            detail: format!("the hunk's + range carries extra fields: {header}"),
        });
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let start = start.max(1);
    let end = start
        .checked_add(count - 1)
        .ok_or_else(|| TestError::DiffUnreadable {
            detail: format!("the hunk's + range overflows: {header}"),
        })?;
    Ok((start..=end).collect())
}

/// The git diff argv for one base: the documented `-U0 --no-color`
/// form (no context lines — the changed lines only — and no terminal
/// color in the parsed bytes).
#[must_use]
pub fn git_diff_argv(base: &str) -> Vec<String> {
    vec![
        "git".to_owned(),
        "diff".to_owned(),
        "-U0".to_owned(),
        "--no-color".to_owned(),
        base.to_owned(),
    ]
}

/// Reads the changed-line set from the real git seam: runs the
/// crate's `git_diff_argv` form through the driver in the repository
/// root and parses the bytes.
///
/// # Errors
///
/// [`TestError::ExecutionUnavailable`] when git cannot spawn;
/// [`TestError::ExecutionFailed`] when git exits non-zero (an unknown
/// base ref, for example);
/// [`TestError::DiffUnreadable`] when the diff does not parse.
pub fn changed_lines_from_git<D: ToolDriver>(
    driver: &D,
    repo_root: &Path,
    base: &str,
) -> TestResult<ChangedSet> {
    let argv = git_diff_argv(base);
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let request = ToolRequest::new(&refs, repo_root.to_path_buf(), "coverage-diff-base");
    let response = driver.run(&request).map_err(|diagnostic| {
        let detail = format!("{}: {}", diagnostic.code(), diagnostic.message());
        if diagnostic.code().raw() == 1006 || diagnostic.code().raw() == 1007 {
            TestError::ExecutionUnavailable { detail }
        } else {
            TestError::ExecutionFailed { detail }
        }
    })?;
    if response.exit != 0 {
        return Err(TestError::DiffUnreadable {
            detail: format!(
                "git diff exited {} against base {base}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    parse_unified_diff(&String::from_utf8_lossy(&response.stdout))
}

/// One file's diff coverage: the changed lines and how many the
/// profile covered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffFileCoverage {
    /// The file (the mapped filename the export carries).
    pub file: String,
    /// The changed lines the diff names for the file.
    pub changed_lines: usize,
    /// The changed lines the profile executed at least once.
    pub covered_changed_lines: usize,
}

/// The diff-coverage report: only the changed lines count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffCoverageReport {
    /// One entry per file both the diff and the export cover, in the
    /// export's file order.
    pub files: Vec<DiffFileCoverage>,
    /// The total changed lines over the report's files.
    pub changed_lines: usize,
    /// The total covered changed lines over the report's files.
    pub covered_changed_lines: usize,
}

impl DiffCoverageReport {
    /// The changed-line coverage in percent (floor of the per-mille
    /// computation).
    #[must_use]
    pub fn changed_line_percent(&self) -> u32 {
        if self.changed_lines == 0 {
            return 0;
        }
        let per_mille =
            (self.covered_changed_lines as u64).saturating_mul(1000) / self.changed_lines as u64;
        u32::try_from(per_mille / 10).unwrap_or(u32::MAX)
    }
}

/// Narrows the coverage to the changed lines: a file the diff does
/// not touch contributes nothing; a changed file reports only the
/// lines the diff names (the covered-changed count derives from the
/// export's segment table through [`line_counts`]).
#[must_use]
pub fn diff_coverage(export: &CoverageExport, changed: &ChangedSet) -> DiffCoverageReport {
    let mut files = Vec::new();
    let mut total_changed = 0usize;
    let mut total_covered = 0usize;
    for file in &export.files {
        let Some(lines) = changed.changed_lines(&file.filename) else {
            continue;
        };
        let counts: BTreeMap<u32, u64> = line_counts(file).into_iter().collect();
        let mut covered = 0usize;
        for line in lines {
            if counts.get(line).copied().unwrap_or(0) > 0 {
                covered += 1;
            }
        }
        total_changed += lines.len();
        total_covered += covered;
        files.push(DiffFileCoverage {
            file: file.filename.clone(),
            changed_lines: lines.len(),
            covered_changed_lines: covered,
        });
    }
    DiffCoverageReport {
        files,
        changed_lines: total_changed,
        covered_changed_lines: total_covered,
    }
}

/// Renders the report as deterministic compact JSON (the crate's
/// diff-coverage schema `hbr-test.diff-coverage-v1`; no wall-clock,
/// sorted keys).
#[must_use]
pub fn render_diff_coverage(report: &DiffCoverageReport) -> String {
    let files: Vec<serde_json::Value> = report
        .files
        .iter()
        .map(|file| {
            serde_json::json!({
                "file": file.file,
                "changed_lines": file.changed_lines,
                "covered_changed_lines": file.covered_changed_lines,
            })
        })
        .collect();
    let rendered = serde_json::json!({
        "type": "hbr-test.diff-coverage-v1",
        "files": files,
        "changed_lines": report.changed_lines,
        "covered_changed_lines": report.covered_changed_lines,
        "changed_line_percent": report.changed_line_percent(),
    });
    serde_json::to_string(&rendered).unwrap_or_else(|_| "{}".to_owned())
}
