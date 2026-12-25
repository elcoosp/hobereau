//! HM-42 slice-c acceptance pins: translation-unit-level PCM consumption
//! and the A4 explicit-module cache policy.
//!
//! Plan pins (milestones/HM-42.md, quoted verbatim in the tests below):
//! - A1 "A header edit invalidates exactly the dependent PCMs and
//!   translation units." (the translation-unit half; the PCM half rode
//!   slice 1)
//! - A4 "Explicit-module builds perform zero reads and writes in the
//!   implicit module cache (T3 trace)." (the T2 argv policy here; the
//!   real FS trace rides the macOS corpus job as an ignored T3 test)
//!
//! The TU contract mirrors the module table's constructive trace: a
//! translation unit that consumes built modules carries their action keys
//! in its own key, so a dependency PCM/interface change propagates to the
//! TU without re-running anything else.

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_compile::{
    ClangUnit, CompileConfig, ModuleScanGraph, ScanModuleKind, SwiftUnit, clang_action,
    parse_scan_dependencies, swiftc_action, target_module_inputs,
};
use hbr_fixtures::FakeDriver;
use hbr_graph::Action;

/// The scan output of the shared mixed-kind fixture (the swift `app`
/// imports the swift `util` and the clang `shared_core`; a standalone
/// clang `solo_core` rides the graph too).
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

/// The fixture files the graph digests.
fn fixture(root: &std::path::Path) {
    exec::put(root, "bridging.m", "#import <Foundation/Foundation.h>\n");
    exec::put(root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(root, "Sources/util/util.swift", "let util = 2\n");
    exec::put(root, "Include/shared_core/shared.h", "int shared;\n");
    exec::put(
        root,
        "Include/shared_core/module.modulemap",
        "module shared_core { header \"shared.h\" }\n",
    );
}

/// A1 (TU half): "A header edit invalidates exactly the dependent PCMs and
/// translation units." — the TU's key is a function of its module inputs'
/// action keys: the header edit moves the owning PCM's key, which moves
/// the dependent TU's key, and moves nothing else (a TU built from the
/// same inputs but WITHOUT the module inputs keeps its key).
#[test]
fn a1_a_header_edit_invalidates_exactly_the_dependent_tus() {
    let root = common::scratch("c-tu-header");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let graph: ModuleScanGraph = parse_scan_dependencies(SCAN_JSON).expect("the scan parses");
    let tu = |config: &CompileConfig| -> String {
        clang_action(
            config,
            &ClangUnit {
                module_name: "app".to_owned(),
                source: "bridging.m".to_owned(),
                headers: Vec::new(),
                settings: BTreeMap::new(),
                pch: None,
                out_object: "build/app/bridging.o".to_owned(),
                dep_file: "build/app/bridging.d".to_owned(),
                platform: "macos".to_owned(),
                min_os: "13.0".to_owned(),
                modules: target_module_inputs(config, &graph, "app").expect("module inputs"),

                swift_header: None,
                overlay: None,
            },
        )
        .expect("the TU action builds")
        .key()
        .to_string()
    };
    let before = tu(&config);

    exec::put(&root, "Include/shared_core/shared.h", "int shared = 2;\n");
    let after = tu(&config);
    assert_ne!(
        before, after,
        "the header edit moves the dependent TU's key (its own source is \
         unchanged; the PCM key rides it)"
    );

    // An unrelated edit (a file no scanned module reads) moves nothing.
    exec::put(&root, "Sources/app/main.swift", "let main = 9\n");
    let untouched = tu(&config);
    assert_eq!(
        after, untouched,
        "an edit outside the TU's module inputs does not move the key"
    );

    // The TU WITHOUT module inputs is a different key entirely: the module
    // inputs are part of the preimage, not decoration.
    let plain = clang_action(
        &config,
        &ClangUnit {
            module_name: "app".to_owned(),
            source: "bridging.m".to_owned(),
            headers: Vec::new(),
            settings: BTreeMap::new(),
            pch: None,
            out_object: "build/app/bridging.o".to_owned(),
            dep_file: "build/app/bridging.d".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            modules: Vec::new(),

            swift_header: None,
            overlay: None,
        },
    )
    .expect("the plain TU builds")
    .key()
    .to_string();
    assert_ne!(before, plain, "module inputs change the TU identity");
}

/// The TU consumption shape: `target_module_inputs` maps the scan graph's
/// built dependencies of one module to their deterministic output files —
/// the clang module's PCM and the swift module's interface — and the TU
/// argv loads exactly those files.
#[test]
fn the_tu_argv_loads_the_built_module_files() {
    let root = common::scratch("c-tu-argv");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let graph: ModuleScanGraph = parse_scan_dependencies(SCAN_JSON).expect("the scan parses");
    let inputs = target_module_inputs(&config, &graph, "app").expect("module inputs");
    assert_eq!(inputs.len(), 2, "util (swift) + shared_core (clang)");
    let names: Vec<&str> = inputs.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, vec!["shared_core", "util"], "sorted module inputs");
    let shared = inputs
        .iter()
        .find(|i| i.name == "shared_core")
        .expect("pcm");
    assert_eq!(shared.file, "build/modules/shared_core.pcm");
    let util = inputs.iter().find(|i| i.name == "util").expect("interface");
    assert_eq!(util.file, "build/util/util.swiftmodule");

    let tu = clang_action(
        &config,
        &ClangUnit {
            module_name: "app".to_owned(),
            source: "bridging.m".to_owned(),
            headers: Vec::new(),
            settings: BTreeMap::new(),
            pch: None,
            out_object: "build/app/bridging.o".to_owned(),
            dep_file: "build/app/bridging.d".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            modules: inputs,

            swift_header: None,
            overlay: None,
        },
    )
    .expect("the TU action builds");
    let text = tu.argv().join("\u{1f}");
    assert!(
        tu.argv()
            .iter()
            .any(|a| a == "-fmodule-file=shared_core=build/modules/shared_core.pcm"),
        "the TU loads the built PCM: {text}"
    );
    assert!(
        tu.argv()
            .iter()
            .any(|a| a == "-fmodule-file=util=build/util/util.swiftmodule"),
        "the TU loads the built swift interface: {text}"
    );
    // The TU depends on the module actions (the graph orders PCM/interface
    // builds before the TU compile).
    let deps: Vec<&str> = tu.deps().iter().map(hbr_graph::ActionId::as_str).collect();
    assert!(
        deps.contains(&"module:shared_core") && deps.contains(&"module:util"),
        "the TU carries the module actions as graph deps: {deps:?}"
    );

    // The swiftc TU consumes the same inputs through `-Xcc -fmodule-file=`.
    let swift_tu = swiftc_action(
        &config,
        &SwiftUnit {
            swift_module_deps: Vec::new(),
            module_name: "app".to_owned(),
            sources: vec!["Sources/app/main.swift".to_owned()],
            module_map: Some("build/modules/module-map.json".to_owned()),
            imported_modules: Vec::new(),
            min_os: "13.0".to_owned(),
            platform: "macos".to_owned(),
            settings: BTreeMap::new(),
            parse_as_library: false,
            num_threads: None,
            module_inputs: target_module_inputs(&config, &graph, "app").expect("module inputs"),

            bridging_header: None,
            overlay: None,
            macro_plugins: Vec::new(),
        },
    )
    .expect("the swift TU builds");
    let text = swift_tu.argv().join("\u{1f}");
    assert!(
        swift_tu
            .argv()
            .windows(2)
            .any(|w| w[0] == "-Xcc"
                && w[1] == "-fmodule-file=shared_core=build/modules/shared_core.pcm"),
        "the swift TU loads the PCM through -Xcc: {text}"
    );
}

/// The module-input TU run over the scripted seam: the TU action executes
/// end-to-end with its module inputs (the §5.4 seam), proving the wiring
/// is a real run shape, not argv decoration.
#[test]
fn the_tu_with_module_inputs_runs_over_the_seam() {
    let root = common::scratch("c-tu-seam");
    fixture(&root);
    let graph: ModuleScanGraph = parse_scan_dependencies(SCAN_JSON).expect("the scan parses");
    let scripted = Arc::new(FakeDriver::new(vec![
        hbr_fixtures::ScriptStep::new(&["clang"], hbr_exec::ToolResponse::default())
            .creates("build/app/bridging.o", "pretend object\n"),
    ]));
    let run_config = common::config(&root, scripted);
    let run_tu = clang_action(
        &run_config,
        &ClangUnit {
            module_name: "app".to_owned(),
            source: "bridging.m".to_owned(),
            headers: Vec::new(),
            settings: BTreeMap::new(),
            pch: None,
            out_object: "build/app/bridging.o".to_owned(),
            dep_file: "build/app/bridging.d".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            modules: target_module_inputs(&run_config, &graph, "app").expect("module inputs"),
            swift_header: None,
            overlay: None,
        },
    )
    .expect("the TU action builds");
    run_tu
        .run(&exec::exec_ctx(&root))
        .expect("the TU runs over the seam");
}

/// A4 (T2 policy): "Explicit-module builds perform zero reads and writes
/// in the implicit module cache (T3 trace)." — the T2 proxy: an
/// explicit-module swiftc argv carries NO `-module-cache-path` reference
/// (nothing in the invocation names the implicit cache), while the
/// non-explicit argv keeps the fingerprint-scoped redirect.
#[test]
fn a4_explicit_module_argvs_never_reference_the_implicit_cache() {
    let root = common::scratch("c-a4-cache");
    fixture(&root);
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let graph: ModuleScanGraph = parse_scan_dependencies(SCAN_JSON).expect("the scan parses");
    let unit = |explicit: bool| SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "app".to_owned(),
        sources: vec!["Sources/app/main.swift".to_owned()],
        module_map: explicit.then(|| "build/modules/module-map.json".to_owned()),
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: BTreeMap::new(),
        parse_as_library: false,
        num_threads: None,
        module_inputs: if explicit {
            target_module_inputs(&config, &graph, "app").expect("module inputs")
        } else {
            Vec::new()
        },

        bridging_header: None,
        overlay: None,
        macro_plugins: Vec::new(),
    };
    let explicit = swiftc_action(&config, &unit(true)).expect("explicit TU builds");
    assert!(
        !explicit
            .argv()
            .windows(2)
            .any(|w| w[0] == "-module-cache-path"),
        "the explicit-module argv names no module cache: {:?}",
        explicit.argv()
    );
    let implicit = swiftc_action(&config, &unit(false)).expect("implicit TU builds");
    assert!(
        implicit
            .argv()
            .windows(2)
            .any(|w| w[0] == "-module-cache-path"),
        "the non-explicit argv keeps the fingerprint-scoped cache redirect"
    );
}

/// A4: "Explicit-module builds perform zero reads and writes in the
/// implicit module cache (T3 trace)."
///
/// T3 real toolchain (`#[cfg(feature = "corpus")] #[ignore]` per
/// ARCHITECTURE A.12, never a session gate): the trace is a `sandbox-exec`
/// deny rule over the implicit module cache path (`module_cache_path`, the
/// HM-25 redirect every non-explicit swiftc argv carries through
/// `-module-cache-path`). The REAL explicit-module build
/// (`swiftc -explicit-module-build`) runs under the deny rule and succeeds
/// with the cache directory untouched — any read or write there would
/// refuse the run. The REAL non-explicit build is the control: under the
/// same rule it fails in the cache, and unconfined it populates the path,
/// proving the deny rule intercepts this exact cache.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host swiftc + sandbox-exec; run with --ignored"]
fn a4_real_explicit_module_builds_touch_no_implicit_cache_path() {
    use hbr_exec::{RealDriver, ToolDriver as _, ToolRequest, ToolResponse};

    let root = common::scratch("c-a4-real");
    let root = root.canonicalize().expect("the scratch root resolves");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    std::fs::create_dir_all(root.join("build/app")).expect("app build dir");
    std::fs::create_dir_all(root.join("build/tmp")).expect("tmp dir");
    let cache_rel = hbr_compile::module_cache_path("compile-test-toolchain");
    let cache_abs = root.join(&cache_rel);

    let driver = RealDriver::new();
    let raw: BTreeMap<String, String> = std::env::vars().collect();
    let env = hbr_exec::EnvPolicy::from_env(&raw, &root.join("build/tmp")).scrub();
    let profile = format!(
        "(version 1)(allow default)(deny file-read* file-write* (subpath \"{}\"))",
        cache_abs.display()
    );
    let run = |argv: &[&str], sandboxed: bool| -> ToolResponse {
        let mut full: Vec<String> = Vec::new();
        if sandboxed {
            full.push("sandbox-exec".to_owned());
            full.push("-p".to_owned());
            full.push(profile.clone());
        }
        full.extend(argv.iter().map(ToString::to_string));
        let mut request = ToolRequest::new(&["true"], &root, "compile");
        request.argv = full;
        request.env = env.clone();
        request.timeout = Some(std::time::Duration::from_secs(300));
        driver
            .run(&request)
            .expect("the real swiftc invocation spawns")
    };

    let explicit_argv = [
        "swiftc",
        "-explicit-module-build",
        "-emit-executable",
        "-module-name",
        "app",
        "-target",
        "arm64-apple-macos13.0",
        "Sources/app/main.swift",
        "-o",
        "build/app/app-explicit",
    ];
    let explicit = run(&explicit_argv, true);
    assert_eq!(
        explicit.exit,
        0,
        "the explicit-module build succeeds under the implicit-cache deny rule; stderr:\n{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert!(
        !cache_abs.exists(),
        "the explicit-module build created nothing under the implicit \
         module cache {cache_rel} (A4 T3 trace)"
    );

    let implicit_argv = [
        "swiftc",
        "-emit-executable",
        "-module-cache-path",
        cache_rel.as_str(),
        "-module-name",
        "app",
        "-target",
        "arm64-apple-macos13.0",
        "Sources/app/main.swift",
        "-o",
        "build/app/app-implicit",
    ];
    let denied = run(&implicit_argv, true);
    assert_ne!(
        denied.exit, 0,
        "the control: the deny rule blocks the non-explicit build in the \
         implicit module cache {cache_rel}"
    );
    assert!(
        !cache_abs.exists(),
        "the denied control build wrote nothing under {cache_rel}"
    );

    let populated = run(&implicit_argv, false);
    assert_eq!(
        populated.exit,
        0,
        "the unconfined control build succeeds; stderr:\n{}",
        String::from_utf8_lossy(&populated.stderr)
    );
    let entries = std::fs::read_dir(&cache_abs)
        .expect("the control build populated the implicit cache")
        .count();
    assert!(
        entries > 0,
        "the control build wrote entries under the traced cache {cache_rel}"
    );
}

/// The prebuilt external keeps the slice-1 contract: repo-internal
/// interfaces are NOT TU module inputs (no build action owns them); the
/// importer consumes them through the interface digest.
#[test]
fn prebuilt_externals_stay_out_of_the_tu_module_inputs() {
    let root = common::scratch("c-prebuilt");
    exec::put(&root, "Sources/app/main.swift", "let main = 1\n");
    exec::put(&root, "Vendor/ExtKit/ExtKit.swiftmodule", "extkit\n");
    let config = common::config(&root, Arc::new(FakeDriver::new(Vec::new())));
    let json = r#"{
      "mainModuleName": "app",
      "modules": [
        { "swift": "app" },
        {
          "modulePath": "build/app/app.swiftmodule",
          "sourceFiles": ["Sources/app/main.swift"],
          "directDependencies": [{ "swiftPrebuiltExternal": "ExtKit" }],
          "details": { "swift": {} }
        },
        { "swiftPrebuiltExternal": "ExtKit" },
        {
          "modulePath": "Vendor/ExtKit/ExtKit.swiftmodule",
          "directDependencies": [],
          "details": { "swiftPrebuiltExternal": {} }
        }
      ]
    }"#;
    let graph = parse_scan_dependencies(json).expect("parses");
    assert_eq!(
        graph.get("ExtKit").expect("node").kind,
        ScanModuleKind::SwiftPrebuiltExternal
    );
    let inputs = target_module_inputs(&config, &graph, "app").expect("module inputs");
    assert!(
        inputs.is_empty(),
        "a prebuilt external has no build action, so no TU input: {inputs:?}"
    );
}
