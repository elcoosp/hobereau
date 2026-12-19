//! `hbr-test` — test orchestration for hobereau (HM-91: hbr-test I —
//! `XCTest` bundles, xctestrun, UI runner).
//!
//! The crate builds and runs `XCTest` suites without xcodebuild building
//! them. The nouns and their seams:
//!
//! - **Test bundle targets** ([`test_target`]): testability, the `XCTest`
//!   search paths, `TEST_HOST` and `BUNDLE_LOADER` — the flags synthesize
//!   through the real `hbr-compile` settings-to-flags catalog (HM-45's
//!   seam) and the bundle link consult rides `hbr-bundle`'s real
//!   loadable-bundle consult (HM-70 A2's `Product::TestBundle` row).
//! - **The `.xctestrun` document** ([`xctestrun`]): the generated
//!   FormatVersion-2 plist carries the keys the xcodebuild.xctestrun(5)
//!   man page documents; the structure pins against recorded
//!   Xcode-produced samples over the deterministic `hbr-resources` plist
//!   engine (HM-72 A2's writer/reader).
//! - **The UI test runner** ([`ui_runner`]): assembled from the
//!   platform's `XCTRunner.app` (the macOS `Contents/` layout), the
//!   test bundle embedded into `Contents/PlugIns/`, the suite re-sealed
//!   through `hbr-sign`'s real ad-hoc sealing seams (HM-13 §4's
//!   `reseal` + HM-82's `deep_reseal`).
//! - **Selection** ([`select`]): `-only-testing`/`-skip-testing` map to
//!   the document's `OnlyTestIdentifiers`/`SkipTestIdentifiers` keys,
//!   with the argv spelling for the delegation lane.
//! - **Execution** ([`run`]): the macOS lane delegates to `xctest`, the
//!   simulator/device lanes to `xcodebuild test-without-building` with
//!   the generated document — every spawn through the sanctioned
//!   `hbr-exec` [`ToolDriver`](hbr_exec::ToolDriver) seam; the parsed
//!   result lines report through the events model
//!   ([`hbr_events::Event`]): pass/fail ride the action events with
//!   their durations, failure locations ride registered diagnostics,
//!   skips ride the journal's extension mechanism.
//! - **Swift Testing** ([`swift_testing`], HM-92): the runner's JSON
//!   event stream parses into the same events model (discovery via the
//!   `kind: "test"` manifest records, case starts/ends as action events,
//!   failing issues as diagnostics, skips/cancellations/attachments as
//!   extensions); deterministic sharding ([`shard`]) buckets test ids by
//!   content hash; `--affected` ([`affected`]) selects the test targets
//!   whose transitive dependency closure crosses a changed file through
//!   the real `hbr-graph` build graph; retry-and-flag-flaky ([`retry`])
//!   preserves every attempt's outcomes.
//! - **Coverage** ([`coverage`], HM-93): the run configures
//!   `LLVM_PROFILE_FILE`, the profile merges and exports through the
//!   real `llvm-profdata`/`llvm-cov` argv plans over the sanctioned
//!   spawn seam, the export's JSON shape parses and the coverage
//!   prefix maps map the recorded paths onto repo tokens; the lcov /
//!   Cobertura / HTML / mapped-JSON renders are deterministic text,
//!   the thresholds gate the export's own summary, and the diff lane
//!   ([`diff_coverage`]) narrows the report to the changed lines a
//!   real `git diff -U0` names.
//! - **Sanitizers** ([`sanitizer`], HM-93): the set refuses the
//!   thread sanitizer beside another sanitizer (the compiler refuses
//!   the runtime pair the same way), the runtime libraries resolve
//!   per SDK through the clang-rt darwin naming and embed into the
//!   runner bundle's `Contents/Frameworks/` (fail-closed, the rpath
//!   changes planned as the `install_name_tool` argv the macOS lane
//!   runs), and the Main Thread Checker's injection rides the
//!   `DYLD_INSERT_LIBRARIES` pair the test environment carries.
//! - **Reports** ([`report`], [`history`], [`xcresult`], HM-94): one
//!   `TestReport` schema (JSON v1) with the `JUnit` XML / human /
//!   GitHub-annotation / Markdown renderers (the workflow-command
//!   escapes follow the runner's documented sequences), the schema
//!   validator that round-trips the counts, the local history JSONL
//!   feeding the timing-based (LPT) shard balancing, and the
//!   version-gated `.xcresult` summary reader — read-only, the FENCE
//!   keeps no writer.

pub mod affected;
pub mod coverage;
pub mod diff_coverage;
pub mod error;
pub mod history;
pub mod report;
pub mod retry;
pub mod run;
pub mod sanitizer;
pub mod select;
pub mod shard;
pub mod swift_testing;
pub mod test_target;
pub mod ui_runner;
pub mod xcresult;
pub mod xctestrun;

pub use affected::{AffectedTarget, select_affected};
pub use coverage::{
    CovSegment, CoverageExport, CoveragePrefixMap, CoverageSummary, FileCoverage, ThresholdPolicy,
    ThresholdVerdict, coverage_profile_env, coverage_run_env, enforce_thresholds,
    evaluate_thresholds, export_coverage, line_counts, llvm_cov_export_argv, map_repo_tokens,
    parse_llvm_cov_export, profdata_merge_argv, render_cobertura, render_html_summary, render_lcov,
    render_mapped_json,
};
pub use diff_coverage::{
    ChangedSet, DiffCoverageReport, changed_lines_from_git, git_diff_argv, parse_unified_diff,
    render_diff_coverage,
};
pub use error::TestError;
pub use history::{
    HistoryRecord, TimingShard, append_history, balance_bound_ms, balance_shards,
    balance_spread_ms, read_history, read_history_str, shard_union,
};
pub use report::{FailureRecord, JunitCounts, TestCaseRecord, TestReport};
pub use retry::{
    AttemptOutcome, CaseVerdict, RetryPolicy, RetryReport, TEST_FLAKY_KIND, Verdict, case_verdicts,
    flaky_events, retry_failure_diagnostic, run_tests_with_retry, time_limit_events,
};
pub use run::{
    NullSink, RunSpec, TEST_CASE_FAILED_CODE, TEST_DOMAIN, TEST_SKIPPED_KIND, TestCaseOutcome,
    TestFailure, TestLane, TestOutcome, TestRunReport, events_for, failure_diagnostic,
    parse_result_lines, run_tests, test_case_key,
};
pub use sanitizer::{
    EmbedEntry, SanitizerEmbedReport, SanitizerSet, embed_sanitizer_runtimes,
    main_thread_checker_env, render_bundle_tree, runtime_component, runtime_rpath_argv,
    sanitizer_runtime_library,
};
pub use select::{Selection, apply_selection, selection_argv};
pub use shard::{ShardPlan, shard_argv};
pub use swift_testing::{
    DiscoveredTest, EventKind, Instant, Issue, SWIFT_TESTING_DOMAIN, SWIFT_TESTING_VERSIONS,
    SourceLocation, StreamMessage, StreamPlayer, StreamRecord, StreamVersion, SwiftTestingEvent,
    TEST_ATTACHMENT_KIND, TEST_CANCELLED_KIND, TEST_RUN_ENDED_KIND, TEST_RUN_STARTED_KIND,
    discover_tests, duration_from_messages, events_from_stream, parse_stream, parse_stream_line,
    swift_test_key,
};
pub use test_target::{
    TEST_BUNDLE_EXTENSION, TestBundleTarget, swift_test_compile_argv, test_bundle_link_consult,
    test_settings, xctest_framework_search_paths,
};
pub use ui_runner::{RunnerAssemblyInput, RunnerAssemblyReport, RunnerLayout, assemble_runner};
pub use xcresult::{
    SUMMARY_MANDATORY_KEYS, XcresultFailure, XcresultSummary, parse_xcresult_summary,
};
pub use xctestrun::{
    FORMAT_VERSION, XctestrunConfiguration, XctestrunDocument, XctestrunTarget, generate_xctestrun,
    read_xctestrun_document,
};
