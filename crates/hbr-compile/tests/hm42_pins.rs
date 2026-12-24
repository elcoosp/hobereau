//! HM-42 slice-1 acceptance pins: the real scan schema, the five module
//! kinds, the clang PCM actions and the cross-target module table.
//!
//! Plan pins (milestones/HM-42.md, quoted verbatim in the tests below):
//! - A1 "A header edit invalidates exactly the dependent PCMs and translation units."
//!   (slice 1 pins the PCM half; the translation-unit half rides slice 3)
//! - A2 "The module scan graph is topologically scheduled; a dependency cycle yields an HBR diagnostic."
//! - A3 "Two targets importing the same SDK module share one PCM action and key."
//!   (slice 1 pins the sharing mechanism over scan-visible modules; the
//!   SDK-probe seam for out-of-root modules rides slice 2)
//! - A4 "Explicit-module builds perform zero reads and writes in the implicit module cache (T3 trace)."
//!   rides slice 3 (T3, macOS corpus job).
//!
//! The fixtures are transcribed from the real `swift-frontend -frontend
//! -scan-dependencies` serializer (swiftlang/swift
//! `lib/DependencyScan/DependencyScanJSON.cpp`, SWIFTSCAN 2.4): the
//! `modules` array carries kind-id objects (`{"swift": name}` /
//! `{"swiftPrebuiltExternal": name}` / `{"clang": name}`) alternating with
//! description objects, and `directDependencies` entries are kind-id
//! objects again. Slice 1's flags replay swift-driver's
//! `ExplicitDependencyBuildPlanner.swift`: `-disable-implicit-swift-modules`,
//! `-Xcc -fno-implicit-modules`, `-Xcc -fno-implicit-module-maps`.

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::sync::Arc;

use hbr_compile::{
    CompileConfig, ModuleBuildAction, ModuleScanGraph, ScanModuleKind, module_actions,
    parse_scan_dependencies, swift_module_actions,
};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
/// The clang module-map and header fixtures of the shared clang module.
const SHARED_MAP: &str = "Include/shared_core/module.modulemap";
const SHARED_HEADER: &str = "Include/shared_core/shared.h";
const SOLO_HEADER: &str = "Include/solo_core/solo.h";

/// One target's scan output in the REAL serializer shape: the swift module
/// `app` imports the swift `util`, the clang `shared_core` and the
/// prebuilt-external `ExtKit` (whose interface file is repo-internal).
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
      "details": {
        "swift": { "moduleInterfacePath": "build/app/app.swiftmodule" }
      }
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
          "commandLine": [
            "clang", "-cc1", "-emit-pcm", "-fmodule-name=shared_core",
            "-fmodule-map-file=Include/shared_core/module.modulemap"
          ]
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

/// A second target importing the SAME clang module `shared_core` (A3).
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
          "commandLine": [
            "clang", "-cc1", "-emit-pcm", "-fmodule-name=shared_core",
            "-fmodule-map-file=Include/shared_core/module.modulemap"
          ]
        }
      }
    }
  ]
}"#;

/// The plan's five module kinds verbatim: "swift, swiftPrebuiltExternal,
/// clang, swiftPlaceholder, swiftSource" (HM-42 Scope in).
#[test]
fn the_scan_graph_models_the_five_module_kinds() {
    let json = r#"{
      "mainModuleName": "m",
      "modules": [
        { "swift": "a" },
        { "modulePath": "build/a/a.swiftmodule", "sourceFiles": ["a.swift"], "details": { "swift": {} } },
        { "swiftPrebuiltExternal": "b" },
        { "modulePath": "Vendor/b.swiftmodule", "details": { "swiftPrebuiltExternal": {} } },
        { "clang": "c" },
        { "sourceFiles": ["c.h"], "details": { "clang": { "moduleMapPath": "c.modulemap", "commandLine": ["clang"] } } },
        { "swiftPlaceholder": "d" },
        { "modulePath": "", "details": { "swiftPlaceholder": {} } },
        { "swiftSource": "e" },
        { "sourceFiles": ["e.swift"], "details": { "swiftSource": {} } }
      ]
    }"#;
    let graph = parse_scan_dependencies(json).expect("real-schema JSON parses");
    assert_eq!(graph.len(), 5, "all five modules land in the graph");
    assert_eq!(graph.get("a").expect("a").kind, ScanModuleKind::Swift);
    assert_eq!(
        graph.get("b").expect("b").kind,
        ScanModuleKind::SwiftPrebuiltExternal
    );
    assert_eq!(
        graph.get("b").expect("b").module_path.as_deref(),
        Some("Vendor/b.swiftmodule"),
        "the prebuilt interface path is kept for digest keying"
    );
    assert_eq!(graph.get("c").expect("c").kind, ScanModuleKind::Clang);
    assert_eq!(
        graph.get("c").expect("c").module_map_path.as_deref(),
        Some("c.modulemap"),
        "the clang module map is kept for the PCM key inputs"
    );
    assert_eq!(
        graph.get("c").expect("c").command_line,
        vec!["clang".to_owned()],
        "the recorded clang command line is kept for the PCM argv"
    );
    assert_eq!(
        graph.get("d").expect("d").kind,
        ScanModuleKind::SwiftPlaceholder
    );
    assert_eq!(graph.get("e").expect("e").kind, ScanModuleKind::SwiftSource);
    // The graph round-trips through the canonical payload (ScanAction's
    // CAS form), kinds included.
    let restored = ModuleScanGraph::from_payload(graph.to_payload().as_bytes())
        .expect("the payload re-parses");
    assert_eq!(restored, graph, "payload round-trip preserves kinds");
}

/// The heritage (v1-heritage `name`/`sourceFiles`/`dependsOn`) schema keeps
/// parsing, with the kind defaulting to `swift` — the v1 pins stay green.
#[test]
fn the_heritage_scan_schema_still_parses_as_swift() {
    let graph = parse_scan_dependencies(
        r#"{"modules": [{"name": "a", "sourceFiles": ["a.swift"], "dependsOn": ["b"]}]}"#,
    )
    .expect("heritage JSON parses");
    assert_eq!(graph.get("a").expect("a").kind, ScanModuleKind::Swift);
    assert_eq!(graph.get("a").expect("a").depends_on, vec!["b".to_owned()]);
}

/// An unknown module-kind label fails closed (the plan's risk row:
/// "Scan JSON schema shifts across Swift versions | capability probe and
/// fixtures per toolchain").
#[test]
fn an_unknown_module_kind_fails_closed() {
    let json = r#"{
      "modules": [
        { "swiftMacroHost": "x" },
        { "modulePath": "", "details": {} }
      ]
    }"#;
    let error = parse_scan_dependencies(json).expect_err("unknown kind refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0615");
    assert!(
        error.diagnostic().message().contains("swiftMacroHost"),
        "the diagnostic names the offending label: {}",
        error.diagnostic().message()
    );
}

/// A2: "The module scan graph is topologically scheduled; a dependency
/// cycle yields an HBR diagnostic." — over the REAL schema with mixed
/// kinds: the clang PCM action precedes the swift module that imports it.
#[test]
fn a2_mixed_kind_graphs_are_topologically_scheduled() {
    let root = common::scratch("a2-mixed");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let config = config_with_files(&root);

    let graph = parse_scan_dependencies(APP_JSON).expect("scan JSON parses");
    let waves = graph.waves().expect("a DAG waves");
    assert_eq!(
        waves,
        vec![
            vec![
                "ExtKit".to_owned(),
                "shared_core".to_owned(),
                "util".to_owned(),
            ],
            vec!["app".to_owned()],
        ],
        "deps before dependents, name-sorted within a wave (A2)"
    );

    let actions = module_actions(&config, &[&graph]).expect("module actions build");
    let ids: Vec<String> = actions.iter().map(|a| a.id().as_str().to_owned()).collect();
    assert_eq!(
        ids,
        vec!["module:shared_core", "module:util", "module:app"],
        "wave order, buildable modules only (the prebuilt external has no action)"
    );

    // The swift module loads the clang PCM via `-Xcc -fmodule-file=` and
    // the prebuilt external via `-fmodule-file=`; the argv carries
    // swift-driver's explicit-module triple.
    let app = actions
        .last()
        .expect("app is last")
        .as_swift()
        .expect("swift");
    let text = app.argv().join("\u{1f}");
    assert!(
        app.argv()
            .windows(2)
            .any(|w| w[0] == "-Xcc"
                && w[1] == "-fmodule-file=shared_core=build/modules/shared_core.pcm"),
        "the clang PCM rides -Xcc -fmodule-file=: {text}"
    );
    assert!(
        app.argv()
            .iter()
            .any(|a| a == "-fmodule-file=ExtKit=Vendor/ExtKit/ExtKit.swiftmodule"),
        "the prebuilt external rides -fmodule-file=<name>=<path>: {text}"
    );
    for flag in [
        "-disable-implicit-swift-modules",
        "-Xcc",
        "-fno-implicit-modules",
        "-Xcc",
        "-fno-implicit-module-maps",
    ] {
        assert!(
            app.argv().iter().any(|a| a == flag),
            "the explicit-module triple carries {flag}: {text}"
        );
    }

    // A dependency cycle still yields HBR-0605 over the real schema.
    let cyclic = r#"{
      "mainModuleName": "m",
      "modules": [
        { "swift": "a" },
        { "sourceFiles": ["a.swift"], "directDependencies": [{ "swift": "b" }], "details": { "swift": {} } },
        { "swift": "b" },
        { "sourceFiles": ["b.swift"], "directDependencies": [{ "swift": "a" }], "details": { "swift": {} } }
      ]
    }"#;
    let graph = parse_scan_dependencies(cyclic).expect("the JSON itself parses");
    let error = graph.waves().expect_err("a cycle is a hard error");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0605");
    assert!(
        error.diagnostic().message().contains("a -> b -> a"),
        "the diagnostic renders the cycle path: {}",
        error.diagnostic().message()
    );
}

/// A1: "A header edit invalidates exactly the dependent PCMs and
/// translation units." — the PCM half (slice 1): a header edit moves the
/// owning PCM's key and its dependents, and moves NOTHING else.
#[test]
fn a1_a_header_edit_invalidates_exactly_the_dependent_pcms() {
    let root = common::scratch("a1-pcm");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, SOLO_HEADER, "int solo;\n");
    exec::put(
        &root,
        "Include/solo_core/module.modulemap",
        "module solo_core { header \"solo.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let config = config_with_files(&root);

    // `solo_core` is a clang module with no dependents in the graph: its
    // kind-id + description pair rides after the shared_core pair.
    let solo_pair = r#"    { "clang": "solo_core" },
    {
      "modulePath": "",
      "sourceFiles": ["Include/solo_core/solo.h"],
      "directDependencies": [],
      "details": {
        "clang": {
          "moduleMapPath": "Include/solo_core/module.modulemap",
          "commandLine": ["clang", "-cc1", "-emit-pcm", "-fmodule-name=solo_core", "-fmodule-map-file=Include/solo_core/module.modulemap"]
        }
      }
    },
    { "clang": "shared_core" },
    {
      "modulePath": "","#;
    let solo_json = APP_JSON.replace(
        "    { \"clang\": \"shared_core\" },\n    {\n      \"modulePath\": \"\",",
        solo_pair,
    );
    let graph = parse_scan_dependencies(&solo_json).expect("scan JSON parses");
    let key_of = |config: &CompileConfig| -> std::collections::BTreeMap<String, String> {
        module_actions(config, &[&graph])
            .expect("actions build")
            .into_iter()
            .map(|a| (a.id().as_str().to_owned(), a.key().to_string()))
            .collect()
    };
    let before = key_of(&config);

    // The header edit: shared.h changes.
    exec::put(&root, SHARED_HEADER, "int shared = 2;\n");
    let after = key_of(&config);

    assert_ne!(
        before["module:shared_core"], after["module:shared_core"],
        "the edited header's PCM key moves"
    );
    assert_ne!(
        before["module:app"], after["module:app"],
        "the dependent module's key moves (its own sources are unchanged)"
    );
    assert_eq!(
        before["module:solo_core"], after["module:solo_core"],
        "an unrelated PCM's key does NOT move (A1: exactly the dependents)"
    );
    assert_eq!(
        before["module:util"], after["module:util"],
        "an unrelated swift module's key does NOT move"
    );
    // The prebuilt external has no build action at all (its interface
    // digest rides the importer's key) — there is no `module:ExtKit` key
    // to move, which is the stronger reading of "exactly the dependents".
}

/// A3: "Two targets importing the same SDK module share one PCM action and
/// key." — the sharing mechanism (slice 1, scan-visible modules): the
/// module table builds ONE `module:shared_core` action for both targets,
/// both swift modules depend on it, and its key is identical to the one
/// built from either target alone. The SDK-probe seam for out-of-root
/// modules rides slice 2.
#[test]
fn a3_two_targets_share_one_pcm_action_and_key() {
    let root = common::scratch("a3-dedup");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/app2/main.swift", "let main2 = 2\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let config = config_with_files(&root);

    let g1 = parse_scan_dependencies(APP_JSON).expect("target 1 parses");
    let g2 = parse_scan_dependencies(APP2_JSON).expect("target 2 parses");
    let merged = module_actions(&config, &[&g1, &g2]).expect("merged actions build");

    let pcm_actions: Vec<&ModuleBuildAction> = merged
        .iter()
        .filter(|a| a.id().as_str() == "module:shared_core")
        .collect();
    assert_eq!(
        pcm_actions.len(),
        1,
        "exactly ONE pcm action exists across the two targets (A3)"
    );
    let pcm = merged
        .iter()
        .find(|a| a.id().as_str() == "module:shared_core")
        .and_then(ModuleBuildAction::as_pcm)
        .expect("the shared action is a clang PCM action");
    assert!(
        pcm.argv().windows(2).any(|w| w[0] == "-emit-pcm"),
        "the PCM argv replays the recorded clang command line"
    );

    let depends_on_pcm = |name: &str| -> bool {
        merged
            .iter()
            .find(|a| a.id().as_str() == format!("module:{name}"))
            .expect("module action exists")
            .deps()
            .iter()
            .any(|d| d.as_str() == "module:shared_core")
    };
    assert!(
        depends_on_pcm("app"),
        "target 1's module depends on the shared PCM"
    );
    assert!(
        depends_on_pcm("app2"),
        "target 2's module depends on the shared PCM"
    );

    // The shared action's key equals the one built from a single target.
    let alone = module_actions(&config, &[&g1])
        .expect("single-target actions build")
        .into_iter()
        .find(|a| a.id().as_str() == "module:shared_core")
        .expect("the shared module exists alone")
        .key();
    let shared = merged
        .iter()
        .find(|a| a.id().as_str() == "module:shared_core")
        .expect("the shared module exists merged")
        .key();
    assert_eq!(
        alone.to_string(),
        shared.to_string(),
        "the shared PCM action's key is target-independent (A3: one action and key)"
    );
}

/// Two targets defining the SAME module name with different sources
/// conflict: the module table refuses the whole run (fail closed).
#[test]
fn conflicting_module_definitions_fail_closed() {
    let root = common::scratch("a3-conflict");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/app2/main.swift", "let main2 = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    let config = config_with_files(&root);

    let g1 = parse_scan_dependencies(APP_JSON).expect("target 1 parses");
    // Target 2 scans `shared_core` with a DIFFERENT header set.
    let g2 = parse_scan_dependencies(&APP2_JSON.replace(
        "\"sourceFiles\": [\"Include/shared_core/shared.h\"]",
        "\"sourceFiles\": [\"Include/shared_core/other.h\"]",
    ))
    .expect("target 2 parses");
    let error = module_actions(&config, &[&g1, &g2]).expect_err("conflicting definitions refuse");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0616");
    assert!(
        error.diagnostic().message().contains("shared_core"),
        "the diagnostic names the conflicting module: {}",
        error.diagnostic().message()
    );
}

/// The legacy swift-only builder refuses mixed graphs with a typed
/// diagnostic (use `module_actions`); all-swift graphs behave as before.
#[test]
fn swift_module_actions_refuses_mixed_graphs() {
    let root = common::scratch("legacy-mixed");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let config = config_with_files(&root);

    let mixed = parse_scan_dependencies(APP_JSON).expect("parses");
    let error = swift_module_actions(&config, &mixed)
        .expect_err("the swift-only builder refuses clang modules");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0614");

    let all_swift = parse_scan_dependencies(
        r#"{
          "modules": [
            { "swift": "a" },
            { "sourceFiles": ["Sources/app/main.swift"], "directDependencies": [], "details": { "swift": {} } }
          ]
        }"#,
    )
    .expect("parses");
    let actions = swift_module_actions(&config, &all_swift).expect("all-swift builds");
    assert_eq!(actions.len(), 1, "the legacy surface keeps its shape");
}

/// A clang module scan entry without a recorded command line refuses
/// (the PCM build replays the scanner-recorded command line; synthesizing
/// one would invent tool behavior).
#[test]
fn clang_module_without_command_line_fails_closed() {
    let json = APP_JSON.replace(
        r#""commandLine": [
            "clang", "-cc1", "-emit-pcm", "-fmodule-name=shared_core",
            "-fmodule-map-file=Include/shared_core/module.modulemap"
          ]"#,
        r#""commandLine": []"#,
    );
    let root = common::scratch("pcm-no-cli");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    let config = config_with_files(&root);
    let graph = parse_scan_dependencies(&json).expect("parses");
    let error = module_actions(&config, &[&graph]).expect_err("no command line refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0617");
}

/// The end-to-end behavior through the real seam: the merged mixed-kind
/// actions run through the §5.3 scheduler over the §5.4 `ToolDriver` — the
/// PCM runs before its dependents, every action produces its output and a
/// second identical build short-circuits on the cache.
#[test]
fn the_scheduler_runs_mixed_module_actions_end_to_end() {
    use hbr_cas::{ActionCache, CasStore};
    use hbr_events::{BuildId, Journal};
    use hbr_graph::{ActionGraph, CacheProvider, CasCache, Scheduler};
    use std::sync::Arc as StdArc;

    let root = common::scratch("e2e-mixed");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let driver = StdArc::new(FakeDriver::new(vec![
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
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver,
        ..config_with_files(&root)
    };

    let graph = parse_scan_dependencies(APP_JSON).expect("scan JSON parses");
    let actions: Vec<StdArc<dyn hbr_graph::Action>> = module_actions(&config, &[&graph])
        .expect("actions build")
        .into_iter()
        .map(|a| StdArc::new(a) as StdArc<dyn hbr_graph::Action>)
        .collect();

    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let store = StdArc::new(CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: StdArc<dyn CacheProvider> = StdArc::new(CasCache::new(
        StdArc::clone(&store),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = BuildId::parse("hm42-slice1").expect("valid id");
    let journal = StdArc::new(Journal::open(&cache_dir, &build_id).expect("journal opens"));
    let mut action_graph = ActionGraph::default();
    for action in &actions {
        action_graph
            .add(StdArc::clone(action))
            .expect("module ids are unique");
    }
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let scheduler = Scheduler::new(
        StdArc::new(action_graph),
        cache_provider,
        journal,
        2,
        build_id,
        &root.join("build/tmp"),
    );
    tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(scheduler.run())
        .expect("the mixed module build runs end to end");

    // The fake tools produced every declared output: the PCM (built by the
    // clang replay argv) and both swift interfaces.
    for path in [
        "build/modules/shared_core.pcm",
        "build/util/util.swiftmodule",
        "build/app/app.swiftmodule",
    ] {
        assert!(root.join(path).is_file(), "the fake run produced {path}");
    }
}

/// The interface digest of a prebuilt external rides the dependents' keys:
/// replacing `ExtKit.swiftmodule` moves `module:app` and nothing else.
#[test]
fn prebuilt_interface_edits_move_only_the_importers() {
    let root = common::scratch("prebuilt-key");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let config = config_with_files(&root);

    let graph = parse_scan_dependencies(APP_JSON).expect("scan JSON parses");
    let key_of = |config: &CompileConfig| -> std::collections::BTreeMap<String, String> {
        module_actions(config, &[&graph])
            .expect("actions build")
            .into_iter()
            .map(|a| (a.id().as_str().to_owned(), a.key().to_string()))
            .collect()
    };
    let before = key_of(&config);

    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit v2\n");
    let after = key_of(&config);

    assert_ne!(
        before["module:app"], after["module:app"],
        "the importer's key carries the prebuilt interface digest"
    );
    assert_eq!(
        before["module:util"], after["module:util"],
        "a non-importing module's key does not move"
    );
}

/// The PCM action replays the recorded command line through the §5.4
/// `ToolDriver` seam on a direct `run` (no scheduler): the fake clang
/// step matches the recording's argv prefix and its output becomes the CAS
/// payload.
#[test]
fn pcm_action_replays_the_recorded_command_line_on_run() {
    use hbr_graph::Action;

    let root = common::scratch("pcm-direct-run");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, SHARED_HEADER, "int shared;\n");
    exec::put(
        &root,
        SHARED_MAP,
        "module shared_core { header \"shared.h\" }\n",
    );
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new())).creates(
            "build/modules/shared_core.pcm",
            b"pcm(shared_core)".to_vec(),
        ),
    ]));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver,
        ..config_with_files(&root)
    };
    let graph = parse_scan_dependencies(APP_JSON).expect("scan JSON parses");
    let actions = module_actions(&config, &[&graph]).expect("actions build");
    let pcm = actions
        .iter()
        .find(|a| a.id().as_str() == "module:shared_core")
        .and_then(ModuleBuildAction::as_pcm)
        .expect("the shared module is a clang PCM action");
    let output = pcm.run(&exec::exec_ctx(&root)).expect("the PCM runs");
    assert_eq!(
        output.payload, b"pcm(shared_core)",
        "the CAS payload is the PCM"
    );
    assert!(
        pcm.argv().windows(2).any(|w| w[0] == "-o"),
        "the replayed argv -o\"s the deterministic PCM path"
    );
}

/// A `CompileConfig` whose root carries every fixture file the real-schema
/// tests digest (the digests are taken at plan time, HM-04 `StatCache`).
fn config_with_files(root: &std::path::Path) -> CompileConfig {
    common::config(root, Arc::new(FakeDriver::new(Vec::new())))
}
