//! HM-24 demo (milestones/HM-24.md): the settings-driven clang action
//! factory over a fake macOS C target — the canonical `Target` lowers into
//! one PCH action (its settings declare `GCC_PREFIX_HEADER`) plus
//! PCH-using clang units whose argv is synthesized from the expanded
//! `hbr-model` settings (defines, include paths, standards, `-fmodules`,
//! optimization, `-g`, both prefix maps, `-MD -MF`, R0 date-time strict
//! mode), every tool invocation riding the [`ToolDriver`] seam (zero real
//! tools), and a `compile_commands.json` fragment per clang action for
//! HM-106.
//!
//! The flow: the HM-19 settings stack composes, the target lowers (one
//! PCH + two clang units), the first build runs through the real graph
//! scheduler, a second pass short-circuits on the action cache, the `.d`
//! re-plan loop discovers the PCH's nested include (A4: the include edit
//! moves exactly the PCH key and its dependents), and the tool-diagnostic
//! parser renders a clang stderr sample with spans.
//!
//! Run with: `cargo run -p hbr-compile --example compile_clang_fake`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{ClangCompilePlan, CompileConfig, clang_action, clang_compile_argv, pch_action};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{Action as _, ActionGraph, CacheProvider, CasCache, Scheduler};
use hbr_model::{Platform, Product, Project, SettingsContext, Target, target_settings_stack};

/// Writes `root`/`rel` with `text`, creating parents.
fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dirs are creatable");
    std::fs::write(&path, text).expect("fixture sources are writable");
}

/// The argv prefix the fake clang matches for one TU: the synthesized
/// argv through the `-MF` value (the demo scripts the factory's own
/// output, so a synthesis regression fails loudly here).
fn tu_pattern(root: &Path, settings: &BTreeMap<String, String>, source: &str) -> Vec<String> {
    let argv = clang_compile_argv(
        root,
        None,
        ClangCompilePlan {
            language: "c",
            source,
            output: &format!("build/App/{}.o", source_stem(source)),
            dep_file: &format!("build/App/{}.d", source_stem(source)),
            triple: "arm64-apple-macos13.0",
            arch: "arm64",
            min_os: "13.0",
            settings,
            pch: None,
            module_files: &[],

            framework_dirs: &[],
            overlay: None,
            swift_header: None,
            link_backend: hbr_compile::LinkBackend::Ld64,
        },
    )
    .expect("argv synthesizes");
    let end = argv
        .iter()
        .position(|element| element == "-MF")
        .expect("-MF is synthesized")
        + 2;
    argv[..end].to_vec()
}

/// The extension-stripped source path (mirrors the target wiring's output
/// layout `build/<target>/<stem>.o`).
fn source_stem(source: &str) -> String {
    let extension = Path::new(source)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    source.strip_suffix(extension).map_or_else(
        || source.to_owned(),
        |stem| stem.trim_end_matches('.').to_owned(),
    )
}

/// The scripted fake clang: the PCH step and the two TU steps, each
/// creating the outputs (and the PCH's `.d`, listing the nested include)
/// the real tool would.
fn fake_script(root: &Path, settings: &BTreeMap<String, String>) -> FakeDriver {
    let main_pattern = tu_pattern(root, settings, "src/main.c");
    let other_pattern = tu_pattern(root, settings, "src/other.c");
    let main_refs: Vec<&str> = main_pattern.iter().map(String::as_str).collect();
    let other_refs: Vec<&str> = other_pattern.iter().map(String::as_str).collect();
    FakeDriver::new(vec![
        ScriptStep::new(
            &["clang", "-x", "c-header"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(root.join("build/App/prefix.pch"), b"pch bytes".to_vec())
        .creates(
            root.join("build/App/prefix.pch.d"),
            b"build/App/prefix.pch: src/prefix.h include/nested.h\n".to_vec(),
        ),
        ScriptStep::new(&main_refs, ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                root.join("build/App/src/main.o"),
                b"main object bytes".to_vec(),
            )
            .creates(
                root.join("build/App/src/main.d"),
                b"build/App/src/main.o: src/main.c\n".to_vec(),
            ),
        ScriptStep::new(&other_refs, ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                root.join("build/App/src/other.o"),
                b"other object bytes".to_vec(),
            )
            .creates(
                root.join("build/App/src/other.d"),
                b"build/App/src/other.o: src/other.c\n".to_vec(),
            ),
    ])
}

fn main() {
    let root =
        std::env::temp_dir().join(format!("hbr-compile-clang-example-{}", std::process::id()));
    write(
        &root,
        "src/prefix.h",
        "#include \"nested.h\"\n#define PREFIX 1\n",
    );
    write(&root, "include/nested.h", "#define NESTED 1\n");
    write(&root, "src/main.c", "int main(void) { return PREFIX; }\n");
    write(&root, "src/other.c", "int other(void) { return 2; }\n");

    let target = Target {
        name: "App".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["src/main.c".to_owned(), "src/other.c".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([
            ("GCC_PREFIX_HEADER".to_owned(), "src/prefix.h".to_owned()),
            (
                "GCC_PREPROCESSOR_DEFINITIONS".to_owned(),
                "APP=1 \"MODE=two\"".to_owned(),
            ),
            ("HEADER_SEARCH_PATHS".to_owned(), "include".to_owned()),
            ("C_LANGUAGE_STANDARD".to_owned(), "gnu17".to_owned()),
            ("CLANG_ENABLE_MODULES".to_owned(), "YES".to_owned()),
            ("GCC_OPTIMIZATION_LEVEL".to_owned(), "2".to_owned()),
            (
                "GCC_GENERATE_DEBUGGING_SYMBOLS".to_owned(),
                "YES".to_owned(),
            ),
        ]),
    };

    // The HM-19 settings seam: the canonical stack composed from the
    // project, the target and the builtins; the factory expands the known
    // C settings through it.
    let project = Project::new("HelloApp");
    let context = SettingsContext::new("HelloApp", "App", "Debug", Platform::MacOs);
    let cli = BTreeMap::new();
    let stack = target_settings_stack(&project, &target, &context, &cli);

    let driver = Arc::new(fake_script(&root, &target.settings));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        root: root.clone(),
        driver: Arc::clone(&driver) as Arc<dyn hbr_exec::ToolDriver>,
        toolchain_fingerprint: "example-toolchain-fingerprint".to_owned(),
        sdk_fingerprint: Some("example-sdk-fingerprint".to_owned()),
        sdk_root: None,
        settings_stack: Some(stack),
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
        sdk: None,
    };

    // The HM-24 lowering: one PCH action plus PCH-using clang units.
    let actions = hbr_compile::target_compile_actions(&config, &target)
        .expect("the target lowers into compile actions");
    let ids: Vec<String> = actions
        .iter()
        .map(|action| action.id().as_str().to_owned())
        .collect();
    println!("lowered actions: {ids:?}");
    let pch_key = actions
        .iter()
        .find(|action| action.id().as_str() == "pch:App")
        .expect("the PCH action lowers")
        .key();
    println!("PCH action key: {pch_key}");

    // First build through the real graph scheduler; a second pass over the
    // same plans short-circuits on the action cache.
    let first = schedule(&root, &actions);
    println!("first build: {first}");
    let replanned =
        hbr_compile::target_compile_actions(&config, &target).expect("the target re-plans");
    let second = schedule(&root, &replanned);
    println!("second build (no changes): {second}");

    // The A4 loop: the PCH's `.d` discovers the nested include; re-planning
    // the PCH with it moves the PCH key and, with it, its dependents.
    let pch_moved = pch_invalidation_demo(&root, &config);
    println!("include edit moved the PCH key: {pch_moved}");

    fragment_and_diagnostics_demo(&root, &config);

    let _ = std::fs::remove_dir_all(&root);
}

/// The A4 invalidation demo: reads the fake clang's PCH `.d`, discovers the
/// nested include, edits it, and reports whether the PCH key moved.
fn pch_invalidation_demo(root: &Path, config: &CompileConfig) -> bool {
    let pch_dep = std::fs::read_to_string(root.join("build/App/prefix.pch.d"))
        .expect("the fake clang wrote the PCH .d");
    let includes: Vec<String> = hbr_compile::normalize_depfile(&pch_dep, root)
        .expect("the PCH .d normalizes")
        .iter()
        .map(|token| token.as_str().to_owned())
        .collect();
    println!("PCH includes discovered from the .d: {includes:?}");
    let pch_unit = |headers: Vec<String>| hbr_compile::PchUnit {
        module_name: "App".to_owned(),
        prefix_header: "src/prefix.h".to_owned(),
        headers,
        out_pch: "build/App/prefix.pch".to_owned(),
        dep_file: "build/App/prefix.pch.d".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        settings: BTreeMap::new(),

        overlay: None,
    };
    let pch_before = pch_action(config, &pch_unit(Vec::new()))
        .expect("pch plans")
        .key();
    write(root, "include/nested.h", "#define NESTED 2\n");
    let pch_after = pch_action(config, &pch_unit(includes))
        .expect("pch plans")
        .key();
    pch_before != pch_after
}

/// The fragment and diagnostics demo: one `compile_commands.json` entry for
/// a synthesized clang unit, and the tool-diagnostic parser over a stderr
/// sample.
fn fragment_and_diagnostics_demo(root: &Path, config: &CompileConfig) {
    let action = clang_action(
        config,
        &hbr_compile::ClangUnit {
            module_name: "App".to_owned(),
            source: "src/main.c".to_owned(),
            headers: Vec::new(),
            settings: BTreeMap::new(),
            pch: None,
            out_object: "build/App/src/main.o".to_owned(),
            dep_file: "build/App/src/main.d".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            modules: Vec::new(),

            swift_header: None,
            overlay: None,
        },
    )
    .expect("the unit plans");
    println!("clang argv: {:?}", action.argv());
    println!(
        "compile_commands fragment: {}",
        action.compile_command().to_json_string()
    );

    // The HM-24 diagnostics parser over a clang stderr sample.
    let stderr = "src/main.c:1:25: error: use of undeclared identifier 'x'\n";
    for diagnostic in hbr_compile::parse_tool_diagnostics(stderr, root) {
        let label = &diagnostic.labels()[0];
        println!(
            "parsed diagnostic {} at {} (severity {:?})",
            diagnostic.code(),
            label.span.location(),
            diagnostic.severity()
        );
    }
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
    format!(
        "ran {}, cached {}, skipped {}, failed {}",
        report.ran, report.cached, report.skipped, report.failed
    )
}
