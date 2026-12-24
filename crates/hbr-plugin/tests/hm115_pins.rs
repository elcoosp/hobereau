//! HM-115 acceptance pins (`milestones/HM-115.md`) over the REAL lint
//! action machinery: the tools ride the sanctioned `hbr_exec::ToolDriver`
//! seam (§5.4) through real argv surfaces, the reporter parsers consume
//! the recorded goldens verbatim, and the graph face caches per file in
//! the A.6 `lint` domain like every other action.
//
// Plan pins exercised here, quoted verbatim from `milestones/HM-115.md`:
// A1 "Lint results are cached per file by tool digest, config digest and
// file digest (invocation-counter test)."; A2 "Reporter JSON from
// SwiftLint and swift-format parses into diagnostics with spans
// (recorded goldens)."; A3 "fmt --write applies fixes atomically and
// re-lints clean."; plus the Scope lines "SwiftLint, swift-format,
// clang-format and clang-tidy actions keyed by tool, config and file
// digests", "changed-files-since-base mode" and "baseline ratchet
// reuse".
//
// The recorded goldens are schema-faithful to the tools' published
// reporter surfaces (SwiftLint `--reporter json`; swift-format's
// `path:line:column: severity: [category] message` stderr diagnostic
// lines), verified against the reporter sources on 2026-12-19; the real
// binaries ride the exact argv surfaces the scripts pin on a macOS host.

#![deny(missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::Domain;
use hbr_diag::Severity;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_fs::PathToken;
use hbr_graph::{Action, ActionGraph};
use hbr_plugin::{
    LintAction, LintReport, LintSpec, LintTool, changed_files_since, check_lint_baseline,
    fmt_write, lint_report_value, parse_lines_report, parse_swiftlint_report, render_lint_baseline,
    run_lint,
};

// A scratch root for one test (process-unique, never reused).
fn scratch(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-plugin-hm115-{}-{}", label, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch root");
    dir
}

// Writes `root`/`rel` with `text`, creating parent directories.
fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("fixture parent");
    std::fs::write(&path, text).expect("fixture file");
}

// Makes `root`/`rel` executable (the fake tool binaries are real files
// so the digest gate hashes real bytes).
fn make_executable(root: &Path, rel: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join(rel);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("tool executable");
    }
}

// The lint fixture: two Swift sources, a `.swiftlint.yml` config and a
// fake `swiftlint` binary (a real file — the key hashes its bytes).
fn lint_fixture(root: &Path) -> LintSpec {
    put(root, "Sources/App/App.swift", "struct App { let a: Int }\n");
    put(
        root,
        "Sources/App/Second.swift",
        "struct Second { let b: Int }\n",
    );
    put(
        root,
        ".swiftlint.yml",
        "line_length:\n  warning: 120\n  error: 200\n",
    );
    put(root, "tools/swiftlint", "#!/bin/sh\nexit 0\n");
    make_executable(root, "tools/swiftlint");
    LintSpec {
        tool: LintTool::SwiftLint,
        tool_path: root.join("tools/swiftlint"),
        config: root.join(".swiftlint.yml"),
    }
}

// The two fixture files as tokens (sorted, the graph order).
fn fixture_files(root: &Path) -> Vec<PathToken> {
    let _ = root;
    vec![
        PathToken::new("Sources/App/App.swift").expect("token"),
        PathToken::new("Sources/App/Second.swift").expect("token"),
    ]
}

// One scheduler build over the same wiring the HM-112 pins use (the
// real journal + state layout, the CasCache provider): the actions run
// against the driver and the cache decides what re-runs. Each call
// carries its own build id (the journal is per build) over the shared
// cache dir — the cache state is what survives between builds.
fn run_scheduler_build(
    cache_dir: &Path,
    root: &Path,
    driver: &Arc<dyn ToolDriver>,
    actions: Vec<Arc<dyn hbr_graph::Action>>,
    build_id: &str,
) -> hbr_graph::RunReport {
    use hbr_cas::{ActionCache, CasStore};
    use hbr_events::{BuildId, Journal};
    use hbr_graph::{CasCache, DiscoveryConfig, Scheduler, StateStore};

    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(action).expect("action added");
    }
    let provider = Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(cache_dir).expect("store opens")),
            ActionCache::open(cache_dir).expect("action cache opens"),
        )
        .with_discovery(cache_dir, DiscoveryConfig::new(root))
        .expect("discovery opens"),
    );
    let build = BuildId::parse(build_id).expect("build id");
    let journal = Arc::new(Journal::open(cache_dir, &build).expect("journal opens"));
    let state = StateStore::open(&root.join(".hobereau").join("state")).expect("state opens");
    let scheduler = Scheduler::new(
        Arc::new(graph),
        provider,
        Arc::clone(&journal),
        2,
        build,
        cache_dir,
    )
    .with_state(state)
    .with_driver(Arc::clone(driver));
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime
        .block_on(scheduler.run())
        .expect("the build completes")
}

// The lint actions over the fixture files (one node per file — the
// per-file cache granularity A1 names), freshly keyed from the real
// digests on every call.
fn lint_actions(root: &Path, spec: &LintSpec) -> Vec<Arc<dyn hbr_graph::Action>> {
    fixture_files(root)
        .into_iter()
        .map(|file| {
            Arc::new(LintAction::new(spec, root, file).expect("lint action builds"))
                as Arc<dyn hbr_graph::Action>
        })
        .collect()
}

// HM-115 A1 (quoted verbatim from `milestones/HM-115.md`):
//
// > "Lint results are cached per file by tool digest, config digest and
// > file digest (invocation-counter test)."
//
// Two files lint through the real driver seam on the first build (two
// invocations); the second build replays both from the `lint` domain
// cache with ZERO further invocations; editing ONE file re-lints only
// that file (three invocations total) — the per-file granularity and
// the file-digest slot both proven by the counter.
#[test]
fn a1_lint_results_cached_per_file_by_tool_config_file_digest_invocation_counter() {
    let root = scratch("a1-counter");
    let spec = lint_fixture(&root);
    let cache = root.join(".hobereau/cache");
    std::fs::create_dir_all(&cache).expect("cache dir");

    let driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &[
            "swiftlint",
            "lint",
            "--config",
            ".swiftlint.yml",
            "--reporter",
            "json",
        ],
        ToolResponse::plain(0, "[]", ""),
    )]));
    let scripted: Arc<dyn ToolDriver> = Arc::clone(&driver) as Arc<dyn ToolDriver>;

    // Build 1: both files lint (the cache is cold).
    let actions = lint_actions(&root, &spec);
    run_scheduler_build(&cache, &root, &scripted, actions, "hm115-a1-build-1");
    assert_eq!(
        driver.invocations().len(),
        2,
        "the cold build lints each file once through the driver seam"
    );

    // Build 2: nothing changed — both files replay from the cache, zero
    // new invocations.
    let actions = lint_actions(&root, &spec);
    run_scheduler_build(&cache, &root, &scripted, actions, "hm115-a1-build-2");
    assert_eq!(
        driver.invocations().len(),
        2,
        "the warm build never spawns the tool: the cached payload replays"
    );

    // Build 3: exactly one file's bytes changed — exactly that file's
    // file-digest slot moves, so exactly one more invocation happens.
    put(
        &root,
        "Sources/App/Second.swift",
        "struct Second { let c: Int }\n",
    );
    let actions = lint_actions(&root, &spec);
    run_scheduler_build(&cache, &root, &scripted, actions, "hm115-a1-build-3");
    assert_eq!(
        driver.invocations().len(),
        3,
        "only the edited file re-lints: the cache is per file"
    );
    let last = driver.invocations().pop().expect("the last invocation");
    assert!(
        last.argv
            .iter()
            .any(|segment| segment.contains("Second.swift")),
        "the re-run is the edited file: argv {argv:?}",
        argv = last.argv
    );
}

// HM-115 A1 (the key slots): each digest the pin names — tool, config,
// file — moves the action key when its bytes move, and the key stays in
// the A.6 `lint` domain.
#[test]
fn a1_each_digest_slot_moves_the_key() {
    let root = scratch("a1-slots");
    let spec = lint_fixture(&root);
    let file = PathToken::new("Sources/App/App.swift").expect("token");

    let base = LintAction::new(&spec, &root, file.clone()).expect("action builds");
    assert!(
        base.key().to_string().starts_with("hbr:v1:lint:"),
        "the key lives in the A.6 lint domain: {key}",
        key = base.key()
    );

    // The config digest slot: different config bytes, different key.
    put(&root, ".swiftlint.yml", "line_length:\n  warning: 100\n");
    let config_moved =
        LintAction::new(&spec, &root, file.clone()).expect("action builds after config edit");
    assert_ne!(
        base.key(),
        config_moved.key(),
        "the config digest moves the key"
    );

    // The tool digest slot: different tool bytes, different key.
    put(&root, "tools/swiftlint", "#!/bin/sh\nexit 1\n");
    let tool_moved = LintAction::new(&spec, &root, file.clone()).expect("action rebuilds");
    assert_ne!(
        config_moved.key(),
        tool_moved.key(),
        "the tool digest moves the key"
    );

    // The file digest slot: different source bytes, different key.
    put(
        &root,
        "Sources/App/App.swift",
        "struct App { let z: Int }\n",
    );
    let file_moved = LintAction::new(&spec, &root, file).expect("action rebuilds");
    assert_ne!(
        tool_moved.key(),
        file_moved.key(),
        "the file digest moves the key"
    );
}

// HM-115 A2 (quoted verbatim from `milestones/HM-115.md`):
//
// > "Reporter JSON from SwiftLint and swift-format parses into
// > diagnostics with spans (recorded goldens)."
//
// SwiftLint half: the recorded `--reporter json` golden parses into two
// diagnostics — severities mapped (Warning/Error), spans carrying the
// file, line and character the reporter named, the rule id in context.
#[test]
fn a2_swiftlint_reporter_json_parses_into_diagnostics_with_spans() {
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm115_swiftlint_report_v1.json");
    let recorded = std::fs::read_to_string(&golden).expect("the recorded swiftlint report");
    let findings = parse_swiftlint_report(recorded.as_bytes()).expect("the golden parses");
    assert_eq!(
        findings.len(),
        2,
        "the recorded golden carries two findings"
    );
    let first = &findings[0];
    assert_eq!(first.severity(), Severity::Warning, "the warning maps");
    assert_eq!(
        first.context().get("rule").map(String::as_str),
        Some("force_cast"),
        "the rule id rides the context"
    );
    let label = first.labels().first().expect("the finding carries a span");
    assert_eq!(label.span.file, "Sources/App/App.swift");
    assert_eq!(
        label.span.start.line, 3,
        "the reporter's line lands in the span"
    );
    assert_eq!(
        label.span.start.column, 23,
        "the reporter's character lands in the span"
    );
    let second = &findings[1];
    assert_eq!(second.severity(), Severity::Error, "the error maps");
    let second_label = second.labels().first().expect("span");
    assert_eq!(second_label.span.file, "Sources/App/Second.swift");
    assert_eq!(second_label.span.start.line, 10);
    assert_eq!(second_label.span.start.column, 7);
}

// HM-115 A2 (the swift-format half): the recorded stderr diagnostic
// lines (`path:line:column: severity: [category] message`) parse into
// diagnostics with spans and the bracketed rule id.
#[test]
fn a2_swift_format_lines_parse_into_diagnostics_with_spans() {
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm115_swift_format_diag_v1.txt");
    let recorded = std::fs::read_to_string(&golden).expect("the recorded swift-format output");
    let findings =
        parse_lines_report(recorded.as_bytes(), LintTool::SwiftFormat).expect("the golden parses");
    assert_eq!(
        findings.len(),
        2,
        "the recorded golden carries two findings"
    );
    let first = &findings[0];
    assert_eq!(first.severity(), Severity::Warning, "warning maps");
    assert_eq!(
        first.context().get("rule").map(String::as_str),
        Some("NeverUseForceCast"),
        "the bracketed category is the rule id"
    );
    let label = first.labels().first().expect("the finding carries a span");
    assert_eq!(label.span.file, "Sources/App/App.swift");
    assert_eq!(label.span.start.line, 3);
    assert_eq!(label.span.start.column, 14);
    assert_eq!(findings[1].severity(), Severity::Error);
}

// HM-115 A2 (the seam): the same golden rides a REAL driver-scripted
// run — `run_lint` builds the tool's real argv, runs it through the
// §5.4 driver seam and parses the reporter output into diagnostics.
#[test]
fn a2_reporter_json_over_the_real_driver_seam() {
    let root = scratch("a2-driver");
    let spec = lint_fixture(&root);
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm115_swiftlint_report_v1.json");
    let recorded = std::fs::read_to_string(&golden).expect("the recorded report");

    let driver = FakeDriver::new(vec![ScriptStep::new(
        &[
            "swiftlint",
            "lint",
            "--config",
            ".swiftlint.yml",
            "--reporter",
            "json",
        ],
        ToolResponse::plain(0, recorded, ""),
    )]);
    let reports = run_lint(&driver, &spec, &root, &fixture_files(&root)).expect("the run parses");
    assert_eq!(reports.len(), 2, "one report per file");
    let LintReport {
        tool,
        file,
        findings,
    } = &reports[0];
    assert_eq!(*tool, LintTool::SwiftLint);
    assert_eq!(file.as_str(), "Sources/App/App.swift");
    assert_eq!(findings.len(), 1, "the file's finding parsed");
    // The invocation rode the real argv surface.
    let ToolRequest { argv, tag, cwd, .. } = &driver.invocations()[0];
    // macOS wraps the spawn in `sandbox-exec -p <profile>`; the tool
    // argv follows the wrapper.
    let tool_argv = match argv.iter().position(|segment| segment == "swiftlint") {
        Some(index) => &argv[index..],
        None => argv.as_slice(),
    };
    assert_eq!(tool_argv[0], "swiftlint");
    assert_eq!(tool_argv[1], "lint");
    assert_eq!(tag, "lint");
    assert_eq!(
        cwd, &root,
        "the run resolves declared paths under the worktree root"
    );
    // The cached payload renders canonically from the same findings.
    let payload = lint_report_value(spec.tool, ".swiftlint.yml", file.as_str(), findings);
    assert_eq!(
        payload.get("schema").and_then(|v| v.as_str()),
        Some("lint-report-v1"),
        "the payload is the versioned report document"
    );
}

// HM-115 A2 (fail-closed): a severity word outside the documented set
// refuses typed — it is never downgraded to a warning.
#[test]
fn a2_unknown_severity_fails_closed() {
    let broken = r#"[{"character":1,"file":"A.swift","line":1,"reason":"x","rule_id":"r","severity":"Fatal","type":"T"}]"#;
    let error = parse_swiftlint_report(broken.as_bytes()).expect_err("unknown severity refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-2215",
        "the refusal is the typed report-invalid diagnostic: {error}"
    );
}

// HM-115 A3 (quoted verbatim from `milestones/HM-115.md`):
//
// > "fmt --write applies fixes atomically and re-lints clean."
//
// The formatter's corrected output rides the driver seam, lands with
// the atomic write (the full bytes are on disk — never a torn file),
// and the re-lint that follows reports zero findings; the counter
// proves the fmt run and the re-lint are two real invocations.
#[test]
fn a3_fmt_write_applies_fixes_atomically_and_re_lints_clean() {
    let root = scratch("a3-fmt");
    put(&root, "Sources/App/App.swift", "struct App {let a:Int}\n");
    put(
        &root,
        ".swift-format.json",
        "{\n  \"version\": 1,\n  \"lineLength\": 100\n}\n",
    );
    put(&root, "tools/swift-format", "#!/bin/sh\nexit 0\n");
    make_executable(&root, "tools/swift-format");
    let spec = LintSpec {
        tool: LintTool::SwiftFormat,
        tool_path: root.join("tools/swift-format"),
        config: root.join(".swift-format.json"),
    };
    let file = root.join("Sources/App/App.swift");
    let original = std::fs::read_to_string(&file).expect("original reads");

    let formatted = "struct App { let a: Int }\n";
    let driver = FakeDriver::new(vec![
        // The fmt run: the formatter prints the corrected source to stdout.
        ScriptStep::new(
            &[
                "swift-format",
                "format",
                "--configuration",
                ".swift-format.json",
            ],
            ToolResponse::plain(0, formatted, ""),
        ),
        // The re-lint: the corrected file lints clean (no findings on stderr).
        ScriptStep::new(
            &[
                "swift-format",
                "lint",
                "--configuration",
                ".swift-format.json",
            ],
            ToolResponse::plain(0, "", ""),
        ),
    ]);
    let outcome =
        fmt_write(&driver, &spec, &root, "Sources/App/App.swift").expect("fmt --write completes");
    assert_eq!(
        std::fs::read_to_string(&file).expect("rewritten reads"),
        formatted,
        "the corrected bytes are on disk in full (the atomic write)"
    );
    assert_ne!(original, formatted, "the test actually changed the file");
    assert!(
        outcome.refix.is_empty(),
        "the re-lint is clean: {} findings",
        outcome.refix.len()
    );
    assert_eq!(
        driver.invocations().len(),
        2,
        "the fmt run and the re-lint are two real invocations through the seam"
    );
}

// HM-115 A3 (the fence): a linter that is not a formatter refuses
// before any spawn — the fmt mode is a formatter-only surface.
#[test]
fn a3_fmt_write_refuses_a_non_formatter() {
    let root = scratch("a3-refuse");
    let spec = lint_fixture(&root);
    let driver = FakeDriver::new(vec![]);
    let error = fmt_write(&driver, &spec, &root, "Sources/App/App.swift")
        .expect_err("swiftlint is not a formatter");
    assert!(
        error.diagnostic().message().contains("is not a formatter"),
        "the refusal names the fence: {error}"
    );
    assert!(
        driver.invocations().is_empty(),
        "the refusal happens before any spawn"
    );
}

// HM-115 Scope (quoted verbatim from `milestones/HM-115.md`):
//
// > "SwiftLint, swift-format, clang-format and clang-tidy actions keyed
// > by tool, config and file digests"
//
// Every tool parses its word and builds its real argv surface (the
// argv the macOS hardware lane would run verbatim).
#[test]
fn scope_all_four_tools_build_their_real_argv() {
    let file = "Sources/App/App.swift";
    assert_eq!(
        LintTool::SwiftLint.lint_argv(".swiftlint.yml", &[file]),
        vec![
            "swiftlint".to_owned(),
            "lint".to_owned(),
            "--config".to_owned(),
            ".swiftlint.yml".to_owned(),
            "--reporter".to_owned(),
            "json".to_owned(),
            "Sources/App/App.swift".to_owned(),
        ],
        "the swiftlint surface"
    );
    assert_eq!(
        LintTool::SwiftFormat.lint_argv(".swift-format.json", &[file]),
        vec![
            "swift-format".to_owned(),
            "lint".to_owned(),
            "--configuration".to_owned(),
            ".swift-format.json".to_owned(),
            "Sources/App/App.swift".to_owned(),
        ],
        "the swift-format surface"
    );
    assert_eq!(
        LintTool::ClangFormat.lint_argv(".clang-format", &[file]),
        vec![
            "clang-format".to_owned(),
            "--style=file:.clang-format".to_owned(),
            "--dry-run".to_owned(),
            "--Werror".to_owned(),
            "Sources/App/App.swift".to_owned(),
        ],
        "the clang-format surface"
    );
    assert_eq!(
        LintTool::ClangTidy.lint_argv(".clang-tidy", &[file]),
        vec![
            "clang-tidy".to_owned(),
            "--config-file".to_owned(),
            ".clang-tidy".to_owned(),
            "Sources/App/App.swift".to_owned(),
        ],
        "the clang-tidy surface"
    );
}

// HM-115 Scope ("changed-files-since-base mode"): the changed-file
// consult runs the real `git diff --name-only` surface through the
// driver seam and returns the changed paths as hermetic tokens.
#[test]
fn scope_changed_files_since_base_through_the_git_seam() {
    let root = scratch("scope-changed");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &[
            "git",
            "diff",
            "--name-only",
            "--diff-filter=ACMR",
            "origin/main",
            "--",
        ],
        ToolResponse::plain(0, "Sources/App/App.swift\nSources/App/Second.swift\n", ""),
    )]);
    let changed = changed_files_since(&driver, &root, "origin/main").expect("the consult parses");
    assert_eq!(
        changed.iter().map(PathToken::as_str).collect::<Vec<_>>(),
        vec!["Sources/App/App.swift", "Sources/App/Second.swift"],
        "the changed paths come back as repo-relative tokens"
    );
    let invocation = &driver.invocations()[0];
    assert_eq!(
        invocation.argv[0], "git",
        "the consult rides the real git surface"
    );
    assert_eq!(invocation.tag, "lint");
}

// HM-115 Scope ("baseline ratchet reuse"): lint findings feed the REAL
// `hbr_tui::ratchet` seam — a warning the baseline carries stays silent
// and a new warning fails the run; the rendered ratchet output
// round-trips as the next baseline.
#[test]
fn scope_baseline_ratchet_reuse_checks_new_warnings_only() {
    let root = scratch("scope-ratchet");
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/hm115_swiftlint_report_v1.json");
    let recorded = std::fs::read_to_string(&golden).expect("the recorded report");
    let findings = parse_swiftlint_report(recorded.as_bytes()).expect("the golden parses");

    // A baseline carrying the FIRST finding's key: the second finding is
    // the only new one.
    let keys = hbr_tui::warning_keys(&findings);
    assert_eq!(
        keys.len(),
        1,
        "only warnings feed the ratchet: the error is a failure"
    );
    let baseline_path = root.join("lint-baseline.ndjson");
    std::fs::write(&baseline_path, hbr_tui::render_baseline(&keys)).expect("baseline writable");
    let reloaded =
        hbr_tui::parse_baseline(&std::fs::read_to_string(&baseline_path).expect("reads"))
            .expect("the baseline parses through the real seam");

    let outcome = check_lint_baseline(&findings, &baseline_path).expect("the ratchet checks");
    assert!(outcome.passes(), "the carried warning stays silent");
    assert_eq!(outcome.carried, 1);
    assert_eq!(
        outcome.new_warnings,
        Vec::<String>::new(),
        "no new warnings"
    );

    // A changed message moves the key: the ratchet fails on the NEW
    // warning alone.
    let mut edited = findings.clone();
    if let Some(label) = edited[0].labels().first() {
        let span = label.span.clone();
        edited[0] = hbr_diag::Diagnostic::new(
            hbr_diag::Code::new(2216),
            "edited reason text",
            "fix the finding",
        )
        .with_severity(Severity::Warning)
        .with_label(span, "the finding", true);
    }
    let next = check_lint_baseline(&edited, &baseline_path).expect("the ratchet checks");
    assert!(!next.passes(), "the new warning fails the run");
    assert_eq!(next.carried, 0);

    // The ratchet output becomes the next baseline (render round-trip).
    let rendered = render_lint_baseline(&findings);
    let reparsed = hbr_tui::parse_baseline(&rendered).expect("the rendered baseline parses");
    assert_eq!(reparsed.keys(), hbr_tui::warning_keys(&findings));
    let _ = reloaded;
}

// The domain the fixture lint actions key into (the A.6 append this
// milestone sanctions): the `lint` domain name parses and is the last
// of the closed set.
#[test]
fn scope_lint_domain_is_the_a6_append() {
    let domain = "lint".parse::<Domain>().expect("the domain parses");
    assert_eq!(domain, Domain::Lint);
    assert_eq!(domain.as_str(), "lint");
}
