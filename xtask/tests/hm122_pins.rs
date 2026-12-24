//! HM-122 acceptance pins (`milestones/HM-122.md`), quoted verbatim in the
//! comments above each test (A.12: every pin quoted above its test). The
//! CLI-level pins ride the REAL `hbr-cli` load/plan path over
//! `FakeDriver` (zero real tool invocations); the synthetic monorepo is
//! generated through the milestone's own `xtask gen-monorepo` seam.
//!
//! Plan pins (slice a):
//! - A1: "Planning a 10k-target synthetic monorepo for one leaf target
//!   loads only the target's transitive closure (instrumented count)."

#![deny(missing_docs)]

mod common;

use std::path::Path;
use std::sync::Arc;

use common::{dev_env, driver, fake_developer_dir, ld_path, scratch};
use hbr_cli::pipeline::Pipeline;
use hbr_cli::query::Selection;
use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;
use hbr_link::BackendConfig;

/// The standard pipeline over a scratch root: fake tools, shared fake
/// developer dir, per-root cache dir (the `hm30_pins` shape).
fn pipeline_for(root: &Path, developer_dir: &Path, driver: &Arc<FakeDriver>) -> Pipeline {
    Pipeline {
        root: root.to_path_buf(),
        driver: Arc::clone(driver) as Arc<dyn ToolDriver>,
        env: dev_env(developer_dir, &root.join("cache")),
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        progress: None,
        chaos: None,
        // The scale-graph pins never enable unstable features (the tier
        // is fail-closed, HBR-0934).
        unstable_features: Vec::new(),
    }
}

/// The selection naming one target (the closure-scoped plan request).
fn selection_for(target: &str) -> Selection {
    Selection {
        target: Some(target.to_owned()),
        ..Selection::default()
    }
}

/// A1: "Planning a 10k-target synthetic monorepo for one leaf target
/// loads only the target's transitive closure (instrumented count)."
///
/// The generated monorepo declares 10,000 targets; the leaf `app` target
/// depends on ten libraries, and the other 9,989 targets are independent.
/// The plan for `--target app` must load (materialize sources for) only
/// the eleven-target closure — the instrumented count rides the report —
/// and every planned action belongs to a loaded closure target.
#[test]
fn planning_a_10k_target_synthetic_monorepo_loads_only_the_leaf_closure() {
    let developer_dir = fake_developer_dir("hm122-a1-dev");
    let root = scratch("hm122-a1");
    let generated = xtask::gen_monorepo::generate(
        &root,
        &xtask::gen_monorepo::MonorepoSpec {
            targets: 10_000,
            closure_size: 10,
            files_per_target: 1,
        },
    )
    .expect("the synthetic monorepo is generated");

    let pipeline = pipeline_for(&root, &developer_dir, &driver(&ld_path(&developer_dir)));
    let report = hbr_cli::pipeline::plan_with_selection(&pipeline, &selection_for(&generated.leaf))
        .expect("the scoped plan succeeds");

    // The instrumented count: everything the manifest declares was seen,
    // but only the leaf's transitive closure was loaded.
    let load = report
        .get("load")
        .expect("the report carries the instrumented load stats");
    assert_eq!(
        load["available"].as_u64(),
        Some(10_000),
        "the manifest declares all ten thousand targets"
    );
    assert_eq!(
        load["loaded"].as_u64(),
        Some(11),
        "only the leaf's transitive closure (leaf + ten libraries) loads"
    );

    // Every planned action belongs to a loaded closure target (no
    // action of the 9,989 unloaded targets may appear).
    let dump = report["plan"]
        .as_str()
        .expect("the plan dump is the deterministic JSON string");
    let dump: serde_json::Value = serde_json::from_str(dump).expect("the dump parses");
    let planned = dump["actions"]
        .as_array()
        .expect("the plan carries the action dump");
    assert!(
        !planned.is_empty(),
        "the closure plan carries the leaf's actions"
    );
    for action in planned {
        let id = action["id"].as_str().expect("action id");
        assert!(
            generated.closure_targets.iter().any(|t| id.contains(t)),
            "action {id} must belong to the loaded closure"
        );
    }
}

/// A1's typed refusal half: a request naming an undeclared target is the
/// model's `ScaleTargetUnknown` refusal (`HBR-3207`) mapped through the
/// CLI's orchestration mapping — never an empty closure.
#[test]
fn a_scoped_plan_refuses_an_unknown_requested_target() {
    let developer_dir = fake_developer_dir("hm122-a1-refusal-dev");
    let root = scratch("hm122-a1-refusal");
    let generated = xtask::gen_monorepo::generate(
        &root,
        &xtask::gen_monorepo::MonorepoSpec {
            targets: 20,
            closure_size: 3,
            files_per_target: 1,
        },
    )
    .expect("the synthetic monorepo is generated");
    let pipeline = pipeline_for(&root, &developer_dir, &driver(&ld_path(&developer_dir)));
    let error = hbr_cli::pipeline::plan_with_selection(&pipeline, &selection_for("no_such_target"))
        .expect_err("the unknown request refuses");
    let message = error.diagnostic().message().to_owned();
    assert!(
        message.contains("requested target is unknown"),
        "the refusal names the unknown request: {message}"
    );
    let _ = generated;
}

/// A1's golden: the scoped plan report's instrumented `load` block and
/// target summaries (the deterministic, schema-stable subset — the dump
/// itself carries content digests pinned by the model's own tests).
#[test]
fn the_scoped_plan_report_golden() {
    let developer_dir = fake_developer_dir("hm122-a1-golden-dev");
    let root = scratch("hm122-a1-golden");
    let generated = xtask::gen_monorepo::generate(
        &root,
        &xtask::gen_monorepo::MonorepoSpec {
            targets: 40,
            closure_size: 4,
            files_per_target: 1,
        },
    )
    .expect("the synthetic monorepo is generated");
    let pipeline = pipeline_for(&root, &developer_dir, &driver(&ld_path(&developer_dir)));
    let report = hbr_cli::pipeline::plan_with_selection(&pipeline, &selection_for(&generated.leaf))
        .expect("the scoped plan succeeds");
    let rendered = format!(
        "{}\n",
        serde_json::to_string_pretty(&serde_json::json!({
            "load": report["load"],
            "targets": report["targets"],
            "actions": report["actions"],
        }))
        .expect("the report renders"),
    );
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens/hm122_plan_load_v1.json");
    hbr_fixtures::golden_check_str(&golden, &rendered).expect("the load-report golden");
}

/// A4: "Incremental re-plan after editing one target's settings touches
/// only that target and its dependents."
///
/// The build owns the per-target fingerprint store (run-varying state —
/// the plan dump stays pure per HM-12 A4). The first build stores and
/// re-plans whole (`stored: false`); adding one source file to `lib_00`
/// makes exactly that target's fingerprint change, the touched set walks
/// its dependents (the leaf `app`), and the other closure targets keep
/// their previous plan.
#[test]
fn an_incremental_replan_touches_only_the_edit_and_its_dependents() {
    let developer_dir = fake_developer_dir("hm122-a4-dev");
    let root = scratch("hm122-a4");
    let generated = xtask::gen_monorepo::generate(
        &root,
        &xtask::gen_monorepo::MonorepoSpec {
            targets: 30,
            closure_size: 4,
            files_per_target: 1,
        },
    )
    .expect("the synthetic monorepo is generated");
    let ld = ld_path(&developer_dir);
    // The script: one swiftc step per closure target (the compile argv's
    // `-module-name <module>` names the step) plus one ld step for the
    // leaf's link — the deterministic `build/<module>/...` layout
    // hbr-compile emits, relative to the request cwd.
    let object = hbr_fixtures::macho_object(b"HM-122 compile product").expect("fixture fits");
    let binary = hbr_fixtures::macho_object(b"HM-122 linked binary").expect("fixture fits");
    let ld_display = ld.display().to_string();
    let mut steps = Vec::new();
    for target in &generated.closure_targets {
        steps.push(
            hbr_fixtures::ScriptStep::new(
                &["swiftc", "-module-name", target],
                hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(
                format!("build/{target}/Sources/{target}/{target}_00.o"),
                object.clone(),
            )
            .creates(
                format!("build/{target}/{target}.swiftmodule"),
                format!("{target} interface").into_bytes(),
            ),
        );
    }
    steps.push(
        hbr_fixtures::ScriptStep::new(
            &[ld_display.as_str(), "-o"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/app", binary.clone()),
    );
    let fake: std::sync::Arc<hbr_fixtures::FakeDriver> =
        std::sync::Arc::new(hbr_fixtures::FakeDriver::new(steps));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    let selection = selection_for(&generated.leaf);
    let mut sink = Vec::new();
    let layer = hbr_cli::pipeline::CliLayer {
        profile: hbr_compile::Profile::Default,
        overrides: &std::collections::BTreeMap::new(),
    };
    let cancel = hbr_graph::CancelToken::new();

    // First build: the store is absent, the whole load re-plans.
    let first = hbr_cli::pipeline::build_selected_with_layer(
        &pipeline, &selection, None, &layer, false, &mut sink, &cancel,
    )
    .expect("the first build succeeds");
    assert_eq!(
        first["incremental"]["stored"].as_bool(),
        Some(false),
        "the first build stores and re-plans whole"
    );

    // The edit: one new source file under one closure library (its
    // fingerprint changes; the leaf depends on it).
    let edited = "lib_00";
    assert!(generated.closure_targets.contains(&edited.to_owned()));
    std::fs::write(
        root.join("Sources").join(edited).join("extra.swift"),
        "public struct Extra {}\n",
    )
    .expect("the edit lands");

    // The edited target now compiles two files: the script gains the
    // new object the compile plan enumerates.
    let fake_extra: std::sync::Arc<hbr_fixtures::FakeDriver> =
        std::sync::Arc::new(hbr_fixtures::FakeDriver::new(vec![
            hbr_fixtures::ScriptStep::new(
                &["swiftc", "-module-name", edited],
                hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(
                format!("build/{edited}/Sources/{edited}/extra.o"),
                object.clone(),
            )
            .creates(
                format!("build/{edited}/{edited}.swiftmodule"),
                format!("{edited} interface").into_bytes(),
            )
            .creates(
                format!("build/{edited}/Sources/{edited}/{edited}_00.o"),
                object.clone(),
            ),
            // The edited object changes the link's inputs: the leaf links
            // again, over its own object and every closure library's.
            hbr_fixtures::ScriptStep::new(
                &[ld_display.as_str(), "-o"],
                hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates("build/bin/app", binary.clone()),
        ]));
    let pipeline = pipeline_for(&root, &developer_dir, &fake_extra);

    let second = hbr_cli::pipeline::build_selected_with_layer(
        &pipeline, &selection, None, &layer, false, &mut sink, &cancel,
    )
    .expect("the re-plan build succeeds");
    let incremental = &second["incremental"];
    assert_eq!(incremental["stored"].as_bool(), Some(true));
    assert_eq!(
        incremental["changed"].as_u64(),
        Some(1),
        "only the edited target's fingerprint changed"
    );
    assert_eq!(
        incremental["touched"].as_u64(),
        Some(2),
        "the edit touches itself and its dependent leaf"
    );
    // The scoped load loaded the leaf's five-target closure; the 3
    // untouched closure targets keep their previous plan (the 25 filler
    // targets never loaded — A1's closure keeps its count separate).
    assert_eq!(
        incremental["skipped"].as_u64(),
        Some(3),
        "the other closure targets keep their previous plan"
    );
}

/// A synthetic repo carrying a `bench/slo.toml` and a `bench/ledger.jsonl`
/// fixture pair (the `hm121_xtask` shape).
fn synthetic_repo(name: &str, slo_toml: &str, ledger_rows: &[String]) -> std::path::PathBuf {
    use std::fs;
    let root = std::env::temp_dir().join(format!("xtask-hm122-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bench")).expect("bench dir");
    fs::write(root.join("bench/slo.toml"), slo_toml).expect("slo fixture");
    fs::write(root.join("bench/ledger.jsonl"), ledger_rows.join("\n")).expect("ledger fixture");
    root
}

/// A2: "Peak RSS for planning one million actions stays within the
/// ledger budget."
///
/// The delivered budget (`plan-peak-rss-1m-actions`) holds the recorded
/// row (803,180,544 bytes, session-102's interned planning pass over one
/// million actions) inside the ceiling — and a row beyond the ceiling
/// blocks the gate through the same command CI runs.
#[test]
fn the_peak_rss_budget_evaluates_the_recorded_row() {
    let budget_toml = concat!(
        "schema = \"bench-slo-v1\"\n",
        "pinned_runner = \"x86_64 (agent sandbox)\"\n\n",
        "[[budget]]\n",
        "id = \"plan-peak-rss-1m-actions\"\n",
        "claim = \"plan-peak-rss-1m-actions-bytes\"\n",
        "metric = \"bytes\"\n",
        "budget = 1124452762.0\n",
        "tolerance_pct = 25.0\n",
        "min_samples = 1\n"
    );
    let stamps = r#"{"machine": "x86_64 (agent sandbox)", "os": "Linux", "xcode": "none", "toolchain": "rustc 1.99.1"}"#;
    let row = |value: f64| {
        format!(
            r#"{{"schema": "bench-ledger-v1", "claim": "plan-peak-rss-1m-actions-bytes", "app": "hbr-graph", "scenario": "plan-peak-rss", "metric": "bytes", "value": {value}, "mad": null, "samples": 1, "hardware": true, "stamps": {stamps}, "script": "crates/hbr-graph/examples/scale_graphs.rs", "source": "test"}}"#
        )
    };

    // Under budget: the recorded row passes.
    let root = synthetic_repo("hm122-a2-pass", budget_toml, &[row(803_180_544.0)]);
    let report = xtask::bench::bench_slo(&root).expect("the budget evaluates");
    assert!(
        !report.blocks_ci(),
        "the recorded row stays within the budget: {report:?}"
    );

    // Beyond the ceiling: the same gate fails closed.
    let root = synthetic_repo("hm122-a2-fail", budget_toml, &[row(2_000_000_000.0)]);
    let report = xtask::bench::bench_slo(&root).expect("the budget evaluates");
    assert!(
        report.blocks_ci(),
        "the exceeded budget blocks the gate: {report:?}"
    );
}
