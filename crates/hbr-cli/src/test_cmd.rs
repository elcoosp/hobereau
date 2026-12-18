//! The `hobereau test` surface (HM-107 A3): the seam the editor
//! integrations consume. Two modes over the same real lowering:
//!
//! - `test --list --json` emits `hobereau-test-list-v1`: the project's
//!   `TestBundle` targets (the real lowering `list` rides), each with the
//!   cases its recorded swift-testing event stream collected — read
//!   through the real [`hbr_test::swift_testing`] parser (the
//!   version-gated reader, the `kind: "test"` discovery-via-list
//!   records). A target without a recorded stream reports
//!   `discovery: "absent"` with an empty case list and the typed
//!   guidance in `notes` — the command never invents cases.
//! - `hobereau test` (run mode) spawns the real `swift test` runner
//!   through the sanctioned `ToolDriver` seam with the documented
//!   `--event-stream-output-path` (the runner records its JSON Lines
//!   stream there, `.hobereau/test-streams/<target>.jsonl`), folds the
//!   stream through the real events model and journals every event (the
//!   durable stream the extension's fallback reads). The final object
//!   (`hobereau-test-run-v1`) carries the report counts and the events;
//!   `ok` maps to the exit code via the CLI's `verdict_exit` mapping.
//!
//! The xctest lanes (`hbr-test`'s `TestLane::MacosXctest`/
//! `SimulatorXcodebuild` delegation) stay in the plan-owned crate on the
//! macOS hardware — a runner response without its stream refuses typed
//! (`HBR-0918`), a spawn that cannot start the toolchain refuses typed
//! (`HBR-0919`), an unreadable stream refuses typed (`HBR-0917`).

use std::path::{Path, PathBuf};

use hbr_events::{BuildId, Event, EventSink, Journal};
use hbr_exec::ToolRequest;
use hbr_model::{Product, Target};
use hbr_test::swift_testing::{self, DiscoveredTest};

use crate::error::{CliError, CliResult};
use crate::pipeline::Pipeline;
use crate::project::{LoadedProject, effective_env, load_project};
use crate::query::Selection;

/// The directory under the checkout root the recorded runner streams
/// live in (the run mode writes it, the list reads it).
const STREAM_DIR: &str = ".hobereau/test-streams";

/// The stream file of one target: `<root>/.hobereau/test-streams/<name>.jsonl`.
fn stream_path(root: &Path, target: &str) -> PathBuf {
    root.join(STREAM_DIR).join(format!("{target}.jsonl"))
}

/// The project's `TestBundle` targets, in the lowering's sorted order.
fn test_targets(loaded: &LoadedProject) -> Vec<&Target> {
    loaded
        .targets
        .iter()
        .filter(|target| target.product == Product::TestBundle)
        .collect()
}

/// One case as the list document carries it: the stream's identity
/// fields plus the declaration site the Test Explorer jumps to.
fn case_value(test: &DiscoveredTest) -> serde_json::Value {
    let source = test.source_location.as_ref().map(|source| {
        serde_json::json!({
            "fileID": source.file_id,
            "filePath": source.file_path,
            "line": source.line,
            "column": source.column,
        })
    });
    let mut value = serde_json::json!({
        "id": test.id,
        "name": test.name,
        "kind": test.test_kind,
        "parameterized": test.is_parameterized,
    });
    if let Some(display_name) = &test.display_name {
        value["displayName"] = serde_json::Value::from(display_name.clone());
    }
    if let Some(source) = source {
        value["source"] = source;
    }
    value
}

/// Renders one target's list entry from its recorded stream: the real
/// parser reads the bytes, the discovery-via-list reading collects the
/// `kind: "test"` manifest records.
///
/// # Errors
///
/// [`CliError::PrefetchPlanInvalid`]-shaped failures are not used here; a
/// stream that exists but does not read is [`CliError::Failure`] naming
/// `HBR-0917` (the list refuses rather than guessing).
fn target_entry(
    root: &Path,
    target: &Target,
    notes: &mut Vec<String>,
) -> CliResult<serde_json::Value> {
    let path = stream_path(root, &target.name);
    let Some(text) = std::fs::read_to_string(&path)
        .ok()
        .filter(|text| !text.trim().is_empty())
    else {
        notes.push(format!(
            "no recorded event stream for {} yet — run `hobereau test` once; the real runner \
             records its stream at {STREAM_DIR}/{}.jsonl through the documented \
             --event-stream-output-path, and this list reads the same bytes through the real \
             hbr-test parser",
            target.name, target.name
        ));
        return Ok(serde_json::json!({
            "name": target.name,
            "discovery": "absent",
            "cases": [],
        }));
    };
    let records =
        swift_testing::parse_stream(&text).map_err(|error| CliError::TestStreamUnreadable {
            target: target.name.clone(),
            detail: error.to_string(),
        })?;
    let cases: Vec<serde_json::Value> = swift_testing::discover_tests(&records)
        .iter()
        .map(case_value)
        .collect();
    Ok(serde_json::json!({
        "name": target.name,
        "discovery": "recorded",
        "cases": cases,
    }))
}

/// `hobereau test --list --json` (HM-107 A3): the `hobereau-test-list-v1`
/// document the Test Explorer reads — targets over the real lowering,
/// cases over the real recorded streams, honest absence with typed
/// guidance otherwise.
///
/// # Errors
///
/// The project load errors ride through; a recorded stream that does not
/// read is [`CliError::Failure`] (`HBR-0917`).
pub fn test_list(pipeline: &Pipeline, selection: &Selection) -> CliResult<serde_json::Value> {
    let env = effective_env(&pipeline.env);
    let root = selection.project_root(&pipeline.root)?;
    let loaded = load_project(&root, &env, &pipeline.driver)?;
    let mut notes = Vec::new();
    let mut targets = Vec::new();
    for target in test_targets(&loaded) {
        targets.push(target_entry(&root, target, &mut notes)?);
    }
    if targets.is_empty() {
        notes.push(
            "no TestBundle targets in the selected project: declare a `.testTarget` in the \
             SwiftPM manifest (or a unit-test target the importer lowers to TestBundle)"
                .to_owned(),
        );
    }
    Ok(serde_json::json!({
        "schema": "hobereau-test-list-v1",
        "project": loaded.manifest.project.name,
        "targets": targets,
        "notes": notes,
    }))
}

/// The run summary the final object carries: the counts the event fold
/// reports (`total` = case end events, `failed` = the registered
/// `HBR-1704` diagnostics, `skipped` = the `test_skipped` extensions,
/// `passed` = the rest; `total_time_ms` = the fold's durations).
#[derive(Debug, Default)]
struct RunSummary {
    total: u64,
    passed: u64,
    failed: u64,
    skipped: u64,
    total_time_ms: u64,
}

impl RunSummary {
    /// Folds the mapped events into the counts (the same event stream the
    /// object carries, so report and events can never disagree).
    fn from_events(events: &[Event]) -> Self {
        let mut summary = Self::default();
        for event in events {
            match event {
                Event::ActionEnd { dur_ms, .. } => {
                    summary.total += 1;
                    summary.total_time_ms += *dur_ms;
                }
                Event::Diagnostic { code, .. } if code == hbr_test::run::TEST_CASE_FAILED_CODE => {
                    summary.failed += 1;
                }
                Event::Extension { kind, .. } if kind == hbr_test::run::TEST_SKIPPED_KIND => {
                    summary.skipped += 1;
                }
                _ => {}
            }
        }
        summary.passed = summary.total - summary.failed - summary.skipped;
        summary
    }

    /// The report object.
    fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "total": self.total,
            "passed": self.passed,
            "failed": self.failed,
            "skipped": self.skipped,
            "total_time_ms": self.total_time_ms,
        })
    }
}

/// The spawn the run mode issues for one target: the real `swift test`
/// runner with the documented event-stream flag, rooted at the checkout.
fn runner_argv(stream: &Path) -> Vec<String> {
    vec![
        "swift".to_owned(),
        "test".to_owned(),
        "--enable-swift-testing".to_owned(),
        "--event-stream-output-path".to_owned(),
        stream.display().to_string(),
    ]
}

/// `hobereau test` (HM-107 A3, the run half): spawns the real runner per
/// `TestBundle` target through the sanctioned seam, folds the recorded
/// streams through the real events model, journals every event and
/// reports `hobereau-test-run-v1` — the report counts and the events the
/// extension maps onto results, `ok: false` when any case failed.
///
/// # Errors
///
/// [`CliError::TestRunnerUnavailable`] (`HBR-0919`) when the toolchain
/// spawn cannot start on this host; [`CliError::TestStreamUnreadable`]
/// (`HBR-0917`) when the stream does not read; the project load errors
/// ride through. A runner response without its stream — the xctest lane
/// runs only on macOS hardware — is the typed `HBR-0918` refusal inside
/// the document's `notes` (`ok: false`, exit 1 via the verdict): the
/// surface answers with its report instead of refusing the object.
pub fn test_run(pipeline: &Pipeline, selection: &Selection) -> CliResult<serde_json::Value> {
    let env = effective_env(&pipeline.env);
    let root = selection.project_root(&pipeline.root)?;
    let loaded = load_project(&root, &env, &pipeline.driver)?;
    let targets = test_targets(&loaded);
    if targets.is_empty() {
        return Err(CliError::Orchestration {
            detail: "no TestBundle targets in the selected project: declare a `.testTarget` \
                     in the SwiftPM manifest"
                .to_owned(),
        });
    }
    let stream_dir = root.join(STREAM_DIR);
    std::fs::create_dir_all(&stream_dir).map_err(|error| CliError::Orchestration {
        detail: format!("the stream directory cannot be created: {error}"),
    })?;
    // The durable stream: the same NDJSON journal form every build ride
    // (the extension's fallback reads it when the process is gone).
    let build_id = BuildId::now();
    let journal =
        Journal::open(&pipeline.cache_dir, &build_id).map_err(|error| CliError::Orchestration {
            detail: format!("the journal cannot be opened: {error}"),
        })?;
    let mut notes = Vec::new();
    let mut events: Vec<Event> = Vec::new();
    let mut lane_refused = false;
    for target in &targets {
        let stream = stream_path(&root, &target.name);
        let argv = runner_argv(&stream);
        let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let request = ToolRequest::new(&argv_refs, root.clone(), "test-execution");
        let response = pipeline.driver.run(&request).map_err(|diagnostic| {
            let detail = format!("{}: {}", diagnostic.code(), diagnostic.message());
            CliError::TestRunnerUnavailable { detail }
        })?;
        if !stream.exists() {
            lane_refused = true;
            notes.push(format!(
                "HBR-{:04}: {} produced no swift-testing stream — the target rides the xctest \
                 lane, which runs only on a macOS host",
                crate::error::codes::TEST_LANE_UNAVAILABLE,
                target.name
            ));
            continue;
        }
        let text =
            std::fs::read_to_string(&stream).map_err(|error| CliError::TestStreamUnreadable {
                target: target.name.clone(),
                detail: error.to_string(),
            })?;
        let records =
            swift_testing::parse_stream(&text).map_err(|error| CliError::TestStreamUnreadable {
                target: target.name.clone(),
                detail: error.to_string(),
            })?;
        let folded = swift_testing::events_from_stream(&records);
        for event in &folded {
            journal.emit(event.clone());
        }
        events.extend(folded);
        if response.exit != 0 {
            notes.push(format!(
                "the runner exited {} for {} — the stream's events up to the failure ride the \
                 report",
                response.exit, target.name
            ));
        }
    }
    journal.close().map_err(|error| CliError::Orchestration {
        detail: format!("the journal cannot be closed: {error}"),
    })?;
    let summary = RunSummary::from_events(&events);
    // The verdict: no failed case and no lane refusal (a macOS-only
    // target on a non-macOS host is a refusal, not a pass).
    let ok = summary.failed == 0 && !lane_refused;
    Ok(serde_json::json!({
        "schema": "hobereau-test-run-v1",
        "project": loaded.manifest.project.name,
        "build_id": build_id.as_str(),
        "ok": ok,
        "report": summary.to_value(),
        "events": events.iter().map(Event::to_map).collect::<Vec<_>>(),
        "notes": notes,
    }))
}
