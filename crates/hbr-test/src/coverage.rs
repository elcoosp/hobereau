//! The coverage lane (HM-93 A1 + the scope's thresholds): the run
//! configures `LLVM_PROFILE_FILE` for the delegation, the profile
//! merges through `llvm-profdata` and exports through `llvm-cov` (both
//! argv plans spawn through the sanctioned [`hbr_exec::ToolDriver`]
//! seam), the export's JSON shape parses into [`CoverageExport`], the
//! coverage prefix maps map the export's recorded paths onto repo
//! tokens, the thresholds gate the summary, and the lcov / Cobertura /
//! HTML / mapped-JSON renders emit deterministic text.
//!
//! The JSON export shape is llvm-cov's documented export
//! (`llvm.coverage.json.export`, version 3.1.0): `data[0].files[]`
//! carry `filename`, `segments` (`[line, col, count, hasCount,
//! isRegionEntry, isGapRegion]`) and `summary`; `data[0].functions[]`
//! and `data[0].totals` complete the export. The reader ignores the
//! `functions` section (the mangled names carry the per-compile
//! disambiguator, not a coverage fact) and reads the summaries as the
//! coverage facts llvm itself recorded.
//!
//! Percents are per-mille integers (`u32`, floor of `covered * 1000 /
//! total`): deterministic on every host, no float rounding in any
//! threshold compare (§C.3).
//!
//! The lcov tracefile's `DA` lines derive from the segments — the
//! documented derivation: a counted segment (`hasCount` true) applies
//! its count from its own line through the line before the next
//! segment's line, and a line's count is the maximum count among the
//! counted segments that reach it; the tracefile's `LF`/`LH` and the
//! `FNF`/`FN?` ride that table and the export's own function summary
//! respectively, so the tracefile is self-consistent.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_exec::{ToolDriver, ToolRequest};

use crate::error::{TestError, TestResult};

/// The environment pair a coverage-configured run carries: the
/// hermetic `LLVM_PROFILE_FILE` path under the profile directory (one
/// file per run lane; the runner's children inherit it).
#[must_use]
pub fn coverage_profile_env(profile_dir: &Path) -> (String, String) {
    (
        "LLVM_PROFILE_FILE".to_owned(),
        profile_dir.join("default.profraw").display().to_string(),
    )
}

/// The run environment a coverage-configured lane carries: the §6-scrubbed
/// base environment plus the `LLVM_PROFILE_FILE` pair (the raw profile
/// lands under the hermetic profile dir; the delegation's children
/// inherit it — this is the handling the run lane composes).
#[must_use]
pub fn coverage_run_env(
    mut base: std::collections::BTreeMap<String, String>,
    profile_dir: &Path,
) -> std::collections::BTreeMap<String, String> {
    let (name, value) = coverage_profile_env(profile_dir);
    base.insert(name, value);
    base
}

/// The `llvm-profdata` merge argv: the documented `-sparse` form over
/// the run's profraw inputs.
#[must_use]
pub fn profdata_merge_argv(tool: &Path, inputs: &[PathBuf], output: &Path) -> Vec<String> {
    let mut argv = vec![
        tool.display().to_string(),
        "merge".to_owned(),
        "-sparse".to_owned(),
    ];
    argv.extend(inputs.iter().map(|input| input.display().to_string()));
    argv.push("-output".to_owned());
    argv.push(output.display().to_string());
    argv
}

/// The `llvm-cov` export argv: the documented export form over the
/// coverage-built binary and the merged profile.
#[must_use]
pub fn llvm_cov_export_argv(tool: &Path, object: &Path, profdata: &Path) -> Vec<String> {
    vec![
        tool.display().to_string(),
        "export".to_owned(),
        object.display().to_string(),
        format!("-instr-profile={}", profdata.display()),
    ]
}

/// One coverage prefix map (`from` → `to`): the recorded export's
/// paths (work directories, SDK and toolchain roots) map onto repo
/// tokens; the longest matching prefix wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoveragePrefixMap {
    /// The recorded path prefix the map rewrites.
    pub from: String,
    /// The repo token the prefix becomes.
    pub to: String,
}

impl CoveragePrefixMap {
    /// Builds one map.
    #[must_use]
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
        }
    }

    /// Maps one filename: the longest matching prefix wins; an
    /// unmatched filename passes through unchanged (never guessed).
    #[must_use]
    pub fn map(&self, filename: &str) -> String {
        if let Some(rest) = filename.strip_prefix(&self.from) {
            return format!("{}{}", self.to, rest);
        }
        filename.to_owned()
    }
}

/// Maps the longest matching prefix among `maps` onto one filename.
fn map_with(maps: &[CoveragePrefixMap], filename: &str) -> String {
    let mut best: Option<&CoveragePrefixMap> = None;
    for map in maps {
        if filename.starts_with(&map.from) {
            best = match best {
                Some(current) if current.from.len() >= map.from.len() => Some(current),
                _ => Some(map),
            };
        }
    }
    match best {
        Some(map) => map.map(filename),
        None => filename.to_owned(),
    }
}

/// One coverage mapping segment (`[line, col, count, hasCount,
/// isRegionEntry, isGapRegion]` in the export's JSON order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CovSegment {
    /// The 1-based line the segment starts at.
    pub line: u32,
    /// The 1-based column the segment starts at.
    pub col: u32,
    /// The region's execution count (meaningful when `has_count`).
    pub count: u64,
    /// Whether the segment carries a real count (a counted region
    /// entry or exit); a `false` segment closes a region and its
    /// `count` field is not meaningful.
    pub has_count: bool,
    /// Whether the segment starts a region.
    pub is_region_entry: bool,
    /// Whether the segment is a gap region (gap between branches).
    pub is_gap_region: bool,
}

/// One file's coverage summary as the export recorded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoverageSummary {
    /// Lines with a mapping (the export's `lines.count`).
    pub lines_total: u64,
    /// Lines executed at least once (`lines.covered`).
    pub lines_covered: u64,
    /// Functions with a mapping (`functions.count`).
    pub functions_total: u64,
    /// Functions executed at least once (`functions.covered`).
    pub functions_covered: u64,
    /// Regions with a mapping (`regions.count`).
    pub regions_total: u64,
    /// Regions executed at least once (`regions.covered`).
    pub regions_covered: u64,
}

impl CoverageSummary {
    /// The line coverage in per-mille (`covered * 1000 / total`,
    /// floor; `0` when nothing maps).
    #[must_use]
    pub fn line_per_mille(&self) -> u32 {
        per_mille(self.lines_covered, self.lines_total)
    }

    /// The function coverage in per-mille (floor).
    #[must_use]
    pub fn function_per_mille(&self) -> u32 {
        per_mille(self.functions_covered, self.functions_total)
    }
}

/// The per-mille floor of a covered/total pair (`0` when nothing
/// maps — an empty summary is not a claim).
fn per_mille(covered: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    u32::try_from((covered.saturating_mul(1000)) / total).unwrap_or(u32::MAX)
}

/// One file's coverage: the recorded filename (the prefix maps
/// rewrite it), the mapping segments and the export's own summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCoverage {
    /// The filename as the export recorded it (after mapping: the
    /// repo token).
    pub filename: String,
    /// The mapping segments in the export's order.
    pub segments: Vec<CovSegment>,
    /// The export's own summary for the file.
    pub summary: CoverageSummary,
}

/// One parsed llvm-cov JSON export: the files, the export's version
/// string and its own totals (absent when the export carries none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverageExport {
    /// The parsed files, in the export's order.
    pub files: Vec<FileCoverage>,
    /// The export's `data[0].totals` (the whole-run summary).
    pub totals: Option<CoverageSummary>,
    /// The export's own `version` string (carried through the mapped
    /// render so the provenance of the numbers stays visible).
    pub version: String,
}

/// Parses one llvm-cov JSON export (`llvm.coverage.json.export`,
/// version 3.1.0's shape) into the typed model.
///
/// # Errors
///
/// [`TestError::CoverageExportUnreadable`] when the bytes are not
/// JSON, the `data[0].files` section is missing or a file entry lacks
/// its `filename`, `segments` or `summary` shape.
pub fn parse_llvm_cov_export(json: &str) -> TestResult<CoverageExport> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| TestError::CoverageExportUnreadable {
            detail: format!("not JSON: {error}"),
        })?;
    let data = value
        .get("data")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: "no data array".to_owned(),
        })?;
    let first = data
        .first()
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: "empty data array".to_owned(),
        })?;
    let files_value = first
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: "no files section in data[0]".to_owned(),
        })?;
    let mut files = Vec::with_capacity(files_value.len());
    for entry in files_value {
        files.push(parse_file(entry)?);
    }
    let totals = first.get("totals").and_then(parse_summary);
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Ok(CoverageExport {
        files,
        totals,
        version,
    })
}

/// Parses one file entry (filename, segments, summary).
fn parse_file(entry: &serde_json::Value) -> TestResult<FileCoverage> {
    let filename = entry
        .get("filename")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: "a file entry carries no filename".to_owned(),
        })?
        .to_owned();
    let segments_value = entry
        .get("segments")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: format!("file {filename} carries no segments"),
        })?;
    let mut segments = Vec::with_capacity(segments_value.len());
    for segment in segments_value {
        let fields = segment
            .as_array()
            .ok_or_else(|| TestError::CoverageExportUnreadable {
                detail: format!("file {filename} carries a non-array segment"),
            })?;
        if fields.len() != 6 {
            return Err(TestError::CoverageExportUnreadable {
                detail: format!(
                    "file {filename} carries a segment with {} fields (the export shape is six)",
                    fields.len()
                ),
            });
        }
        let line = u32_field(&fields[0], &filename, "line")?;
        let col = u32_field(&fields[1], &filename, "col")?;
        let count = u64_field(&fields[2], &filename, "count")?;
        let has_count = bool_field(&fields[3], &filename, "hasCount")?;
        let is_region_entry = bool_field(&fields[4], &filename, "isRegionEntry")?;
        let is_gap_region = bool_field(&fields[5], &filename, "isGapRegion")?;
        segments.push(CovSegment {
            line,
            col,
            count,
            has_count,
            is_region_entry,
            is_gap_region,
        });
    }
    let summary_value =
        entry
            .get("summary")
            .ok_or_else(|| TestError::CoverageExportUnreadable {
                detail: format!("file {filename} carries no summary"),
            })?;
    let summary =
        parse_summary(summary_value).ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: format!("file {filename} carries an unreadable summary"),
        })?;
    Ok(FileCoverage {
        filename,
        segments,
        summary,
    })
}

/// Parses one summary object (the `lines`/`functions`/`regions`
/// covered-count pairs); `None` outside the documented shape.
fn parse_summary(value: &serde_json::Value) -> Option<CoverageSummary> {
    let summary = value.as_object()?;
    let lines = summary.get("lines")?.as_object()?;
    let functions = summary.get("functions")?.as_object()?;
    let regions = summary.get("regions")?.as_object()?;
    Some(CoverageSummary {
        lines_total: lines.get("count")?.as_u64()?,
        lines_covered: lines.get("covered")?.as_u64()?,
        functions_total: functions.get("count")?.as_u64()?,
        functions_covered: functions.get("covered")?.as_u64()?,
        regions_total: regions.get("count")?.as_u64()?,
        regions_covered: regions.get("covered")?.as_u64()?,
    })
}

fn u32_field(value: &serde_json::Value, file: &str, name: &str) -> TestResult<u32> {
    value
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: format!("file {file} carries a {name} outside u32"),
        })
}

fn u64_field(value: &serde_json::Value, file: &str, name: &str) -> TestResult<u64> {
    value
        .as_u64()
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: format!("file {file} carries a non-integer {name}"),
        })
}

fn bool_field(value: &serde_json::Value, file: &str, name: &str) -> TestResult<bool> {
    value
        .as_bool()
        .ok_or_else(|| TestError::CoverageExportUnreadable {
            detail: format!("file {file} carries a non-boolean {name}"),
        })
}

/// Maps every file's filename onto the repo tokens through the prefix
/// maps (longest matching prefix wins; unmatched filenames pass
/// through unchanged).
#[must_use]
pub fn map_repo_tokens(export: &CoverageExport, maps: &[CoveragePrefixMap]) -> CoverageExport {
    let mut mapped = export.clone();
    for file in &mut mapped.files {
        file.filename = map_with(maps, &file.filename);
    }
    mapped
}

/// The per-line execution counts of one file, derived from the
/// segments: a counted segment applies its count from its own line
/// through the line before the next segment's line, and a line's
/// count is the maximum count among the counted segments that reach
/// it. Lines outside every counted segment never appear.
#[must_use]
pub fn line_counts(file: &FileCoverage) -> Vec<(u32, u64)> {
    let mut counts: Vec<(u32, u64)> = Vec::new();
    let push = |line: u32, count: u64, counts: &mut Vec<(u32, u64)>| match counts.last_mut() {
        Some((last_line, last_count)) if *last_line == line => {
            if count > *last_count {
                *last_count = count;
            }
        }
        _ => counts.push((line, count)),
    };
    for (index, segment) in file.segments.iter().enumerate() {
        if !segment.has_count {
            continue;
        }
        let span_end = match file.segments.get(index + 1) {
            Some(next) if next.line > segment.line => next.line - 1,
            _ => segment.line,
        };
        for line in segment.line..=span_end {
            push(line, segment.count, &mut counts);
        }
    }
    counts
}

/// The threshold policy: the percents (0-100) the caller gates on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThresholdPolicy {
    /// The minimum line-coverage percent.
    pub min_line_percent: u32,
    /// The minimum function-coverage percent.
    pub min_function_percent: u32,
}

/// One threshold evaluation: the observed per-mille values and the
/// floor verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThresholdVerdict {
    /// The observed line coverage in per-mille.
    pub line_per_mille: u32,
    /// The observed function coverage in per-mille.
    pub function_per_mille: u32,
    /// Whether every policy floor is met.
    pub met: bool,
}

/// Evaluates the export's totals against the policy. An export
/// without totals evaluates as fully unmet (no numbers is not a pass).
///
/// # Errors
///
/// [`TestError::CoverageThresholdUnmet`] when a floor is not met (the
/// detail names the observed and required values).
pub fn evaluate_thresholds(
    export: &CoverageExport,
    policy: &ThresholdPolicy,
) -> TestResult<ThresholdVerdict> {
    let (line_per_mille, function_per_mille) = match &export.totals {
        Some(totals) => (totals.line_per_mille(), totals.function_per_mille()),
        None => (0, 0),
    };
    let line_floor = policy.min_line_percent.saturating_mul(10);
    let function_floor = policy.min_function_percent.saturating_mul(10);
    let met = line_per_mille >= line_floor && function_per_mille >= function_floor;
    let verdict = ThresholdVerdict {
        line_per_mille,
        function_per_mille,
        met,
    };
    if !met {
        return Err(TestError::CoverageThresholdUnmet {
            detail: format!(
                "lines {line_per_mille}/1000 per-mille (policy floor {}%), functions \
                 {function_per_mille}/1000 per-mille (policy floor {}%)",
                policy.min_line_percent, policy.min_function_percent
            ),
        });
    }
    Ok(verdict)
}

/// Enforces an already-computed verdict (the caller that separated
/// evaluation from the refusal reuses this).
///
/// # Errors
///
/// [`TestError::CoverageThresholdUnmet`] when the verdict is unmet.
pub fn enforce_thresholds(verdict: &ThresholdVerdict) -> TestResult<()> {
    if verdict.met {
        return Ok(());
    }
    Err(TestError::CoverageThresholdUnmet {
        detail: format!(
            "lines {}/1000 per-mille, functions {}/1000 per-mille below the policy floors",
            verdict.line_per_mille, verdict.function_per_mille
        ),
    })
}

/// Renders the mapped export as the crate's mapped-JSON schema
/// (`hbr-test.coverage.mapped-v1`): the files carry the mapped
/// filenames, their segments and their summaries; the export's own
/// version string rides along as `llvm_export_version`. Deterministic
/// (`serde_json`'s object keys are sorted; no wall-clock field).
///
/// # Errors
///
/// [`TestError::CoverageExportUnreadable`] when the model cannot
/// serialize (never in practice — the schema is total).
pub fn render_mapped_json(export: &CoverageExport) -> TestResult<String> {
    let mut files = Vec::with_capacity(export.files.len());
    for file in &export.files {
        let segments: Vec<serde_json::Value> = file
            .segments
            .iter()
            .map(|segment| {
                serde_json::json!([
                    segment.line,
                    segment.col,
                    segment.count,
                    segment.has_count,
                    segment.is_region_entry,
                    segment.is_gap_region
                ])
            })
            .collect();
        files.push(serde_json::json!({
            "filename": file.filename,
            "segments": segments,
            "summary": summary_json(&file.summary),
        }));
    }
    let mut root = serde_json::json!({
        "type": "hbr-test.coverage.mapped-v1",
        "llvm_export_version": export.version,
        "files": files,
    });
    if let Some(totals) = &export.totals {
        root["totals"] = summary_json(totals);
    }
    serde_json::to_string(&root).map_err(|error| TestError::CoverageExportUnreadable {
        detail: format!("the mapped render does not serialize: {error}"),
    })
}

fn summary_json(summary: &CoverageSummary) -> serde_json::Value {
    serde_json::json!({
        "lines": {"count": summary.lines_total, "covered": summary.lines_covered},
        "functions": {"count": summary.functions_total, "covered": summary.functions_covered},
        "regions": {"count": summary.regions_total, "covered": summary.regions_covered},
        "line_per_mille": summary.line_per_mille(),
        "function_per_mille": summary.function_per_mille(),
    })
}

/// Renders the mapped export as an lcov tracefile: `SF`/`DA`/`LF`/
/// `LH`/`FNF`/`FNH` per file (the `DA` table derives from the
/// segments; `LF`/`LH` and `FNF`/`FNH` stay self-consistent with it),
/// `end_of_record` after each file.
#[must_use]
pub fn render_lcov(export: &CoverageExport) -> String {
    let mut out = String::new();
    for file in &export.files {
        let _ = writeln!(out, "SF:{}", file.filename);
        let counts = line_counts(file);
        let total = counts.len() as u64;
        let covered = counts.iter().filter(|(_, count)| *count > 0).count() as u64;
        for (line, count) in &counts {
            let _ = writeln!(out, "DA:{line},{count}");
        }
        let _ = writeln!(out, "LF:{total}");
        let _ = writeln!(out, "LH:{covered}");
        let _ = writeln!(out, "FNF:{}", file.summary.functions_total);
        let _ = writeln!(out, "FNH:{}", file.summary.functions_covered);
        out.push_str("end_of_record\n");
    }
    out
}

/// Renders the mapped export as Cobertura 1.9 XML: the coverage
/// element's rates carry six fixed decimals (from the per-mille
/// values; `timestamp` is `0` — nothing wall-clock enters a rendered
/// artifact, §C.3), one class per file with its line entries.
#[must_use]
pub fn render_cobertura(export: &CoverageExport) -> String {
    let (lines_valid, lines_covered) = match &export.totals {
        Some(totals) => (totals.lines_total, totals.lines_covered),
        None => (0, 0),
    };
    let line_rate = rate_6(lines_covered, lines_valid);
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<coverage line-rate=\"{line_rate}\" branch-rate=\"0.000000\" \
         lines-covered=\"{lines_covered}\" lines-valid=\"{lines_valid}\" \
         complexity=\"0\" version=\"1.9\" timestamp=\"0\">"
    );
    out.push_str("  <sources />\n");
    out.push_str("  <packages>\n");
    out.push_str("    <package name=\"\">\n");
    out.push_str("      <classes>\n");
    for file in &export.files {
        let counts = line_counts(file);
        let total = counts.len() as u64;
        let covered = counts.iter().filter(|(_, count)| *count > 0).count() as u64;
        let _ = writeln!(
            out,
            "        <class name=\"{}\" filename=\"{}\" line-rate=\"{}\" branch-rate=\"0.000000\">",
            file.filename,
            file.filename,
            rate_6(covered, total)
        );
        out.push_str("          <lines>\n");
        for (line, count) in &counts {
            let _ = writeln!(
                out,
                "            <line number=\"{line}\" hits=\"{count}\" branch=\"false\" />"
            );
        }
        out.push_str("          </lines>\n");
        out.push_str("        </class>\n");
    }
    out.push_str("      </classes>\n");
    out.push_str("    </package>\n");
    out.push_str("  </packages>\n");
    out.push_str("</coverage>\n");
    out
}

/// The six-decimal fixed rate of a covered/total pair (`0.000000`
/// when nothing maps).
fn rate_6(covered: u64, total: u64) -> String {
    if total == 0 {
        return "0.000000".to_owned();
    }
    let micro = (covered.saturating_mul(1_000_000)) / total;
    format!("{}.{:06}", micro / 1_000_000, micro % 1_000_000)
}

/// Renders the mapped export as a deterministic HTML summary: one
/// table row per file (the mapped filename, the line and function
/// per-mille) and a `TOTAL` row over the export's own totals.
#[must_use]
pub fn render_html_summary(export: &CoverageExport) -> String {
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n<html>\n<head><meta charset=\"utf-8\">\n");
    out.push_str("<title>coverage summary</title>\n</head>\n<body>\n");
    out.push_str("<h1>coverage summary</h1>\n");
    out.push_str("<table>\n<tr><th>file</th><th>lines</th><th>functions</th></tr>\n");
    for file in &export.files {
        let _ = writeln!(
            out,
            "<tr><td>{}</td><td>{}/1000</td><td>{}/1000</td></tr>",
            file.filename,
            file.summary.line_per_mille(),
            file.summary.function_per_mille()
        );
    }
    let (line_per_mille, function_per_mille) = match &export.totals {
        Some(totals) => (totals.line_per_mille(), totals.function_per_mille()),
        None => (0, 0),
    };
    let _ = writeln!(
        out,
        "<tr><th>TOTAL</th><th>{line_per_mille}/1000</th><th>{function_per_mille}/1000</th></tr>"
    );
    out.push_str("</table>\n</body>\n</html>\n");
    out
}

/// Runs the real coverage lane through the driver: merges the run's
/// profraw inputs with `llvm-profdata` (the crate's own argv plan) and
/// exports the JSON with `llvm-cov`, then parses the export. The
/// driver's spawn refusal maps to the typed host refusal (the tools
/// live with the toolchain).
///
/// # Errors
///
/// [`TestError::ExecutionUnavailable`] when the tools cannot spawn;
/// [`TestError::ExecutionFailed`] when a tool exits non-zero;
/// [`TestError::CoverageExportUnreadable`] when the export does not
/// parse.
pub fn export_coverage<D: ToolDriver>(
    driver: &D,
    profdata_tool: &Path,
    cov_tool: &Path,
    object: &Path,
    profraws: &[PathBuf],
    profdata: &Path,
    work: &Path,
) -> TestResult<CoverageExport> {
    let merge = profdata_merge_argv(profdata_tool, profraws, profdata);
    run_tool(driver, &merge, work)?;
    let export = llvm_cov_export_argv(cov_tool, object, profdata);
    let response = run_tool(driver, &export, work)?;
    parse_llvm_cov_export(&String::from_utf8_lossy(&response.stdout))
}

/// Spawns one tool argv through the sanctioned seam, mapping the
/// driver's diagnostics onto the typed host refusals.
fn run_tool<D: ToolDriver>(
    driver: &D,
    argv: &[String],
    work: &Path,
) -> TestResult<hbr_exec::ToolResponse> {
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let request = ToolRequest::new(&refs, work.to_path_buf(), "coverage-lane");
    driver.run(&request).map_err(|diagnostic| {
        let detail = format!("{}: {}", diagnostic.code(), diagnostic.message());
        if diagnostic.code().raw() == 1006 || diagnostic.code().raw() == 1007 {
            TestError::ExecutionUnavailable { detail }
        } else {
            TestError::ExecutionFailed { detail }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_run_env_carries_the_hermetic_profile_pair() {
        let mut base = std::collections::BTreeMap::new();
        base.insert("PATH".to_owned(), "/usr/bin:/bin".to_owned());
        let env = coverage_run_env(base, Path::new("/tmp/plan/profiles"));
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin:/bin"));
        assert_eq!(
            env.get("LLVM_PROFILE_FILE").map(String::as_str),
            Some("/tmp/plan/profiles/default.profraw"),
            "the profile pair rides the scrubbed base (the handling the run lane composes)"
        );
    }

    #[test]
    fn profile_env_pair_is_hermetic_per_dir() {
        let (name, value) = coverage_profile_env(Path::new("/tmp/plan/profiles"));
        assert_eq!(name, "LLVM_PROFILE_FILE");
        assert_eq!(value, "/tmp/plan/profiles/default.profraw");
    }
}
