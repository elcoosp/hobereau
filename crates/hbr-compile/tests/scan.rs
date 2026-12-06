//! HM-09 explicit-module scan contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pins:
//! - A2: "The module scan graph is topologically scheduled; a dependency
//!   cycle yields an HBR diagnostic."
//! - Also: the scan action's zero-real-tool operation through the §5.4
//!   `ToolDriver` seam and the module-action key-chain propagation
//!   ("`-explicit-swift-module-map-file`, `-Xcc -fmodule-file=`").

mod common;

use std::sync::Arc;

use hbr_compile::{ModuleScanGraph, parse_scan_dependencies, scan_action, swift_module_actions};
use hbr_fixtures::{FakeDriver, ScriptStep, ToolResponse};
use hbr_graph::Action as _;

/// The scan-dependencies JSON for a three-module chain plus an external
/// (SDK) module reference.
const CHAIN_JSON: &str = r#"{
  "modules": [
    {
      "name": "app",
      "sourceFiles": ["Sources/app/main.swift", "Sources/app/app.swift"],
      "dependsOn": ["util", "Foundation"]
    },
    {
      "name": "util",
      "sourceFiles": ["Sources/util/util.swift"],
      "dependsOn": ["core"]
    },
    {
      "name": "core",
      "sourceFiles": ["Sources/core/core.swift"],
      "dependsOn": ["Foundation"]
    }
  ]
}"#;

#[test]
fn a2_scan_graph_is_topologically_scheduled() {
    let graph = parse_scan_dependencies(CHAIN_JSON).expect("scan JSON parses");
    let waves = graph.waves().expect("a DAG waves");
    assert_eq!(
        waves,
        vec![
            vec!["core".to_owned()],
            vec!["util".to_owned()],
            vec!["app".to_owned()],
        ],
        "deps before dependents, one module per wave here (A2)"
    );

    // Module actions inherit the scan scheduling: each action's deps() are
    // exactly its scan-graph dependencies (external SDK modules excluded).
    let root = common::scratch("a2-wiring");
    common::put(&root, "Sources/core/core.swift", "let core = 1\n");
    common::put(&root, "Sources/util/util.swift", "let util = 2\n");
    common::put(&root, "Sources/app/main.swift", "let main = 3\n");
    common::put(&root, "Sources/app/app.swift", "let app = 4\n");
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let actions = swift_module_actions(&config, &graph).expect("module actions build");

    let deps_of = |name: &str| -> Vec<String> {
        let id = format!("module:{name}");
        actions
            .iter()
            .find(|a| a.id().as_str() == id)
            .expect("module action exists")
            .deps()
            .iter()
            .map(|d| d.as_str().to_owned())
            .collect()
    };
    assert!(deps_of("core").is_empty(), "core has no internal deps");
    assert_eq!(deps_of("util"), vec!["module:core".to_owned()]);
    assert_eq!(
        deps_of("app"),
        vec!["module:util".to_owned()],
        "external Foundation is not scheduled"
    );

    // The actions come back in wave order, so scheduling them as listed is
    // the topological order (A2).
    let ids: Vec<String> = actions.iter().map(|a| a.id().as_str().to_owned()).collect();
    assert_eq!(ids, vec!["module:core", "module:util", "module:app"]);

    // The §5.5-style explicit-module flags ride the argv of dependents.
    let app = actions
        .iter()
        .find(|a| a.id().as_str() == "module:app")
        .expect("app action");
    let argv_text = app.argv().join("\u{1f}");
    assert!(
        app.argv()
            .windows(2)
            .any(|w| w[0] == "-Xcc" && w[1].starts_with("-fmodule-file=util=")),
        "app imports util via -Xcc -fmodule-file= (plan §12 HM-09): {argv_text}"
    );
    assert!(
        app.argv()
            .windows(2)
            .any(|w| w[0] == "-explicit-swift-module-map-file"),
        "app carries -explicit-swift-module-map-file"
    );
}

#[test]
fn a2_dependency_cycle_yields_an_hbr_diagnostic() {
    let cyclic = r#"{
      "modules": [
        { "name": "app", "sourceFiles": ["a.swift"], "dependsOn": ["util"] },
        { "name": "util", "sourceFiles": ["u.swift"], "dependsOn": ["core"] },
        { "name": "core", "sourceFiles": ["c.swift"], "dependsOn": ["app"] }
      ]
    }"#;
    let graph = parse_scan_dependencies(cyclic).expect("the JSON itself parses");
    let error = graph.waves().expect_err("a cycle is a hard error");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0605");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("app -> util -> core -> app"),
        "the diagnostic renders the cycle path: {}",
        error.diagnostic().message()
    );

    // swift_module_actions refuses the same graph up front.
    let root = common::scratch("a2-cycle");
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let Err(error) = swift_module_actions(&config, &graph) else {
        panic!("cyclic graph is refused")
    };
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0605");
}

#[test]
fn scan_output_schema_violations_fail_closed() {
    for (json, why) in [
        ("not json", "unparseable output"),
        (r#"{"modules": [{"sourceFiles": []}]}"#, "missing name"),
        (
            r#"{"modules": [{"name": "a", "sourceFiles": [], "dependsOn": []},
                            {"name": "a", "sourceFiles": [], "dependsOn": []}]}"#,
            "duplicate module name",
        ),
    ] {
        let error = parse_scan_dependencies(json).expect_err(why);
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0604", "{why}");
    }
}

#[test]
fn scan_action_runs_through_the_tool_driver_and_keys_on_sources() {
    let root = common::scratch("scan-action");
    common::put(&root, "Sources/app/main.swift", "let main = 1\n");
    let driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["swift-frontend", "-frontend", "-scan-dependencies"],
        ToolResponse {
            exit: 0,
            stdout: CHAIN_JSON.as_bytes().to_vec(),
            stderr: Vec::new(),

            ..Default::default()
        },
    )]));
    let config = common::config(&root, Arc::clone(&driver));
    let action = scan_action(&config, "app", &["Sources/app/main.swift"]).expect("action");
    let ctx = common::exec_ctx(&root);

    let output = action.run(&ctx).expect("fake scan succeeds");
    let graph = ModuleScanGraph::from_payload(&output.payload).expect("the payload re-parses");
    assert_eq!(graph.names(), vec!["app", "core", "util"], "sorted names");
    assert_eq!(
        graph.get("app").expect("app node").depends_on,
        vec!["Foundation".to_owned(), "util".to_owned()],
        "dependsOn is normalized sorted"
    );

    // The scan output is invalid → HBR-0604 from run (fail closed).
    let bad_driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["swift-frontend", "-frontend", "-scan-dependencies"],
        ToolResponse {
            exit: 0,
            stdout: b"garbage".to_vec(),
            stderr: Vec::new(),

            ..Default::default()
        },
    )]));
    let bad_config = common::config(&root, Arc::clone(&bad_driver));
    let bad = scan_action(&bad_config, "app", &["Sources/app/main.swift"]).expect("action");
    let diagnostic = bad.run(&ctx).expect_err("garbage scan output fails");
    assert_eq!(diagnostic.code().to_string(), "HBR-0604");

    // The scan key covers the scanned sources: an edit changes it.
    let before = action.key().to_string();
    common::put(&root, "Sources/app/main.swift", "let main = 2\n");
    let edited = scan_action(&config, "app", &["Sources/app/main.swift"]).expect("action");
    assert_ne!(before, edited.key().to_string());
}

#[test]
fn module_action_keys_propagate_dependency_changes() {
    let graph = parse_scan_dependencies(CHAIN_JSON).expect("scan JSON parses");
    let root = common::scratch("a2-propagation");
    common::put(&root, "Sources/core/core.swift", "let core = 1\n");
    common::put(&root, "Sources/util/util.swift", "let util = 2\n");
    common::put(&root, "Sources/app/main.swift", "let main = 3\n");
    common::put(&root, "Sources/app/app.swift", "let app = 4\n");
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));

    let key_of = |name: &str| -> String {
        let actions = swift_module_actions(&config, &graph).expect("module actions build");
        actions
            .iter()
            .find(|a| a.id().as_str() == format!("module:{name}"))
            .expect("action exists")
            .key()
            .to_string()
    };

    let app_before = key_of("app");
    let core_before = key_of("core");

    // A body-only edit in core leaves core's own sources of `app` intact —
    // but app's key must still move, because it carries the dependency keys
    // (the pre-run propagation stand-in for dependency output digests).
    common::put(&root, "Sources/core/core.swift", "let core = 99\n");
    assert_ne!(key_of("core"), core_before, "core's own key changes");
    assert_ne!(
        key_of("app"),
        app_before,
        "the dependent module's key propagates the dependency change"
    );
}
