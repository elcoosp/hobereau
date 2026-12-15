//! The HM-94 runnable demo (`examples/junit_report.rs`): the recorded
//! xctest output (a real runner capture) parses through the run lane's
//! real line parser, the report builds over it, and every render
//! prints — the report JSON, the `JUnit` XML (validated against the
//! schema with the counts round-trip), the GitHub workflow annotations
//! (the documented escape sequences), and the Markdown step summary.
//! The xcresult summary reader replays the recorded Xcode capture's
//! counts, and the timing sharding balances the recorded history.

use hbr_test::{
    TestReport, TestRunReport, balance_bound_ms, balance_shards, balance_spread_ms,
    parse_result_lines, parse_xcresult_summary, shard_union,
};

/// The recorded xctest result lines (see `fixtures/test/provenance.md`).
const RECORDED_XCTEST_OUTPUT: &str = include_str!("../../../fixtures/test/xctest-output.txt");

/// The recorded xcresulttool summary (see
/// `fixtures/test/xcresulttool-provenance.md`).
const RECORDED_XCRESULT_SUMMARY: &str =
    include_str!("../../../fixtures/test/xcresulttool-summary.json");

/// The recorded history (see the A2 pin's generation note).
const HISTORY: &str = include_str!("../../../fixtures/test/timing-history.jsonl");

fn main() {
    let cases = parse_result_lines(RECORDED_XCTEST_OUTPUT).expect("the recorded lines parse");
    let run = TestRunReport { cases, exit: 0 };
    let report = TestReport::from_run_report("Test - FixtureModule", &run);

    println!(
        "report: {} cases, {} passed, {} failed, {} skipped in {} ms",
        report.total(),
        report.passed(),
        report.failed(),
        report.skipped(),
        report.total_time_ms()
    );

    println!("\n== report JSON (hbr-test.report-v1) ==");
    println!("{}", report.render_json().expect("the report serializes"));

    println!("\n== JUnit (validated against the schema) ==");
    let junit = report.render_junit();
    match TestReport::validate_junit(&junit) {
        Ok(counts) => println!(
            "validated: suites {} tests {} failures {} skipped {} (round-trips the source counts)",
            counts.suites, counts.tests, counts.failures, counts.skipped
        ),
        Err(error) => println!("refused: {error}"),
    }
    println!("{junit}");

    println!("== GitHub workflow annotations ==");
    println!("{}", report.render_annotations());

    println!("== Markdown step summary ==");
    println!("{}", report.render_markdown());

    println!("== xcresult summary (the recorded Xcode capture) ==");
    match parse_xcresult_summary(RECORDED_XCRESULT_SUMMARY) {
        Ok(summary) => println!(
            "result {} — total {} passed {} failed {} skipped {} expectedFailures {} ({} failure entries)",
            summary.result,
            summary.total,
            summary.passed,
            summary.failed,
            summary.skipped,
            summary.expected_failures,
            summary.failures.len()
        ),
        Err(error) => println!("refused: {error}"),
    }

    println!("== timing sharding (the recorded history) ==");
    let records = hbr_test::read_history_str(HISTORY).expect("the recorded history reads");
    match balance_shards(&records, 4) {
        Ok(shards) => {
            for shard in &shards {
                println!(
                    "  shard {}: {} cases, {} ms",
                    shard.index,
                    shard.cases.len(),
                    shard.total_ms
                );
            }
            println!(
                "  spread {} ms, bound {} ms, union full set: {}",
                balance_spread_ms(&shards),
                balance_bound_ms(&records, 4),
                shard_union(&records, &shards)
            );
        }
        Err(error) => println!("refused: {error}"),
    }
}
