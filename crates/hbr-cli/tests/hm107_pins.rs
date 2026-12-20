//! HM-107 acceptance pins (`milestones/HM-107.md`), quoted verbatim in the
//! comments above each test (A.12: every pin quoted above its test). The
//! extension's own harness suite (TypeScript, `editors/vscode`) carries the
//! in-editor half of A1/A2/A3; these Rust pins encode the seam half: the
//! CLI documents the extension consumes (`list --json`, `test --list
//! --json`, the event stream) and the contributed surface matching the
//! real, append-only CLI verbs.
//!
//! Plan pins:
//! - A1: "The extension contributes tasks and problem matchers validated
//!   by the VS Code extension test harness (headless)."
//! - A2: "Destination and scheme pickers read list --json and persist
//!   selection to workspace state."
//! - A3: "The Test Explorer lists tests from test --list --json and
//!   reports results from the event stream."
//! - A4: "Zed and Neovim setup files parse in CI."

#![deny(missing_docs)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cli::pipeline::Pipeline;
use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;

/// The editors tree at the workspace root (the row's deliverable
/// directory).
fn editors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../editors")
}

/// The VS Code extension manifest (the contributions A1 pins).
fn package_json() -> serde_json::Value {
    let raw = std::fs::read_to_string(editors().join("vscode/package.json"))
        .expect("editors/vscode/package.json exists");
    serde_json::from_str(&raw).expect("the extension manifest parses as JSON")
}

/// The real CLI verbs the append-only surface exposes (the dispatch's
/// verb list, mirrored here so the pins fail when either side drifts).
fn real_cli_verbs() -> Vec<&'static str> {
    vec![
        "doctor",
        "plan",
        "build",
        "clean",
        "cache",
        "ci",
        "verify",
        "why",
        "graph",
        "diff",
        "explain",
        "resolve",
        "init",
        "import-report",
        "list",
        "show-settings",
        "daemon",
        "test",
        "cas",
        "profile",
        "xcode-env",
        "sdk",
        "tui",
        "bsp",
        "compdb",
    ]
}

/// The standard pipeline over a scratch root: fake tools, shared fake
/// developer dir, per-root cache dir (the HM-30 pattern).
fn pipeline_for(root: &Path, developer_dir: &Path, driver: &Arc<FakeDriver>) -> Pipeline {
    let ld = ld_path(developer_dir).display().to_string();
    let mut env = std::collections::BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            root.join("cache").display().to_string(),
        ),
    ]);
    env.insert("PATH".to_owned(), format!("/usr/bin:/bin:{ld}"));
    Pipeline {
        root: root.to_path_buf(),
        driver: Arc::clone(driver) as Arc<dyn ToolDriver>,
        env,
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: hbr_link::BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    }
}

/// The recorded swift-testing stream (the same bytes HM-92 pins): the
/// `kind: "test"` manifest records every collected test before the run.
const RECORDED: &str = include_str!("../../../fixtures/test/swift-testing-stream.jsonl");

/// A1's seam half: the extension manifest contributes tasks and problem
/// matchers, and every task command names a real, append-only CLI verb.
/// The headless-harness half of the pin rides the TypeScript suite wired
/// in `.github/workflows/editors.yml`.
#[test]
fn a1_extension_tasks_and_matchers_name_the_real_cli_surface() {
    let package = package_json();
    let contributes = package
        .get("contributes")
        .expect("the manifest contributes editor surface");
    let matchers = contributes
        .get("problemMatchers")
        .and_then(serde_json::Value::as_array)
        .expect("the manifest contributes problemMatchers");
    assert!(
        !matchers.is_empty(),
        "at least one problem matcher is contributed"
    );
    for matcher in matchers {
        // VS Code's contribution convention: the matcher's `name` is the
        // bare identifier (tasks reference it with the `$` prefix).
        let name = matcher
            .get("name")
            .and_then(serde_json::Value::as_str)
            .expect("each matcher carries a name");
        assert!(
            name.starts_with("hobereau-"),
            "matcher {name} rides the hobereau- namespace (referenced as ${name})"
        );
        let pattern = matcher
            .get("pattern")
            .and_then(serde_json::Value::as_array)
            .expect("each matcher carries a pattern array");
        assert!(
            pattern.iter().all(|step| step
                .get("regexp")
                .and_then(serde_json::Value::as_str)
                .is_some()),
            "every pattern step carries its regexp"
        );
    }
    let tasks = contributes
        .get("tasks")
        .and_then(serde_json::Value::as_array)
        .expect("the manifest contributes tasks");
    assert!(!tasks.is_empty(), "at least one task is contributed");
    let verbs = real_cli_verbs();
    for task in tasks {
        let command = task
            .get("command")
            .and_then(serde_json::Value::as_str)
            .expect("each task carries a command");
        let verb = command.split_whitespace().next().expect("non-empty argv");
        assert!(
            verbs.contains(&verb),
            "task command {command:?} names the real CLI verb {verb:?}"
        );
    }
    let definitions = contributes
        .get("taskDefinitions")
        .and_then(serde_json::Value::as_array)
        .expect("the manifest contributes taskDefinitions");
    assert!(
        !definitions.is_empty(),
        "the custom task type is registered"
    );
    let commands = contributes
        .get("commands")
        .and_then(serde_json::Value::as_array)
        .expect("the manifest contributes commands");
    assert!(
        commands.iter().any(|command| command
            .get("command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| id.starts_with("hobereau."))),
        "the extension commands ride the hobereau.* namespace"
    );
}

/// A2's seam half: `list --json` emits the `hobereau-list-v1` document the
/// pickers read — stable `schemes` and `configurations` arrays over the
/// real lowering. The picker-side persistence rides the TypeScript suite
/// (the workspace-state memento keys, pinned in `editors/vscode`).
#[test]
fn a2_list_json_emits_the_document_the_pickers_read() {
    let developer_dir = fake_developer_dir("hm107-a2");
    let root = scratch("hm107-a2");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    let selection = hbr_cli::query::Selection::default();
    let document = hbr_cli::query::list(&pipeline, &selection).expect("list reads");
    assert_eq!(
        document.get("schema").and_then(serde_json::Value::as_str),
        Some("hobereau-list-v1"),
        "the pickers read the versioned list schema"
    );
    let schemes = document
        .get("schemes")
        .and_then(serde_json::Value::as_array)
        .expect("schemes is an array");
    assert_eq!(
        schemes.first().and_then(serde_json::Value::as_str),
        Some("HelloApp"),
        "the real lowering names the package scheme"
    );
    let configurations = document
        .get("configurations")
        .and_then(serde_json::Value::as_array)
        .expect("configurations is an array");
    assert!(
        configurations
            .iter()
            .any(|value| value.as_str() == Some("Debug")),
        "the pickers offer the Debug configuration"
    );
}

/// A fixture `SwiftPM` package with a real `.testTarget`: the lowering
/// derives the `TestBundle` product, the noun the test command lists.
fn install_project_with_test_target(root: &Path) {
    install_demo_app(root);
    let package = root.join("Package.swift");
    let manifest = std::fs::read_to_string(&package).expect("the demo manifest reads");
    let with_tests = manifest.replace(
        "    ]\n)",
        "    ,\n        .testTarget(\n            name: \"HelloAppTests\",\n            \
             dependencies: [\"HelloApp\"],\n            path: \"Tests/HelloAppTests\"\n        )\n    \
         ]\n)",
    );
    assert_ne!(
        manifest, with_tests,
        "the demo manifest gains a test target"
    );
    std::fs::write(&package, with_tests).expect("the manifest is written");
    let tests = root.join("Tests/HelloAppTests");
    std::fs::create_dir_all(&tests).expect("the tests dir exists");
    std::fs::write(
        tests.join("HelloAppTests.swift"),
        "import Testing\n@testable import HelloApp\n\n@Test func total() {}\n",
    )
    .expect("the test source is written");
}

/// A3, the list half: `test --list --json` emits `hobereau-test-list-v1`
/// over the real lowering; a target with a recorded event stream lists its
/// collected cases through the real swift-testing parser; a target without
/// one reports `discovery: "absent"` with the typed guidance — never fake
/// cases.
#[test]
fn a3_test_list_json_lists_tests_from_the_recorded_stream() {
    let developer_dir = fake_developer_dir("hm107-a3-list");
    let root = scratch("hm107-a3-list");
    install_project_with_test_target(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    let selection = hbr_cli::query::Selection::default();

    // No stream recorded yet: the honest absent state, with the guidance.
    let document = hbr_cli::test_cmd::test_list(&pipeline, &selection).expect("list reads");
    assert_eq!(
        document.get("schema").and_then(serde_json::Value::as_str),
        Some("hobereau-test-list-v1"),
        "the extension reads the versioned test-list schema"
    );
    let targets = document
        .get("targets")
        .and_then(serde_json::Value::as_array)
        .expect("targets is an array");
    let target = targets
        .iter()
        .find(|value| {
            value.get("name").and_then(serde_json::Value::as_str) == Some("HelloAppTests")
        })
        .expect("the real lowering names the test target");
    assert_eq!(
        target.get("discovery").and_then(serde_json::Value::as_str),
        Some("absent"),
        "a target without a recorded stream reports absent discovery"
    );
    let cases = target
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .expect("cases is an array");
    assert!(cases.is_empty(), "no fake cases stand in for the stream");

    // A real run recorded its stream (the bytes HM-92 pins): the real
    // parser lists the collected cases.
    let streams = root.join(".hobereau/test-streams");
    std::fs::create_dir_all(&streams).expect("the streams dir exists");
    std::fs::write(streams.join("HelloAppTests.jsonl"), RECORDED)
        .expect("the recorded stream is written");
    let document = hbr_cli::test_cmd::test_list(&pipeline, &selection).expect("list reads");
    let targets = document
        .get("targets")
        .and_then(serde_json::Value::as_array)
        .expect("targets is an array");
    let target = targets
        .iter()
        .find(|value| {
            value.get("name").and_then(serde_json::Value::as_str) == Some("HelloAppTests")
        })
        .expect("the test target stays listed");
    assert_eq!(
        target.get("discovery").and_then(serde_json::Value::as_str),
        Some("recorded"),
        "a target with a recorded stream reports recorded discovery"
    );
    let cases = target
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .expect("cases is an array");
    assert_eq!(cases.len(), 4, "the recorded stream collected four tests");
    let first = &cases[0];
    assert_eq!(
        first.get("id").and_then(serde_json::Value::as_str),
        Some("CartTests.CartTotalTests/totalWithTax()/CartTotalTests.swift:12:5"),
        "the case id is the stream's testID the events reference"
    );
    assert_eq!(
        first.get("name").and_then(serde_json::Value::as_str),
        Some("totalWithTax()"),
        "the case name is the stream's function name"
    );
    let source = first.get("source").expect("the case names its declaration");
    assert_eq!(
        source.get("line").and_then(serde_json::Value::as_u64),
        Some(12),
        "the source location rides the stream's sourceLocation"
    );
}

/// A3, the run half: `hobereau test` reports results from the event
/// stream — the recorded stream folds through the real events model, the
/// final object carries the report counts and the events the extension
/// maps onto results, and the events ride the journal (the real sink).
#[test]
fn a3_test_run_reports_results_from_the_event_stream() {
    let developer_dir = fake_developer_dir("hm107-a3-run");
    let root = scratch("hm107-a3-run");
    install_project_with_test_target(&root);
    // The scripted `swift test` invocation: the real runner writes its
    // stream to the --event-stream-output-path the CLI passes; the fake
    // creates the same bytes at that path (relative to the request cwd).
    // The shared compile/link script stays unused here — the test spawn
    // is the only tool invocation the run mode issues.
    let fake = Arc::new(FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(
            &["swift", "test", "--enable-swift-testing"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            ".hobereau/test-streams/HelloAppTests.jsonl",
            RECORDED.as_bytes().to_vec(),
        ),
    ]));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    let selection = hbr_cli::query::Selection::default();

    let document = hbr_cli::test_cmd::test_run(&pipeline, &selection).expect("run reads");
    assert_eq!(
        document.get("schema").and_then(serde_json::Value::as_str),
        Some("hobereau-test-run-v1"),
        "the extension reads the versioned run schema"
    );
    let report = document.get("report").expect("the run carries its report");
    assert_eq!(
        report.get("total").and_then(serde_json::Value::as_u64),
        Some(4),
        "the report counts every case the stream recorded"
    );
    assert_eq!(
        report.get("passed").and_then(serde_json::Value::as_u64),
        Some(2),
        "the fold reports the passed cases (the stream's fail + skip ride their own events)"
    );
    assert_eq!(
        report.get("failed").and_then(serde_json::Value::as_u64),
        Some(1),
        "the fold reports the failed case"
    );
    assert_eq!(
        report.get("skipped").and_then(serde_json::Value::as_u64),
        Some(1),
        "the fold reports the skipped case"
    );
    let events = document
        .get("events")
        .and_then(serde_json::Value::as_array)
        .expect("events is an array");
    let ends = events
        .iter()
        .filter(|event| event.get("kind").and_then(serde_json::Value::as_str) == Some("action_end"))
        .count();
    assert_eq!(ends, 4, "every case's end event rides the stream fold");
    // The same events rode the real journal sink (the event stream's
    // durable form the extension's fallback reads).
    let journals = std::fs::read_dir(root.join("cache/journals"))
        .expect("the journals dir exists under the cache root")
        .count();
    assert!(journals >= 1, "the run journaled its events");
}

/// A4's local half: the Zed setup files parse as JSON and every task they
/// define names a real CLI verb; the Neovim setup file is pinned by golden
/// and its Lua parse rides the CI lane (`luac -p` in
/// `.github/workflows/editors.yml`) — this host carries no lua.
#[test]
fn a4_zed_and_neovim_setup_files_parse() {
    let zed = editors().join("zed");
    for name in ["settings.json", "tasks.json"] {
        let raw = std::fs::read_to_string(zed.join(name))
            .unwrap_or_else(|error| panic!("editors/zed/{name} exists: {error}"));
        // Zed's format is JSON-with-comments: the same strip the CI
        // lane applies before the JSON parse (one rule, both sides).
        let stripped: String = raw
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<&str>>()
            .join("\n");
        let value: serde_json::Value = serde_json::from_str(&stripped)
            .unwrap_or_else(|error| panic!("{name} parses: {error}"));
        if name == "tasks.json" {
            let tasks = value
                .get("tasks")
                .and_then(serde_json::Value::as_array)
                .expect("the Zed tasks array");
            let verbs = real_cli_verbs();
            for task in tasks {
                let command = task
                    .get("command")
                    .and_then(serde_json::Value::as_str)
                    .expect("each Zed task carries a command");
                // Zed carries the full command line (`hobereau build`); the
                // verb rides after the binary name (or is the first word,
                // the VS Code contribution form).
                let verb = command
                    .trim_start_matches("hobereau ")
                    .split_whitespace()
                    .next()
                    .expect("non-empty argv");
                assert!(
                    verbs.contains(&verb),
                    "Zed task {command:?} names the real CLI verb {verb:?}"
                );
            }
        }
    }
    let lua = std::fs::read_to_string(editors().join("neovim/hobereau.lua"))
        .expect("editors/neovim/hobereau.lua exists");
    assert!(
        lua.contains("nvim-dap") || lua.contains("dap"),
        "the Neovim setup wires the DAP adapter (HM-90's lldb-dap shape)"
    );
    assert!(
        lua.contains("lldb-dap"),
        "the adapter names the real lldb-dap binary"
    );
    // The CI lane parses the Lua for real (luac -p); the workflow wires it.
    let workflow = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/editors.yml"),
    )
    .expect("the editors CI workflow exists");
    assert!(
        workflow.contains("luac"),
        "the CI lane parses the Neovim Lua setup"
    );
    assert!(
        workflow.contains("npm test") || workflow.contains("npm run"),
        "the CI lane runs the extension suite"
    );
}
