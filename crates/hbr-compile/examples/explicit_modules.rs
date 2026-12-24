//! HM-42 slices 1+2 — the explicit-module pipeline over the REAL scan
//! schema: two targets' `swift-frontend -frontend -scan-dependencies`
//! outputs (the kind-id pair shape of swift's `DependencyScanJSON.cpp`)
//! merge into one module table — one action per module name, so both
//! targets share the clang module's PCM action and key (A3) — schedule
//! topologically (A2) and run end-to-end over the §5.4 `ToolDriver` seam
//! (fake tools, zero real invocations on Linux). Slice 2 adds the `@sdk`
//! seam (SDK-external modules resolved through the probed hbr-toolchain
//! SDK) and the HM-41 dynamic expansion: the workspace scan is an
//! expansion point that absorbs the module batch into the live graph.
//!
//! Run: `cargo run -p hbr-compile --example explicit_modules`

use std::path::Path;
use std::sync::Arc;

use hbr_cas::{ActionCache, CasStore};
use hbr_compile::{
    CompileConfig, ModuleBuildAction, ModuleScanGraph, WorkspaceScanAction, module_actions,
    parse_scan_dependencies, resolve_sdk_externals,
};
use hbr_events::{BuildId, Journal};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{Action, ActionGraph, CacheProvider, CasCache, Scheduler};

/// Target one's scan output: the swift `app` imports the swift `util`, the
/// clang `shared_core` and the prebuilt-external `ExtKit`.
const APP_JSON: &str = r#"{
  "mainModuleName": "app",
  "modules": [
    { "swift": "app" },
    {
      "modulePath": "build/app/app.swiftmodule",
      "sourceFiles": ["Sources/app/main.swift"],
      "directDependencies": [
        { "swift": "util" },
        { "clang": "shared_core" },
        { "swiftPrebuiltExternal": "ExtKit" }
      ],
      "details": { "swift": {} }
    },
    { "swift": "util" },
    {
      "modulePath": "build/util/util.swiftmodule",
      "sourceFiles": ["Sources/util/util.swift"],
      "directDependencies": [],
      "details": { "swift": {} }
    },
    { "clang": "shared_core" },
    {
      "modulePath": "",
      "sourceFiles": ["Include/shared_core/shared.h"],
      "directDependencies": [],
      "details": {
        "clang": {
          "moduleMapPath": "Include/shared_core/module.modulemap",
          "commandLine": ["clang", "-cc1", "-emit-pcm", "-fmodule-name=shared_core", "-fmodule-map-file=Include/shared_core/module.modulemap"]
        }
      }
    },
    { "swiftPrebuiltExternal": "ExtKit" },
    {
      "modulePath": "Vendor/ExtKit/ExtKit.swiftmodule",
      "directDependencies": [],
      "details": { "swiftPrebuiltExternal": {} }
    }
  ]
}"#;

/// Target two's scan output: it imports the SAME clang `shared_core` — the
/// module table gives both targets one PCM action and key (A3).
const APP2_JSON: &str = r#"{
  "mainModuleName": "app2",
  "modules": [
    { "swift": "app2" },
    {
      "modulePath": "build/app2/app2.swiftmodule",
      "sourceFiles": ["Sources/app2/main.swift"],
      "directDependencies": [{ "clang": "shared_core" }],
      "details": { "swift": {} }
    },
    { "clang": "shared_core" },
    {
      "modulePath": "",
      "sourceFiles": ["Include/shared_core/shared.h"],
      "directDependencies": [],
      "details": {
        "clang": {
          "moduleMapPath": "Include/shared_core/module.modulemap",
          "commandLine": ["clang", "-cc1", "-emit-pcm", "-fmodule-name=shared_core", "-fmodule-map-file=Include/shared_core/module.modulemap"]
        }
      }
    }
  ]
}"#;

/// A cyclic scan output: the module table refuses it up front (A2).
const CYCLIC_JSON: &str = r#"{
  "mainModuleName": "bad",
  "modules": [
    { "swift": "a" },
    { "sourceFiles": ["a.swift"], "directDependencies": [{ "swift": "b" }], "details": { "swift": {} } },
    { "swift": "b" },
    { "sourceFiles": ["b.swift"], "directDependencies": [{ "swift": "a" }], "details": { "swift": {} } }
  ]
}"#;

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-compile-explicit-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("scratch root");
    put(&root, "Sources/app/main.swift", "let app = 1\n");
    put(&root, "Sources/app2/main.swift", "let app2 = 2\n");
    put(&root, "Sources/util/util.swift", "let util = 3\n");
    put(&root, "Include/shared_core/shared.h", "int shared;\n");
    put(
        &root,
        "Include/shared_core/module.modulemap",
        "module shared_core { header \"shared.h\" }\n",
    );
    put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");

    // The fake tools: the PCM build replays the recorded clang command
    // line, the swift modules build their interfaces.
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new())).creates(
            "build/modules/shared_core.pcm",
            b"pcm(shared_core)".to_vec(),
        ),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "util"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/util/util.swiftmodule", b"pcm(util)".to_vec()),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "app"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/app/app.swiftmodule", b"pcm(app)".to_vec()),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "app2"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/app2/app2.swiftmodule", b"pcm(app2)".to_vec()),
    ]));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        root: root.clone(),
        driver,
        toolchain_fingerprint: "example-toolchain".to_owned(),
        sdk_fingerprint: Some("example-sdk".to_owned()),
        sdk_root: None,
        sdk: None,
        settings_stack: None,
        toolchain_plugins: Vec::new(),
        link_backend: hbr_compile::LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
    };

    // The module table: merge both targets, schedule the merged graph,
    // build one action per module name (A3: the shared PCM appears once).
    let g1 = parse_scan_dependencies(APP_JSON).expect("target 1 parses");
    let g2 = parse_scan_dependencies(APP2_JSON).expect("target 2 parses");
    let actions = module_actions(&config, &[&g1, &g2]).expect("module actions build");
    println!("merged module table (wave order, one action per module):");
    for action in &actions {
        let deps: Vec<&str> = action
            .deps()
            .iter()
            .map(hbr_graph::ActionId::as_str)
            .collect();
        let kind = match action {
            ModuleBuildAction::Swift(_) => "swiftc -emit-module".to_owned(),
            ModuleBuildAction::Pcm(pcm) => format!("clang replay: {}", pcm.argv().join(" ")),
        };
        println!("  {} [{}] deps={deps:?}", action.id(), kind);
    }
    let shared_count = actions
        .iter()
        .filter(|a| a.id().as_str() == "module:shared_core")
        .count();
    println!("A3: module:shared_core appears {shared_count} time for two targets");

    // A2: a cycle refuses before anything executes.
    let cyclic = parse_scan_dependencies(CYCLIC_JSON).expect("the JSON itself parses");
    match cyclic.waves() {
        Err(error) => println!("A2: the cycle refuses: {}", error.diagnostic().message()),
        Ok(_) => unreachable!("the fixture is cyclic"),
    }

    // End-to-end: the merged actions run through the §5.3 scheduler; a
    // second identical build short-circuits on the cache.
    let run_actions: Vec<Arc<dyn Action>> = actions
        .iter()
        .map(|action| Arc::new(action.clone()) as Arc<dyn Action>)
        .collect();
    let first = schedule(&root, &run_actions);
    println!("first build: {first}");
    let second = schedule(&root, &run_actions);
    println!("second build (no changes): {second}");

    sdk_demo(&root, &config);
    dynamic_demo(&root, &config);

    let _ = std::fs::remove_dir_all(&root);
}

fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dir");
    std::fs::write(&path, text).expect("fixture file");
}

fn schedule(root: &Path, actions: &[Arc<dyn Action>]) -> String {
    let cache = root.join("cache");
    let store = Arc::new(CasStore::open(&cache).expect("the CAS opens"));
    let cache_provider: Arc<dyn CacheProvider> = Arc::new(CasCache::new(
        Arc::clone(&store),
        ActionCache::open(&cache).expect("the action cache opens"),
    ));
    let build_id = BuildId::parse("explicit-modules-example").expect("valid id");
    let journal = Arc::new(Journal::open(&cache, &build_id).expect("the journal opens"));
    let mut graph = ActionGraph::default();
    for action in actions {
        graph.add(Arc::clone(action)).expect("ids are unique");
    }
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let scheduler = Scheduler::new(
        Arc::new(graph),
        cache_provider,
        journal,
        2,
        build_id,
        &root.join("build/tmp"),
    );
    let report = tokio::runtime::Runtime::new()
        .expect("the tokio runtime starts")
        .block_on(scheduler.run())
        .expect("the example graph is valid");
    format!(
        "ran={} cached={} skipped={} failed={}",
        report.ran, report.cached, report.skipped, report.failed
    )
}

/// One dynamic pass over a fresh [`WorkspaceScanAction`]: the scheduler
/// runs the scan expansion point and absorbs the module batch.
fn schedule_one(root: &Path, scan: Arc<dyn Action>) -> hbr_graph::RunReport {
    let cache = root.join("cache");
    let store = Arc::new(CasStore::open(&cache).expect("the CAS opens"));
    let cache_provider: Arc<dyn CacheProvider> = Arc::new(CasCache::new(
        Arc::clone(&store),
        ActionCache::open(&cache).expect("the action cache opens"),
    ));
    let build_id = BuildId::parse("explicit-modules-dynamic").expect("valid id");
    let journal = Arc::new(Journal::open(&cache, &build_id).expect("the journal opens"));
    let mut graph = ActionGraph::default();
    graph.add(scan).expect("the scan id is unique");
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let scheduler = Scheduler::new(
        Arc::new(graph),
        cache_provider,
        journal,
        2,
        build_id,
        &root.join("build/tmp"),
    );
    tokio::runtime::Runtime::new()
        .expect("the tokio runtime starts")
        .block_on(scheduler.run())
        .expect("the dynamic example graph is valid")
}

/// Slice 2, the `@sdk` seam demo: an SDK-external prebuilt module (its
/// interface inside the probed SDK) resolves through hbr-toolchain — the
/// interface path rides the importers' argv, keyed by the SDK
/// fingerprint. The fixture SDK lives OUTSIDE the worktree root.
fn sdk_demo(_root: &Path, config: &CompileConfig) {
    let sdk_root =
        std::env::temp_dir().join(format!("hbr-compile-example-sdk-{}", std::process::id()));
    std::fs::create_dir_all(sdk_root.join("System/Library")).expect("sdk root");
    std::fs::write(
        sdk_root.join("SDKSettings.json"),
        br#"{"CanonicalName": "macosx15.0", "Version": "15.0"}"#,
    )
    .expect("sdk settings");
    let sdk = hbr_toolchain::Sdk::open("MacOSX", &sdk_root);
    let sdk_json = format!(
        r#"{{ "mainModuleName": "sdkapp",
          "modules": [
            {{ "swift": "sdkapp" }},
            {{
              "modulePath": "build/sdkapp/sdkapp.swiftmodule",
              "sourceFiles": ["Sources/app/main.swift"],
              "directDependencies": [{{ "swiftPrebuiltExternal": "ExtKit" }}],
              "details": {{ "swift": {{}} }}
            }},
            {{ "swiftPrebuiltExternal": "ExtKit" }},
            {{
              "modulePath": "{}/System/Library/ExtKit.swiftmodule",
              "directDependencies": [],
              "details": {{ "swiftPrebuiltExternal": {{}} }}
            }}
          ] }}"#,
        sdk_root.display()
    );
    let sdk_graph = parse_scan_dependencies(&sdk_json).expect("the sdk scan parses");
    let sdk_config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        sdk_root: Some(sdk_root.clone()),
        sdk: Some(Arc::new(sdk)),
        ..config.clone()
    };
    let resolved = resolve_sdk_externals(&sdk_config, &sdk_graph).expect("sdk externals resolve");
    println!(
        "@sdk: ExtKit resolves to {}",
        resolved
            .resolved("ExtKit")
            .and_then(|external| external.interface.as_deref())
            .unwrap_or("<unresolved>")
    );
    let sdk_actions = module_actions(&sdk_config, &[&sdk_graph]).expect("sdk module table");
    if let Some(app) = sdk_actions
        .iter()
        .find(|a| a.id().as_str() == "module:sdkapp")
        .and_then(ModuleBuildAction::as_swift)
    {
        let flagged = app
            .argv()
            .iter()
            .any(|a| a.starts_with("-fmodule-file=ExtKit="));
        println!("@sdk: the importer argv carries the flag: {flagged}");
    }
    let _ = std::fs::remove_dir_all(&sdk_root);
}

/// Slice 2, the HM-41 dynamic expansion demo: the workspace scan is an
/// expansion point — the scheduler runs the scan, the settled scan
/// expands into the module batch, and a no-change rebuild re-derives the
/// batch with zero executions (the scan is cached by sources, flags and
/// SDK).
fn dynamic_demo(root: &Path, config: &CompileConfig) {
    let scan_driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swift-frontend"],
            ToolResponse::plain(0, APP_JSON.as_bytes().to_vec(), Vec::new()),
        ),
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new())).creates(
            "build/modules/shared_core.pcm",
            b"pcm(shared_core)".to_vec(),
        ),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "util"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/util/util.swiftmodule", b"pcm(util)".to_vec()),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "app"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/app/app.swiftmodule", b"pcm(app)".to_vec()),
    ]));
    let scan_config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver: Arc::clone(&scan_driver) as Arc<dyn hbr_exec::ToolDriver>,
        ..config.clone()
    };
    let graph: ModuleScanGraph =
        parse_scan_dependencies(APP_JSON).expect("the construction graph parses");
    for pass in ["first", "second"] {
        let scan = WorkspaceScanAction::new(
            &scan_config,
            "app",
            &["Sources/app/main.swift"],
            &["-swift-version".to_owned(), "5".to_owned()],
            graph.clone(),
        )
        .expect("the workspace scan action builds");
        let report = schedule_one(root, Arc::new(scan) as Arc<dyn Action>);
        println!(
            "dynamic ({pass}): ran={} cached={} expanded={}",
            report.ran, report.cached, report.expanded
        );
    }
}
