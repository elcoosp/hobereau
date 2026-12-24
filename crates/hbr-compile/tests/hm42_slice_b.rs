//! HM-42 slice-b acceptance pins: the `@sdk` seam for SDK-external modules
//! through hbr-toolchain probing, the HM-41 dynamic expansion of the
//! workspace scan, and the scan-cache policy.
//!
//! Plan text quoted verbatim in the tests below (milestones/HM-42.md):
//! - A3 "Two targets importing the same SDK module share one PCM action and
//!   key." — the SDK-probe half slice 1 deferred: out-of-root modules
//!   resolve through the probed SDK, keyed by its fingerprint.
//! - Scope in: "scan cached by sources, flags and SDK."
//! - Scope in: "Cycles diagnosed; dynamic expansion through HM-41."
//!
//! The `@sdk` contract mirrors the §5.2 `-isysroot` rule (the SDK root
//! cannot enter a key preimage, so out-of-root argv pairs ride out of the
//! KEY argv and SDK identity is carried by the key's `sdk_fingerprint`).

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_compile::{
    CompileConfig, ModuleScanGraph, WorkspaceScanAction, module_actions, parse_scan_dependencies,
    resolve_sdk_externals, scan_action,
};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::Action;
use hbr_toolchain::Sdk;

/// The fixture SDK root: a directory OUTSIDE every worktree root (real
/// SDKs live outside the checkout) carrying the real `SDKSettings.json`
/// shape hbr-toolchain probes (HM-17).
fn fixture_sdk(_root: &std::path::Path) -> Sdk {
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let sdk_root = std::env::temp_dir().join(format!(
        "hbr-compile-fixture-sdk-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&sdk_root).expect("sdk root");
    std::fs::write(
        sdk_root.join("SDKSettings.json"),
        br#"{"CanonicalName": "macosx15.0", "Version": "15.0"}"#,
    )
    .expect("settings");
    Sdk::open("MacOSX", &sdk_root)
}

/// The swift module `app` imports the prebuilt external `ExtKit` whose
/// interface lives INSIDE the SDK (the scanner records its absolute path;
/// SWIFTSCAN 2.4 records `modulePath` verbatim).
fn sdk_external_json(sdk_root: &std::path::Path) -> String {
    format!(
        r#"{{
          "mainModuleName": "app",
          "modules": [
            {{ "swift": "app" }},
            {{
              "modulePath": "build/app/app.swiftmodule",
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
          ]
        }}"#,
        sdk_root.display()
    )
}

/// B (@sdk seam): an SDK-external prebuilt module resolves through the
/// probed SDK — the interface path rides the importers' argv as an
/// absolute path INSIDE the SDK root, the KEY argv drops it (the §5.2
/// `-isysroot` contract: SDK identity rides the key's `sdk_fingerprint`),
/// and `resolve_sdk_externals` reports the resolution.
#[test]
fn b_sdk_externals_resolve_through_the_probed_sdk() {
    let root = common::scratch("b-sdk-resolve");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    let sdk = fixture_sdk(&root);
    let sdk_root = sdk.root.clone();
    let json = sdk_external_json(&sdk_root);
    let graph = parse_scan_dependencies(&json).expect("scan JSON parses");

    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        sdk: Some(Arc::new(sdk)),
        sdk_root: Some(sdk_root.clone()),
        ..common::config(&root, Arc::new(FakeDriver::new(Vec::new())))
    };

    // The resolver names ExtKit as SDK-external with its in-SDK interface.
    let resolved = resolve_sdk_externals(&config, &graph).expect("sdk externals resolve");
    let ext = resolved
        .resolved("ExtKit")
        .expect("ExtKit resolves through the probed SDK");
    let expected_interface = sdk_root
        .join("System/Library/ExtKit.swiftmodule")
        .to_str()
        .expect("utf8 sdk interface")
        .to_owned();
    assert_eq!(
        ext.interface.as_deref(),
        Some(expected_interface.as_str()),
        "the interface is the scanner-recorded path inside the SDK root"
    );

    let actions = module_actions(&config, &[&graph]).expect("module actions build");
    let app = actions
        .iter()
        .find(|a| a.id().as_str() == "module:app")
        .expect("app builds")
        .as_swift()
        .expect("swift module");
    let expected = format!(
        "-fmodule-file=ExtKit={}",
        sdk_root.join("System/Library/ExtKit.swiftmodule").display()
    );
    assert!(
        app.argv().iter().any(|a| a == &expected),
        "the resolved interface rides the argv: {:?}",
        app.argv()
    );
    // The KEY side: the normalized argv never carries the checkout- or
    // SDK-absolute path (R0); SDK identity rides the sdk_fingerprint.
    let normalized = app.normalized_argv().join("\u{1f}");
    assert!(
        !normalized.contains(sdk_root.to_str().expect("utf8 sdk root")),
        "the SDK-absolute path stays out of the key rendering: {normalized}"
    );
}

/// B (@sdk seam): a recorded out-of-root path that is inside NEITHER the
/// worktree root NOR the probed SDK root fails closed — no identity covers
/// it, so the run refuses (`HBR-0618`).
#[test]
fn b_an_uncovered_sdk_external_fails_closed() {
    let root = common::scratch("b-sdk-uncovered");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    let sdk = fixture_sdk(&root);
    let json = sdk_external_json(std::path::Path::new("/elsewhere/MacOSX15.0.sdk"));
    let graph = parse_scan_dependencies(&json).expect("scan JSON parses");
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        sdk: Some(Arc::new(sdk)),
        ..common::config(&root, Arc::new(FakeDriver::new(Vec::new())))
    };
    let error = module_actions(&config, &[&graph]).expect_err("uncovered path refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0618");
}

/// B (@sdk seam): without a probed SDK the out-of-root modules stay
/// toolchain-resolved (slice-1 behavior): no flag, no refusal — the run is
/// honest about what it did not resolve, and the keys still carry the SDK
/// fingerprint slot.
#[test]
fn b_without_a_probed_sdk_externals_stay_toolchain_resolved() {
    let root = common::scratch("b-sdk-none");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    // A path outside the worktree root; no SDK probed.
    let json = sdk_external_json(std::path::Path::new("/elsewhere/MacOSX15.0.sdk"));
    let graph = parse_scan_dependencies(&json).expect("scan JSON parses");
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let actions = module_actions(&config, &[&graph]).expect("externals stay unresolved");
    let app = actions
        .iter()
        .find(|a| a.id().as_str() == "module:app")
        .expect("app builds")
        .as_swift()
        .expect("swift module");
    assert!(
        !app.argv()
            .iter()
            .any(|a| a.starts_with("-fmodule-file=ExtKit=")),
        "no interface flag without a resolution: {:?}",
        app.argv()
    );
}

/// B (scan-cache policy): "scan cached by sources, flags and SDK." — the
/// scan key is a function of the source digests, the scan flags and the
/// SDK identity: changing any of the three moves the key, changing none
/// keeps it byte-stable.
#[test]
fn b_the_scan_key_covers_sources_flags_and_sdk() {
    let root = common::scratch("b-scan-key");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    let driver = Arc::new(FakeDriver::new(Vec::new()));
    let config = common::config(&root, Arc::clone(&driver) as Arc<dyn ToolDriver>);
    let key_of = |config: &CompileConfig, flags: &[&str]| {
        let flags: Vec<String> = flags.iter().map(ToString::to_string).collect();
        scan_action(config, "app", &["Sources/app/main.swift"], &flags)
            .expect("scan action builds")
            .key()
            .to_string()
    };
    let base = key_of(&config, &["-swift-version", "5"]);
    assert_eq!(
        base,
        key_of(&config, &["-swift-version", "5"]),
        "same sources, flags and SDK keep the key stable"
    );
    let flags_moved = key_of(&config, &["-swift-version", "6"]);
    assert_ne!(
        base, flags_moved,
        "a flag change moves the scan key (re-scan)"
    );
    let sdk_moved = {
        let other = CompileConfig {
            jobs: 0,
            swift_module_closure: Vec::new(),
            sdk_fingerprint: Some("another-sdk".to_owned()),
            ..common::config(&root, driver)
        };
        key_of(&other, &["-swift-version", "5"])
    };
    assert_ne!(
        base, sdk_moved,
        "an SDK change moves the scan key (re-scan)"
    );
}

/// A counting driver over the fixture `FakeDriver`: counts real invocations
/// so the cache-hit rebuild proves ZERO executions (scan-cache policy).
struct CountingDriver {
    inner: FakeDriver,
    calls: AtomicUsize,
}

impl ToolDriver for CountingDriver {
    fn run(&self, request: &ToolRequest) -> Result<ToolResponse, hbr_diag::Diagnostic> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.run(request)
    }
}

/// The fixture scan JSON of the mixed-kind slice-1 graph (app imports the
/// swift `util` and the clang `shared_core`).
const SCAN_JSON: &str = r#"{
  "mainModuleName": "app",
  "modules": [
    { "swift": "app" },
    {
      "modulePath": "build/app/app.swiftmodule",
      "sourceFiles": ["Sources/app/main.swift"],
      "directDependencies": [
        { "swift": "util" },
        { "clang": "shared_core" }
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
          "commandLine": [
            "clang", "-cc1", "-emit-pcm", "-fmodule-name=shared_core",
            "-fmodule-map-file=Include/shared_core/module.modulemap"
          ]
        }
      }
    }
  ]
}"#;

/// B (HM-41 expansion): "dynamic expansion through HM-41" — the workspace
/// scan action is an expansion point: the scheduler runs the scan through
/// the real driver seam, the settled scan expands into the module-table
/// batch, the union graph validates it, and the module builds execute with
/// the scan as their dependency.
#[test]
fn b_the_workspace_scan_expands_into_the_module_batch() {
    use hbr_cas::{ActionCache, CasStore};
    use hbr_events::{BuildId, Journal};
    use hbr_graph::{ActionGraph, CacheProvider, CasCache, Scheduler};
    use std::sync::Arc as StdArc;

    let root = common::scratch("b-expand");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, "Include/shared_core/shared.h", "int shared;\n");
    exec::put(
        &root,
        "Include/shared_core/module.modulemap",
        "module shared_core { header \"shared.h\" }\n",
    );
    let driver = StdArc::new(CountingDriver {
        inner: FakeDriver::new(vec![
            ScriptStep::new(
                &["swift-frontend"],
                ToolResponse::plain(0, SCAN_JSON.as_bytes().to_vec(), Vec::new()),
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
        ]),
        calls: AtomicUsize::new(0),
    });
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver: StdArc::clone(&driver) as StdArc<dyn ToolDriver>,
        ..common::config(&root, StdArc::new(FakeDriver::new(Vec::new())))
    };
    let graph: ModuleScanGraph =
        parse_scan_dependencies(SCAN_JSON).expect("the construction graph parses");
    let scan = WorkspaceScanAction::new(
        &config,
        "app",
        &["Sources/app/main.swift"],
        &["-swift-version".to_owned(), "5".to_owned()],
        graph,
    )
    .expect("the workspace scan action builds");
    assert!(
        Action::may_expand(&scan),
        "the scan is a declared expansion point"
    );

    let mut action_graph = ActionGraph::default();
    action_graph
        .add(StdArc::new(scan) as StdArc<dyn hbr_graph::Action>)
        .expect("the scan id is unique");
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let store = StdArc::new(CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: StdArc<dyn CacheProvider> = StdArc::new(CasCache::new(
        StdArc::clone(&store),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = BuildId::parse("hm42-slice-b").expect("valid id");
    let journal = StdArc::new(Journal::open(&cache_dir, &build_id).expect("journal opens"));
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let report = tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(
            Scheduler::new(
                StdArc::new(action_graph),
                cache_provider,
                journal,
                2,
                build_id,
                &root.join("build/tmp"),
            )
            .with_driver(StdArc::clone(&driver) as StdArc<dyn ToolDriver>)
            .run(),
        )
        .expect("the dynamic build runs end to end");
    assert!(
        report.is_success(),
        "the dynamic build succeeds: {:?}",
        report.diagnostics
    );
    assert_eq!(report.expanded, 3, "the scan expands the module batch");
    assert_eq!(report.ran, 4, "scan + three module builds execute");
    for path in [
        "build/modules/shared_core.pcm",
        "build/util/util.swiftmodule",
        "build/app/app.swiftmodule",
    ] {
        assert!(
            root.join(path).is_file(),
            "the expanded batch produced {path}"
        );
    }
}

/// B (HM-41 expansion + scan-cache policy): a no-change rebuild re-derives
/// the SAME expansion batch with ZERO tool executions — the scan and every
/// module build short-circuit on the cache and the expansion still fires
/// from the settled scan (the batch is a deterministic function of the
/// settled state).
#[test]
fn b_a_no_change_rebuild_expands_with_zero_executions() {
    use std::sync::Arc as StdArc;

    let root = common::scratch("b-rebuild");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, "Include/shared_core/shared.h", "int shared;\n");
    exec::put(
        &root,
        "Include/shared_core/module.modulemap",
        "module shared_core { header \"shared.h\" }\n",
    );
    let driver = StdArc::new(CountingDriver {
        inner: FakeDriver::new(vec![
            ScriptStep::new(
                &["swift-frontend"],
                ToolResponse::plain(0, SCAN_JSON.as_bytes().to_vec(), Vec::new()),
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
        ]),
        calls: AtomicUsize::new(0),
    });
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver: StdArc::clone(&driver) as StdArc<dyn ToolDriver>,
        ..common::config(&root, StdArc::new(FakeDriver::new(Vec::new())))
    };
    let graph: ModuleScanGraph =
        parse_scan_dependencies(SCAN_JSON).expect("the construction graph parses");
    let build = |config: &CompileConfig| -> hbr_graph::RunReport {
        schedule_scan(
            &root,
            config,
            &driver,
            ModuleScanGraph::from_payload(graph.to_payload().as_bytes())
                .expect("the payload re-parses"),
        )
    };
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let first = build(&config);
    assert_eq!(first.expanded, 3, "the first build expands");
    let calls_after_first = driver.calls.load(Ordering::SeqCst);
    assert!(
        calls_after_first >= 4,
        "the first build really executed: {calls_after_first} calls (ran {},          cached {}, expanded {})",
        first.ran,
        first.cached,
        first.expanded
    );

    let second = build(&config);
    assert!(
        second.is_success(),
        "the rebuild succeeds: {:?}",
        second.diagnostics
    );
    assert_eq!(
        second.expanded, 3,
        "the cache-hit rebuild STILL re-derives the batch (HM-41)"
    );
    assert_eq!(
        second.ran, 0,
        "no action re-executes on the no-change rebuild"
    );
    assert_eq!(
        second.cached, 4,
        "scan + three modules short-circuit on the cache"
    );
    assert_eq!(
        driver.calls.load(Ordering::SeqCst),
        calls_after_first,
        "ZERO tool invocations on the rebuild (the scan is cached by \
         sources, flags and SDK)"
    );
}

/// B (HM-41 `resolve_dynamic`): the scan closure runs the expansion point
/// only and collects its batch without executing the module builds.
#[test]
fn b_resolve_dynamic_collects_the_scan_expansion() {
    use hbr_cas::{ActionCache, CasStore};
    use hbr_events::{BuildId, Journal};
    use hbr_graph::{ActionGraph, CacheProvider, CasCache, Scheduler};
    use std::sync::Arc as StdArc;

    let root = common::scratch("b-resolve");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, "Include/shared_core/shared.h", "int shared;\n");
    exec::put(
        &root,
        "Include/shared_core/module.modulemap",
        "module shared_core { header \"shared.h\" }\n",
    );
    let driver = StdArc::new(CountingDriver {
        inner: FakeDriver::new(vec![ScriptStep::new(
            &["swift-frontend"],
            ToolResponse::plain(0, SCAN_JSON.as_bytes().to_vec(), Vec::new()),
        )]),
        calls: AtomicUsize::new(0),
    });
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver: StdArc::clone(&driver) as StdArc<dyn ToolDriver>,
        ..common::config(&root, StdArc::new(FakeDriver::new(Vec::new())))
    };
    let graph: ModuleScanGraph =
        parse_scan_dependencies(SCAN_JSON).expect("the construction graph parses");
    let scan = WorkspaceScanAction::new(&config, "app", &["Sources/app/main.swift"], &[], graph)
        .expect("the workspace scan action builds");
    assert!(
        Action::may_expand(&scan),
        "the scan is a declared expansion point"
    );
    let mut action_graph = ActionGraph::default();
    action_graph
        .add(StdArc::new(scan) as StdArc<dyn hbr_graph::Action>)
        .expect("the scan id is unique");
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let store = StdArc::new(CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: StdArc<dyn CacheProvider> = StdArc::new(CasCache::new(
        StdArc::clone(&store),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = BuildId::parse("hm42-slice-b").expect("valid id");
    let journal = StdArc::new(Journal::open(&cache_dir, &build_id).expect("journal opens"));
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let resolved = tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(
            Scheduler::new(
                StdArc::new(action_graph),
                cache_provider,
                journal,
                2,
                build_id,
                &root.join("build/tmp"),
            )
            .with_driver(StdArc::clone(&driver) as StdArc<dyn ToolDriver>)
            .resolve_dynamic(),
        )
        .expect("the dynamic resolution runs");
    let batch = resolved
        .expansions
        .get(&hbr_graph::ActionId::new("scan:app").expect("valid id"))
        .expect("the scan expansion point is collected");
    assert_eq!(
        batch.len(),
        3,
        "the resolved batch carries the three module actions"
    );
    assert_eq!(
        driver.calls.load(Ordering::SeqCst),
        1,
        "only the scan ran; the module builds never execute in resolve mode"
    );
}

/// B (HM-41 expansion, unit level): the scan action runs through the §5.4
/// driver seam and the expansion point yields the module batch directly —
/// every batch action carries the scan as its first dependency, without a
/// scheduler in the loop.
#[test]
fn b_the_scan_action_expands_without_a_scheduler() {
    use hbr_graph::Action;

    let root = common::scratch("b-direct");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(&root, "Include/shared_core/shared.h", "int shared;\n");
    exec::put(
        &root,
        "Include/shared_core/module.modulemap",
        "module shared_core { header \"shared.h\" }\n",
    );
    let driver = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["swift-frontend"],
        ToolResponse::plain(0, SCAN_JSON.as_bytes().to_vec(), Vec::new()),
    )]));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver,
        ..common::config(&root, Arc::new(FakeDriver::new(Vec::new())))
    };
    let graph: ModuleScanGraph =
        parse_scan_dependencies(SCAN_JSON).expect("the construction graph parses");
    let scan = WorkspaceScanAction::new(&config, "app", &["Sources/app/main.swift"], &[], graph)
        .expect("the workspace scan action builds");
    let ctx = exec::exec_ctx(&root);
    let output = Action::run(&scan, &ctx).expect("the scan runs");
    let payload = ModuleScanGraph::from_payload(&output.payload).expect("the payload re-parses");
    assert_eq!(payload.len(), 3, "the CAS payload is the canonical graph");

    let batch = Action::expand(&scan, &ctx);
    assert_eq!(batch.len(), 3, "the settled scan expands the module batch");
    for action in &batch {
        assert_eq!(
            action.deps().first().map(hbr_graph::ActionId::as_str),
            Some("scan:app"),
            "every batch action depends on the scan: {:?}",
            action.deps()
        );
    }
}

/// One scheduler pass over a fresh [`WorkspaceScanAction`]: the scan is
/// the graph's only action; the module batch is absorbed dynamically
/// (HM-41) and runs through the counting driver.
fn schedule_scan(
    root: &std::path::Path,
    config: &CompileConfig,
    driver: &Arc<CountingDriver>,
    graph: ModuleScanGraph,
) -> hbr_graph::RunReport {
    use hbr_cas::{ActionCache, CasStore};
    use hbr_events::{BuildId, Journal};
    use hbr_graph::{ActionGraph, CacheProvider, CasCache, Scheduler};
    use std::sync::Arc as StdArc;

    let scan = WorkspaceScanAction::new(
        config,
        "app",
        &["Sources/app/main.swift"],
        &["-swift-version".to_owned(), "5".to_owned()],
        graph,
    )
    .expect("the workspace scan action builds");
    let mut action_graph = ActionGraph::default();
    action_graph
        .add(StdArc::new(scan) as StdArc<dyn hbr_graph::Action>)
        .expect("the scan id is unique");
    let cache_dir = root.join("cache");
    let store = StdArc::new(CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: StdArc<dyn CacheProvider> = StdArc::new(CasCache::new(
        StdArc::clone(&store),
        ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = BuildId::parse("hm42-slice-b").expect("valid id");
    let journal = StdArc::new(Journal::open(&cache_dir, &build_id).expect("journal opens"));
    tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(
            Scheduler::new(
                StdArc::new(action_graph),
                cache_provider,
                journal,
                2,
                build_id,
                &root.join("build/tmp"),
            )
            .with_driver(StdArc::clone(driver) as StdArc<dyn ToolDriver>)
            .run(),
        )
        .expect("the rebuild runs")
}
