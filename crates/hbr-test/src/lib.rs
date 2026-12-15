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

pub mod error;
pub mod run;
pub mod select;
pub mod test_target;
pub mod ui_runner;
pub mod xctestrun;

pub use error::TestError;
pub use run::{
    NullSink, RunSpec, TEST_CASE_FAILED_CODE, TEST_DOMAIN, TEST_SKIPPED_KIND, TestCaseOutcome,
    TestFailure, TestLane, TestOutcome, TestRunReport, events_for, failure_diagnostic,
    parse_result_lines, run_tests, test_case_key,
};
pub use select::{Selection, apply_selection, selection_argv};
pub use test_target::{
    TEST_BUNDLE_EXTENSION, TestBundleTarget, swift_test_compile_argv, test_bundle_link_consult,
    test_settings, xctest_framework_search_paths,
};
pub use ui_runner::{RunnerAssemblyInput, RunnerAssemblyReport, RunnerLayout, assemble_runner};
pub use xctestrun::{
    FORMAT_VERSION, XctestrunConfiguration, XctestrunDocument, XctestrunTarget, generate_xctestrun,
    read_xctestrun_document,
};
