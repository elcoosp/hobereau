//! HM-09 demo (docs/ARCHITECTURE.md §12): a fake macOS app lowered from a
//! canonical `Target` into compile actions and scheduled through the real
//! `hbr-graph` [`Scheduler`] over the `hbr-cas` store, with every tool
//! invocation riding the §5.4 [`ToolDriver`] seam (zero real tools).
//!
//! The flow mirrors the plan's pipeline: per-source `clang`/`swiftc`
//! actions (A1/A3 keys), the explicit-module scan parsed into waves, then
//! `-explicit-swift-module-map-file` / `-Xcc -fmodule-file=` module actions
//! (A2) — all under a §6-scrubbed env, journalled per §9. A second
//! scheduler pass over the same cache demonstrates the §5.3 cache
//! short-circuit (`run` never called), and a header edit demonstrates the
//! A1 invalidation loop through `.d` normalization.
//!
//! Run with: `cargo run -p hbr-compile --example compile_fake_app`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_cas::{ActionCache, CasStore};
use hbr_compile::{
    ClangCompilePlan, ClangUnit, CompileConfig, clang_action, clang_compile_argv,
    normalize_depfile, parse_scan_dependencies, scan_action, swift_module_actions,
    target_compile_actions,
};
use hbr_events::{BuildId, Journal};
use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{Action, ActionGraph, ActionId, CacheProvider, CasCache, Scheduler};
use hbr_model::{Platform, Product, Target};

/// A tiny deterministic Mach-O payload for the fake compile products.
fn object_bytes(stem: &str) -> Vec<u8> {
    hbr_fixtures::macho_object(format!("{stem} text section").as_bytes())
        .expect("fixture payload fits")
}

/// Writes `root`/`rel` with `text`, creating parents.
fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dirs are creatable");
    std::fs::write(&path, text).expect("fixture sources are writable");
}

/// The scan JSON the scripted `swift-frontend` serves: `HelloApp` depends
/// on `HelloCore` (A2's scheduling input).
const SCAN_JSON: &str = r#"{"modules": [
    {"name": "HelloApp", "sourceFiles": ["Sources/HelloApp/main.swift"], "dependsOn": ["HelloCore"]},
    {"name": "HelloCore", "sourceFiles": ["Sources/HelloCore/core.swift"], "dependsOn": []}
]}"#;

/// A minimal successful tool response.
fn ok_response() -> ToolResponse {
    ToolResponse::plain(0, Vec::new(), Vec::new())
}

/// The scripted §5.4 tools: clang emits the object and the `.d` the real
/// tool would; `swift-frontend` serves the scan JSON; `swiftc` emits
/// modules and per-file objects.
fn fake_script(root: &Path) -> FakeDriver {
    let dep_text = "build/HelloApp/src/bridge.o: src/bridge.c bridge.h\n";
    // The clang step matches the synthesized argv through the `-MF` value
    // (the script pins the factory's own HM-24 synthesis).
    let clang_argv = clang_compile_argv(
        root,
        None,
        ClangCompilePlan {
            language: "c",
            source: "src/bridge.c",
            output: "build/HelloApp/src/bridge.o",
            dep_file: "build/HelloApp/src/bridge.d",
            triple: &format!("arm64-apple-macos{}", "13.0"),
            arch: "arm64",
            min_os: "13.0",
            settings: &BTreeMap::new(),
            pch: None,
            module_files: &[],

            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: hbr_compile::LinkBackend::Ld64,
        },
    )
    .expect("argv synthesizes");
    let end = clang_argv
        .iter()
        .position(|element| element == "-MF")
        .expect("-MF is synthesized")
        + 2;
    let clang_pattern: Vec<&str> = clang_argv[..end].iter().map(String::as_str).collect();
    FakeDriver::new(vec![
        ScriptStep::new(&clang_pattern, ok_response())
            .creates(
                root.join("build/HelloApp/src/bridge.o"),
                object_bytes("bridge"),
            )
            .creates(
                root.join("build/HelloApp/src/bridge.d"),
                dep_text.as_bytes().to_vec(),
            ),
        ScriptStep::new(
            &["swift-frontend", "-frontend", "-scan-dependencies"],
            ToolResponse::plain(0, SCAN_JSON.as_bytes().to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "HelloCore"],
            ok_response(),
        )
        .creates(
            root.join("build/HelloCore/HelloCore.swiftmodule"),
            object_bytes("HelloCore"),
        ),
        ScriptStep::new(&["swiftc", "-module-name", "HelloApp"], ok_response()).creates(
            root.join("build/HelloApp/Sources/HelloApp/main.o"),
            object_bytes("main"),
        ),
        ScriptStep::new(
            &["swiftc", "-emit-module", "-module-name", "HelloApp"],
            ok_response(),
        )
        .creates(
            root.join("build/HelloApp/HelloApp.swiftmodule"),
            object_bytes("HelloApp"),
        ),
    ])
}

fn main() {
    // The fake worktree: one clang TU plus a two-module swift chain.
    let root = std::env::temp_dir().join(format!("hbr-compile-example-{}", std::process::id()));
    let cache = root.join("cache");
    write(
        &root,
        "src/bridge.c",
        "#include \"bridge.h\"\nint bridge(void) { return 7; }\n",
    );
    write(&root, "bridge.h", "#define BRIDGE 7\n");
    write(&root, "Sources/HelloCore/core.swift", "let core = 1\n");
    write(&root, "Sources/HelloApp/main.swift", "let main = 2\n");

    // The scripted tools (§5.4): clang emits the object and the `.d` the
    // real tool would; `swift-frontend` serves the scan JSON; `swiftc`
    // emits modules and per-file objects.
    let driver = Arc::new(fake_script(&root));

    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        root: root.clone(),
        driver: Arc::clone(&driver) as Arc<dyn ToolDriver>,
        toolchain_fingerprint: "example-toolchain-fingerprint".to_owned(),
        sdk_fingerprint: Some("example-sdk-fingerprint".to_owned()),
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

    // The canonical IR target (§5.6) lowers into compile actions; the
    // compile crate consumes ONLY the model.
    let target = Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec![
            "src/bridge.c".to_owned(),
            "Sources/HelloApp/main.swift".to_owned(),
        ],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::new(),
    };
    let mut actions: Vec<Arc<dyn Action>> =
        target_compile_actions(&config, &target).expect("target lowers into compile actions");
    actions.push(Arc::new(
        scan_action(&config, "HelloApp", &["Sources/HelloApp/main.swift"], &[])
            .expect("scan action builds"),
    ));

    // The explicit-module pipeline (A2): parse the scan output into waves
    // and build the topologically wired module actions.
    let graph = parse_scan_dependencies(SCAN_JSON).expect("scan JSON parses");
    let module_actions = swift_module_actions(&config, &graph).expect("module actions build");
    for action in &module_actions {
        let deps: Vec<&str> = action.deps().iter().map(ActionId::as_str).collect();
        println!(
            "module action {} carries {} dep(s): {deps:?}",
            action.id(),
            deps.len()
        );
    }
    for action in module_actions {
        let action: Arc<dyn Action> = Arc::new(action);
        actions.push(action);
    }

    // First build: every action runs; second build over the same CAS: the
    // §5.3 cache short-circuit means `run` is never called again.
    let first = schedule(&root, &cache, &actions);
    println!("first build: {first}");
    let second = schedule(&root, &cache, &actions);
    println!("second build (no changes): {second}");

    // The A1 loop: the `.d` the fake clang wrote feeds the header inputs of
    // the second plan; editing bridge.h changes exactly that TU's key.
    let key_moved = header_edit_demo(&root, &config);
    println!("header edit changed the dependent TU's key: {key_moved}");

    println!("journal at: {}", cache.join("journals").display());
    let _ = std::fs::remove_dir_all(&root);
}

/// The A1 invalidation demo: reads the fake clang's `.d`, normalizes it
/// into header inputs, re-plans the unit, edits `bridge.h`, and reports
/// whether the dependent TU's key moved.
fn header_edit_demo(root: &Path, config: &CompileConfig) -> bool {
    let dep_file = std::fs::read_to_string(root.join("build/HelloApp/src/bridge.d"))
        .expect("the fake clang wrote the .d");
    let headers: Vec<String> = normalize_depfile(&dep_file, root)
        .expect("the .d normalizes")
        .iter()
        .map(|token| token.as_str().to_owned())
        .collect();
    let unit = |headers: &[String]| -> ClangUnit {
        ClangUnit {
            module_name: "HelloApp".to_owned(),
            source: "src/bridge.c".to_owned(),
            headers: headers.to_vec(),
            settings: BTreeMap::new(),
            pch: None,
            out_object: "build/HelloApp/src/bridge.o".to_owned(),
            dep_file: "build/HelloApp/src/bridge.d".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            modules: Vec::new(),
            swift_header: None,
            overlay: None,
        }
    };
    let before = clang_action(config, &unit(&headers))
        .expect("unit builds")
        .key();
    write(root, "bridge.h", "#define BRIDGE 999\n");
    let after = clang_action(config, &unit(&headers))
        .expect("unit builds")
        .key();
    before != after
}

/// Schedules `actions` through the real graph scheduler over `cache`,
/// reporting the outcome as a compact string.
fn schedule(root: &Path, cache: &Path, actions: &[Arc<dyn Action>]) -> String {
    let store = Arc::new(CasStore::open(cache).expect("the CAS opens"));
    let cache_provider: Arc<dyn CacheProvider> = Arc::new(CasCache::new(
        Arc::clone(&store),
        ActionCache::open(cache).expect("the action cache opens"),
    ));
    let build_id = BuildId::parse("example-build").expect("valid id");
    let journal = Arc::new(Journal::open(cache, &build_id).expect("the journal opens"));
    let mut graph = ActionGraph::default();
    for action in actions {
        graph
            .add(Arc::clone(action))
            .expect("example ids are unique");
    }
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
    for diagnostic in &report.diagnostics {
        println!("diagnostic {}: {}", diagnostic.code(), diagnostic.message());
    }
    format!(
        "ran {}, cached {}, skipped {}, failed {}",
        report.ran, report.cached, report.skipped, report.failed
    )
}
