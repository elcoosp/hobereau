//! HM-115 — lint and format as cached actions over the real seams: a
//! fixture worktree with two Swift sources and a `.swiftlint.yml` plans
//! one [`LintAction`] per file (keyed in the A.6 `lint` domain over the
//! tool, config and file digests — A1), the actions run through the
//! §5.4 `ToolDriver` seam with the fake script (zero real tool
//! invocations on Linux), the recorded `SwiftLint` report parses into
//! diagnostics with spans (A2), the cached payload replays with zero
//! further spawns, `fmt --write` applies the formatter's corrected
//! bytes atomically and re-lints clean (A3), and the findings feed the
//! real `hbr_tui::ratchet` warnings baseline.
//!
//! Run: `cargo run -p hbr-plugin --example lint_plan`

use std::path::Path;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_fs::PathToken;
use hbr_graph::ExecCtx;
use hbr_plugin::{
    LintAction, LintSpec, LintTool, changed_files_since, check_lint_baseline, fmt_write,
    lint_report_value, parse_swiftlint_report, run_lint,
};

/// The recorded `SwiftLint` `--reporter json` document (schema-faithful to
/// the published reporter; the real tool rides the same argv on macOS).
const RECORDED_REPORT: &str = r#"[
  {
    "character" : 23,
    "file" : "Sources/App/App.swift",
    "line" : 3,
    "reason" : "Force casts are discouraged",
    "rule_id" : "force_cast",
    "severity" : "Warning",
    "type" : "Force Cast"
  }
]
"#;

/// Writes `root`/`rel` with `text`, creating parent directories.
fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent is creatable");
    std::fs::write(&path, text).expect("fixture file is writable");
}

/// The fixture worktree: two Swift sources, the `SwiftLint` config and the
/// fake tool binaries (real files — the digest gate hashes real bytes).
fn fixture(root: &Path) -> LintSpec {
    put(
        root,
        "Sources/App/App.swift",
        "struct App {let a = 1 as Int}\n",
    );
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
    put(root, "tools/swift-format", "#!/bin/sh\nexit 0\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for tool in ["tools/swiftlint", "tools/swift-format"] {
            std::fs::set_permissions(root.join(tool), std::fs::Permissions::from_mode(0o755))
                .expect("tool executable");
        }
    }
    LintSpec {
        tool: LintTool::SwiftLint,
        tool_path: root.join("tools/swiftlint"),
        config: root.join(".swiftlint.yml"),
    }
}

fn main() {
    let root = std::env::temp_dir().join("hbr-plugin-lint-plan-example");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch is creatable");
    let spec = fixture(&root);

    // A2: the recorded reporter JSON parses into diagnostics with spans.
    let findings = parse_swiftlint_report(RECORDED_REPORT.as_bytes()).expect("the report parses");
    println!("— recorded swiftlint report —");
    for finding in &findings {
        println!("  {finding:?}");
    }

    // The uncached run: one invocation per file through the driver seam,
    // the findings attributed per file. The git consult rides the same
    // seam (the changed-files-since-base mode).
    let scripted = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[
                "swiftlint",
                "lint",
                "--config",
                ".swiftlint.yml",
                "--reporter",
                "json",
            ],
            ToolResponse::plain(0, RECORDED_REPORT, ""),
        ),
        ScriptStep::new(
            &[
                "git",
                "diff",
                "--name-only",
                "--diff-filter=ACMR",
                "origin/main",
                "--",
            ],
            ToolResponse::plain(0, "Sources/App/App.swift\n", ""),
        ),
    ]));
    let driver: Arc<dyn ToolDriver> = Arc::clone(&scripted) as Arc<dyn ToolDriver>;
    let files = vec![
        PathToken::new("Sources/App/App.swift").expect("token"),
        PathToken::new("Sources/App/Second.swift").expect("token"),
    ];
    let reports = run_lint(&*driver, &spec, &root, &files).expect("the lint runs");
    println!("— run_lint over the driver seam —");
    for report in &reports {
        println!(
            "  {} → {} finding(s)",
            report.file.as_str(),
            report.findings.len()
        );
    }
    println!("tool invocations so far: {}", scripted.invocations().len());

    // A1: the cached graph face — one action per file keyed over the
    // tool, config and file digests; the payload is the canonical
    // lint-report-v1 document the scheduler caches under Domain::Lint
    // (the replay-with-zero-spawns proof is the A1 pin's scheduler run).
    let actions: Vec<Arc<dyn hbr_graph::Action>> = files
        .iter()
        .map(|file| {
            Arc::new(LintAction::new(&spec, &root, file.clone()).expect("the action builds"))
                as Arc<dyn hbr_graph::Action>
        })
        .collect();
    let ctx = ExecCtx {
        build_id: "lint-example".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::clone(&scripted) as Arc<dyn ToolDriver>,
        sink: Arc::new(NullSink),
        cancel: hbr_graph::CancelToken::new(),
    };
    println!("— lint actions —");
    for action in &actions {
        let output = action.run(&ctx).expect("the action runs over the seam");
        let payload: serde_json::Value =
            serde_json::from_slice(&output.payload).expect("the payload parses");
        assert_eq!(
            payload.get("schema").and_then(serde_json::Value::as_str),
            Some("lint-report-v1")
        );
        println!("  {} → key {}", action.id().as_str(), action.key());
    }
    let payload = lint_report_value(
        spec.tool,
        &spec.config_display(&root),
        files[0].as_str(),
        &findings,
    );
    println!("  payload: {payload}");

    // The changed-files consult: the real git surface through the seam.
    let changed = changed_files_since(&*driver, &root, "origin/main").expect("the consult runs");
    println!("— changed files since base —");
    for file in &changed {
        println!("  {}", file.as_str());
    }

    // A3: fmt --write applies the corrected bytes atomically and
    // re-lints clean.
    let fmt_spec = LintSpec {
        tool: LintTool::SwiftFormat,
        tool_path: root.join("tools/swift-format"),
        config: root.join(".swiftlint.yml"),
    };
    put(
        &root,
        ".swiftlint.yml",
        "line_length:\n  warning: 120\n  error: 200\n",
    );
    let fmt_driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[
                "swift-format",
                "format",
                "--configuration",
                ".swiftlint.yml",
            ],
            ToolResponse::plain(0, "struct App { let a = 1 as Int }\n", ""),
        ),
        ScriptStep::new(
            &["swift-format", "lint", "--configuration", ".swiftlint.yml"],
            ToolResponse::plain(0, "", ""),
        ),
    ]));
    let fmt: Arc<dyn ToolDriver> = Arc::clone(&fmt_driver) as Arc<dyn ToolDriver>;
    let outcome =
        fmt_write(&*fmt, &fmt_spec, &root, "Sources/App/App.swift").expect("fmt --write lands");
    println!(
        "— fmt --write —\n  rewrote: {}, re-lint findings: {} (clean)",
        outcome.rewrote,
        outcome.refix.len()
    );

    // The baseline ratchet: the findings feed the real hbr_tui seam.
    let baseline = root.join("lint-baseline.ndjson");
    std::fs::write(
        &baseline,
        hbr_tui::render_baseline(&hbr_tui::warning_keys(&findings)),
    )
    .expect("the baseline writes");
    let outcome = check_lint_baseline(&findings, &baseline).expect("the ratchet checks");
    println!(
        "— baseline ratchet —\n  carried: {}, new: {} (passes: {})",
        outcome.carried,
        outcome.new_warnings.len(),
        outcome.passes()
    );
}

/// The no-op sink (the example reads tool behavior, not journal output).
struct NullSink;

impl hbr_events::EventSink for NullSink {
    fn emit(&self, _event: hbr_events::Event) {}
}
