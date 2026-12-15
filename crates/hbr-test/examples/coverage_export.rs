//! The HM-93 runnable demo (`examples/coverage_export.rs`): replays
//! the recorded llvm-cov JSON export through the coverage lane — the
//! prefix map maps the recording's work paths onto the repo tokens,
//! the mapped JSON / lcov / Cobertura / HTML renders print, the
//! thresholds gate the export's own summary, and the diff lane
//! narrows the report to the recorded git diff's changed lines. The
//! real `llvm-profdata`/`llvm-cov`/`git` spawn lanes ride the same
//! argv planners through the sanctioned `ToolDriver` seam (the pin
//! suite's corpus-gated tests run them where the tools live).

use hbr_test::diff_coverage::diff_coverage;
use hbr_test::{
    CoveragePrefixMap, ThresholdPolicy, evaluate_thresholds, map_repo_tokens,
    parse_llvm_cov_export, parse_unified_diff, render_cobertura, render_html_summary, render_lcov,
    render_mapped_json,
};

/// The recorded llvm-cov export (see `fixtures/coverage/provenance.md`).
const RECORDED_EXPORT: &str = include_str!("../../../fixtures/coverage/llvm-cov-export.json");

/// The recorded unified diff (see `fixtures/coverage/diff-provenance.md`).
const RECORDED_DIFF: &str = include_str!("../../../fixtures/coverage/changed.diff");

/// The work directory the recording ran in (the prefix map's `from`).
const RECORDED_WORK: &str = "/tmp/hm93-fixture.2CWyyW";

fn main() {
    let export = parse_llvm_cov_export(RECORDED_EXPORT).expect("the recorded export parses");
    println!(
        "parsed export: version {} with {} file(s)",
        export.version,
        export.files.len()
    );

    let mapped = map_repo_tokens(
        &export,
        &[CoveragePrefixMap::new(
            format!("{RECORDED_WORK}/src"),
            "fixtures/coverage",
        )],
    );
    println!("\n== mapped files ==");
    for file in &mapped.files {
        println!(
            "  {} (lines {}/1000, functions {}/1000 per-mille)",
            file.filename,
            file.summary.line_per_mille(),
            file.summary.function_per_mille()
        );
    }

    println!("\n== mapped JSON (hbr-test.coverage.mapped-v1) ==");
    println!(
        "{}",
        render_mapped_json(&mapped).expect("the mapped render serializes")
    );

    println!("\n== lcov tracefile ==");
    print!("{}", render_lcov(&mapped));

    println!("\n== Cobertura ==");
    println!("{}", render_cobertura(&mapped));

    println!("\n== HTML summary ==");
    println!("{}", render_html_summary(&mapped));

    println!("== thresholds ==");
    for (label, policy) in [
        (
            "10% floor",
            ThresholdPolicy {
                min_line_percent: 10,
                min_function_percent: 10,
            },
        ),
        (
            "100% floor",
            ThresholdPolicy {
                min_line_percent: 100,
                min_function_percent: 100,
            },
        ),
    ] {
        match evaluate_thresholds(&mapped, &policy) {
            Ok(verdict) => println!(
                "  {label}: met (lines {}/1000, functions {}/1000)",
                verdict.line_per_mille, verdict.function_per_mille
            ),
            Err(error) => println!("  {label}: {error}"),
        }
    }

    println!("== diff coverage (the recorded git diff -U0) ==");
    let changed = parse_unified_diff(RECORDED_DIFF).expect("the recorded diff parses");
    println!("  changed files: {}", changed.changed_files().join(", "));
    let report = diff_coverage(&mapped, &changed);
    println!("  {}", render_diff_coverage_text(&report));
    if report.changed_lines == 0 {
        println!(
            "  (the diff and the export share no file — the recorded fixtures are independent)"
        );
    }
}

fn render_diff_coverage_text(report: &hbr_test::DiffCoverageReport) -> String {
    format!(
        "changed lines {} / covered {} ({}%)",
        report.changed_lines,
        report.covered_changed_lines,
        report.changed_line_percent()
    )
}
