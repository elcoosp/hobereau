//! HM-25 demo (milestones/HM-25.md): the settings-driven swiftc MODULE
//! action factory over fake macOS Swift targets — the canonical `Target`s
//! lower into one module action per target (every source rides one
//! batch/WMO invocation keyed by the sorted source digests), the argv is
//! synthesized from the expanded `hbr-model` settings (language mode and
//! strict concurrency from the model, driver-mode policy, `-F`/`-I`,
//! prefix maps, the fingerprint-scoped module-cache redirect), the
//! output-file-map carries object/swiftmodule/swiftdeps/dependencies/
//! diagnostics entries, and every tool invocation rides the [`ToolDriver`]
//! seam (zero real tools).
//!
//! The flow: two targets lower (App: two sources, Util: one), the first
//! build runs through the real graph scheduler, a second pass
//! short-circuits on the action cache, the A1 edit loop re-runs exactly
//! the owning module's action after a one-source edit, and the module
//! product bundle (the CAS payload) decodes into its per-object bytes.
//!
//! Run with: `cargo run -p hbr-compile --example compile_swift_fake`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    CompileConfig, ModuleProduct, SwiftCompilePlan, SwiftUnit, swift_compile_argv, swiftc_action,
    target_compile_plan,
};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{ActionGraph, CacheProvider, CasCache, Scheduler};
use hbr_model::{Platform, Product, Project, SettingsContext, Target, target_settings_stack};

/// Writes `root`/`rel` with `text`, creating parents.
fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dirs are creatable");
    std::fs::write(&path, text).expect("fixture sources are writable");
}

/// One canonical swift target: the model seam the factory consumes (A.5).
fn swift_target(name: &str, sources: &[&str], settings: BTreeMap<String, String>) -> Target {
    Target {
        name: name.to_owned(),
        product: Product::Framework,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: sources.iter().map(|s| (*s).to_owned()).collect(),
        resources: Vec::new(),
        deps: Vec::new(),
        settings,
    }
}

/// The demo `CompileConfig` over the given root and driver: fixed example
/// fingerprints; callers without a composed stack leave `settings_stack`
/// unset (the target's own layer is the stack).
fn demo_config(root: &Path, driver: Arc<dyn hbr_exec::ToolDriver>) -> CompileConfig {
    CompileConfig {
        swift_module_closure: Vec::new(),
        root: root.to_path_buf(),
        driver,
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
        swift_module_closure: Vec::new(),
    }
}

/// The scripted fake swiftc: one step per module (matched by the
/// synthesized argv through the output-file-map path — the demo scripts the
/// factory's own synthesis via [`swift_compile_argv`], so a synthesis
/// regression fails loudly here), creating every declared object and the
/// module interface the real tool would write per the output-file-map.
fn fake_script(root: &Path, targets: &[Target]) -> FakeDriver {
    let mut steps = Vec::new();
    for target in targets {
        let sources: Vec<String> = target
            .sources
            .iter()
            .filter(|s| {
                std::path::Path::new(s)
                    .extension()
                    .is_some_and(|extension| extension == "swift")
            })
            .cloned()
            .collect();
        let argv = swift_compile_argv(
            root,
            None,
            SwiftCompilePlan {
                module_name: &target.name,
                module_dir: "build/App",
                triple: &format!("arm64-apple-macos{}", target.min_os),
                sources: &sources,
                min_os: &target.min_os,
                settings: &target.settings,
                toolchain_fingerprint: "example-toolchain-fingerprint",
                parse_as_library: hbr_compile::parse_as_library(target.product),
                num_threads: None,
                explicit_modules: false,

                bridging_header: None,
                macro_plugins: &[],
                toolchain_plugins: &[],
            },
        )
        .expect("the target's argv synthesizes");
        let end = argv
            .iter()
            .position(|element| element == "-output-file-map")
            .expect("-output-file-map is synthesized")
            + 2;
        let pattern: Vec<&str> = argv[..end].iter().map(String::as_str).collect();
        let mut step = ScriptStep::new(
            &pattern,
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        );
        for source in &sources {
            let object_stem = source.trim_end_matches(".swift");
            step = step.creates(
                root.join(format!("build/{}/{}.o", target.name, object_stem)),
                format!("{object_stem} object bytes").into_bytes(),
            );
        }
        step = step.creates(
            root.join(format!("build/{}/{}.swiftmodule", target.name, target.name)),
            format!("{} interface", target.name).into_bytes(),
        );
        steps.push(step);
    }
    FakeDriver::new(steps)
}

/// Schedules `actions` through the real graph scheduler over the CAS,
/// reporting the outcome as a compact string.
fn schedule(root: &Path, actions: &[Arc<dyn hbr_graph::Action>]) -> String {
    let cache = root.join("cache");
    let store = Arc::new(hbr_cas::CasStore::open(&cache).expect("the CAS opens"));
    let cache_provider: Arc<dyn CacheProvider> = Arc::new(CasCache::new(
        Arc::clone(&store),
        hbr_cas::ActionCache::open(&cache).expect("the action cache opens"),
    ));
    let build_id = hbr_events::BuildId::parse("example-build").expect("valid id");
    let journal =
        Arc::new(hbr_events::Journal::open(&cache, &build_id).expect("the journal opens"));
    let mut graph = ActionGraph::default();
    for action in actions {
        graph.add(Arc::clone(action)).expect("ids are unique");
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
    format!(
        "ran {}, cached {}, skipped {}, failed {}",
        report.ran, report.cached, report.skipped, report.failed
    )
}

/// Plans every target and returns (actions, id strings, object paths).
fn plan_all(
    config: &CompileConfig,
    targets: &[Target],
) -> (Vec<Arc<dyn hbr_graph::Action>>, Vec<String>, Vec<String>) {
    let mut actions = Vec::new();
    let mut ids = Vec::new();
    let mut objects = Vec::new();
    for target in targets {
        let plan = target_compile_plan(config, target).expect("the target lowers");
        for action in &plan.actions {
            ids.push(action.id().as_str().to_owned());
            actions.push(Arc::clone(action));
        }
        objects.extend(plan.objects.iter().map(|o| o.path.clone()));
    }
    (actions, ids, objects)
}

fn main() {
    let root =
        std::env::temp_dir().join(format!("hbr-compile-swift-example-{}", std::process::id()));
    write(&root, "Sources/App/First.swift", "let first = 1\n");
    write(&root, "Sources/App/Second.swift", "let second = 2\n");
    write(&root, "Sources/Util/Util.swift", "let util = 3\n");

    // `SWIFT_VERSION = 6.0` mirrors the SwiftPM lowering's tools-version
    // default (HM-21): the language mode and strict concurrency derive
    // from the model (HM-25 A4).
    let settings = BTreeMap::from([
        ("SWIFT_VERSION".to_owned(), "6.0".to_owned()),
        (
            "FRAMEWORK_SEARCH_PATHS".to_owned(),
            "Vendor/Frameworks".to_owned(),
        ),
        ("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned()),
        ("COMPILER_INDEX_STORE_ENABLE".to_owned(), "YES".to_owned()),
    ]);
    let app = swift_target(
        "App",
        &["Sources/App/First.swift", "Sources/App/Second.swift"],
        settings.clone(),
    );
    let util = swift_target("Util", &["Sources/Util/Util.swift"], settings.clone());
    let targets = [app.clone(), util.clone()];

    // The HM-19 settings seam: the canonical stack composed from the
    // project, the target and the builtins — the factory expands the known
    // swift settings through it (with `settings_stack: None` above, the
    // demo reads the composed stack the same way a project-carrying caller
    // would hand one in).
    let project = Project::new("HelloApp");
    let context = SettingsContext::new("HelloApp", "App", "Debug", Platform::MacOs);
    let cli = BTreeMap::new();
    let stack = target_settings_stack(&project, &app, &context, &cli);
    println!(
        "SWIFT_VERSION through the composed stack: {:?}",
        stack.resolve("SWIFT_VERSION")
    );

    let driver = Arc::new(fake_script(&root, &targets));
    let config = demo_config(&root, Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>);

    // The HM-25 lowering: ONE module action per target plus the declared
    // object artifacts (the link stage's inputs).
    let (first_actions, ids, objects) = plan_all(&config, &targets);
    println!("lowered actions: {ids:?}");
    println!("declared objects: {objects:?}");

    // First build through the real graph scheduler; a second pass over the
    // same plans short-circuits on the action cache.
    let first = schedule(&root, &first_actions);
    println!("first build: {first}");
    let (second_actions, _, _) = plan_all(&config, &targets);
    let second = schedule(&root, &second_actions);
    println!("second build (no changes): {second}");

    // The A1 loop: a one-source edit re-runs exactly the owning module's
    // action and nothing in unrelated modules.
    write(&root, "Sources/App/First.swift", "let first = 41\n");
    let (edited_actions, _, _) = plan_all(&config, &targets);
    let third = schedule(&root, &edited_actions);
    println!("build after one App-source edit: {third}");

    // The module product bundle: the canonical CAS payload of a module
    // action, built here from the on-disk products and decoded per object
    // (the link stage's digest path).
    let mut product = ModuleProduct::new();
    for object in &objects {
        let bytes = std::fs::read(root.join(object)).expect("the object is on disk");
        product.push(object.clone(), bytes);
    }
    product.push(
        "build/App/App.swiftmodule".to_owned(),
        std::fs::read(root.join("build/App/App.swiftmodule")).expect("the interface is on disk"),
    );
    println!(
        "module product bundle entries: {:?}",
        product
            .entries()
            .iter()
            .map(|(path, bytes)| (path.clone(), bytes.len()))
            .collect::<Vec<_>>()
    );
    let decoded = ModuleProduct::decode(&product.encode()).expect("the bundle round-trips");
    println!(
        "decoded interface bytes: {}",
        decoded
            .entry("build/App/App.swiftmodule")
            .unwrap_or_default()
            .len()
    );

    // The synthesized argv and the byte-stable output-file-map (A2); the
    // demo unit pins the synthesis shape the fake script matched above.
    let unit = SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "App".to_owned(),
        sources: vec![
            "Sources/App/First.swift".to_owned(),
            "Sources/App/Second.swift".to_owned(),
        ],
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: settings.clone(),
        parse_as_library: true,
        num_threads: Some(4),
        module_inputs: Vec::new(),
        bridging_header: None,
        overlay: None,
        macro_plugins: Vec::new(),
        swift_module_deps: Vec::new(),
    };
    let action = swiftc_action(&config, &unit).expect("the unit plans");
    println!("swiftc argv: {:?}", action.argv());
    println!("output-file-map: {}", action.map_content());

    let _ = std::fs::remove_dir_all(&root);
}
