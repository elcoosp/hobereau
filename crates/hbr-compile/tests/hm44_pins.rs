//! HM-44 acceptance pins: Swift macros and compiler plugins.
//!
//! Plan pins (milestones/HM-44.md, quoted verbatim in the tests below):
//! - A1 "A package depending on a macro target plans the macro executable
//!   as a host-platform action and passes -load-plugin-executable to
//!   dependents."
//! - A2 "Macro executables built twice from different roots have identical
//!   digests, or the milestone reports the nondeterminism source."
//! - A3 "An untrusted macro package fails closed with a diagnostic naming
//!   the trust setting."
//! - A4 "Toolchain-provided plugins are discovered via the toolchain model,
//!   not hard-coded paths."
//!
//! The seams: the package side lowers through the REAL `hbr-swiftpm`
//! lowering (`parse_manifest` + `lower_package_at`), the trust policy
//! parses the REAL `hbr-model` manifest (`[macros] trusted`), the
//! toolchain side probes through the REAL `hbr-toolchain` layout
//! (`probe` over `DEVELOPER_DIR`), and every tool invocation rides the
//! `hbr-fixtures` `FakeDriver` (T2; zero real tool invocations).

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc as StdArc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_compile::{
    CompileConfig, MacroPluginInput, MacroTrust, MacroUnit, SwiftUnit, ToolchainPlugin,
    discover_toolchain_plugins, macro_executable_action, swiftc_action,
};
use hbr_events::{BuildId, Journal};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{Action, ActionGraph, CacheProvider, CasCache, Scheduler};
use hbr_swiftpm::{lower_package_at, parse_manifest};
use hbr_toolchain::probe;

/// The fixture package: one `.macro` target and one library target
/// depending on it — the A1 package shape.
const PACKAGE_SWIFT: &str = r#"// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "MacroSample",
    targets: [
        .macro(name: "MyMacros"),
        .target(name: "App", dependencies: [.target(name: "MyMacros")]),
    ]
)
"#;

/// The manifest fixture: the trust policy names the fixture package
/// (A3's real `[macros] trusted` surface).
const MANIFEST_TOML_TRUSTED: &str = r#"[project]
name = "Sample"
platforms = ["macos"]
min_os = "13.0"

[macros]
trusted = ["MacroSample"]
"#;

const MANIFEST_TOML_UNTRUSTED: &str = r#"[project]
name = "Sample"
platforms = ["macos"]
min_os = "13.0"
"#;

/// A counting driver over the fixture `FakeDriver`: counts real
/// invocations so the no-change rebuild contract is assertable.
struct CountingDriver {
    inner: FakeDriver,
    calls: AtomicUsize,
}

impl CountingDriver {
    fn new(steps: Vec<ScriptStep>) -> Self {
        CountingDriver {
            inner: FakeDriver::new(steps),
            calls: AtomicUsize::new(0),
        }
    }
}

impl ToolDriver for CountingDriver {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.inner.run(req)
    }
}

use hbr_diag::Diagnostic;

/// Lowers the fixture package at `root` through the real swiftpm seams and
/// returns the lowered targets.
fn lower_fixture(root: &std::path::Path) -> hbr_swiftpm::LoweredPackage {
    exec::put(root, "Package.swift", PACKAGE_SWIFT);
    exec::put(
        root,
        "Sources/MyMacros/MyMacros.swift",
        "@freestanding(expression)\npublic func count() -> Int { 1 }\n",
    );
    exec::put(root, "Sources/App/App.swift", "let app = 1\n");
    let manifest = parse_manifest(PACKAGE_SWIFT).expect("the fixture package parses");
    lower_package_at(root, &manifest, None).expect("the fixture package lowers")
}

/// The macro unit for the lowered fixture's macro target.
fn macro_unit(package: &str, module_name: &str) -> MacroUnit {
    MacroUnit {
        package: package.to_owned(),
        module_name: module_name.to_owned(),
        sources: vec![format!("Sources/{module_name}/{module_name}.swift")],
        settings: BTreeMap::new(),
        dependencies: Vec::new(),
    }
}

/// The host-platform action half of A1: a package with a macro target
/// plans the macro executable as a host-platform action.
#[test]
fn a1_macro_target_plans_as_a_host_platform_action() {
    let root = common::scratch("a1-host");
    let lowered = lower_fixture(&root);
    let target = lowered
        .targets
        .iter()
        .find(|target| target.name == "MyMacros")
        .expect("the macro target lowers");
    assert!(
        matches!(target.product, hbr_model::Product::Macro),
        "the macro target lowers to Product::Macro, got {:?}",
        target.product
    );

    let trust = MacroTrust::from_manifest(
        &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED).expect("manifest parses"),
    );
    let config = common::config(&root, StdArc::new(FakeDriver::new(Vec::new())));
    let action = macro_executable_action(&config, &macro_unit("MacroSample", "MyMacros"), &trust)
        .expect("the trusted macro plans");

    // Host-platform action: the executable emit, parse-as-library and the
    // macro's own import prohibitions; NO `-target` deployment triple (the
    // host identity rides the toolchain fingerprint), NO module-cache
    // redirect (a host tool, not a device compile).
    let argv = action.argv();
    assert_eq!(argv[0], "swiftc");
    assert!(
        argv.windows(2).any(|pair| pair[0] == "-emit-executable"),
        "the macro plans as an executable: {argv:?}"
    );
    assert!(
        argv.contains(&"-parse-as-library".to_owned()),
        "macro sources parse as a library: {argv:?}"
    );
    assert!(
        argv.windows(2).any(|pair| {
            pair[0] == "-Xfrontend" && pair[1] == "-disable-implicit-concurrency-module-import"
        }),
        "the macro host build prohibits implicit concurrency imports: {argv:?}"
    );
    assert!(
        argv.windows(2).any(|pair| {
            pair[0] == "-Xfrontend"
                && pair[1] == "-disable-implicit-string-processing-module-import"
        }),
        "the macro host build prohibits implicit string-processing modules: {argv:?}"
    );
    assert!(
        !argv.windows(2).any(|pair| pair[0] == "-target"),
        "the host action carries no deployment triple: {argv:?}"
    );
    assert!(
        !argv.windows(2).any(|pair| pair[0] == "-module-cache-path"),
        "the host action never touches a device module cache: {argv:?}"
    );
    assert!(
        !argv.windows(2).any(|pair| pair[0] == "-sdk"),
        "the host action carries no SDK: {argv:?}"
    );
    let out = "build/macros/MyMacros/MyMacros";
    assert!(
        argv.windows(2)
            .any(|pair| pair[0] == "-o" && pair[1] == root.join(out).display().to_string()),
        "the executable emits to the deterministic repo-relative output: {argv:?}"
    );
    // R0: the checkout path appears only inside the two prefix maps
    // (`-file-prefix-map <old>=<new>`: the flag plus its value argument).
    let prefix_maps = argv
        .iter()
        .filter(|flag| flag.ends_with("prefix-map"))
        .count();
    assert_eq!(
        prefix_maps, 2,
        "both prefix maps ride the host argv: {argv:?}"
    );
}

/// A1's dependent half: the dependent's compile argv loads the macro
/// executable and carries the macro action's key (constructive trace).
#[test]
fn a1_dependents_pass_load_plugin_executable() {
    let root = common::scratch("a1-dependent");
    let lowered = lower_fixture(&root);
    assert!(
        lowered
            .targets
            .iter()
            .any(|target| target.name == "App"
                && target.deps.iter().any(|dep| dep.name == "MyMacros")),
        "the fixture lowers the App -> MyMacros edge"
    );

    let trust = MacroTrust::from_manifest(
        &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED).expect("manifest parses"),
    );
    let config = common::config(&root, StdArc::new(FakeDriver::new(Vec::new())));
    let macro_action =
        macro_executable_action(&config, &macro_unit("MacroSample", "MyMacros"), &trust)
            .expect("the trusted macro plans");

    let dependent = swiftc_action(
        &config,
        &SwiftUnit {
            swift_module_deps: Vec::new(),
            module_name: "App".to_owned(),
            sources: vec!["Sources/App/App.swift".to_owned()],
            module_map: None,
            imported_modules: Vec::new(),
            min_os: "13.0".to_owned(),
            platform: "macos".to_owned(),
            settings: BTreeMap::new(),
            parse_as_library: false,
            num_threads: None,
            module_inputs: Vec::new(),
            macro_plugins: vec![MacroPluginInput {
                module: "MyMacros".to_owned(),
                executable: "build/macros/MyMacros/MyMacros".to_owned(),
                key: macro_action.key(),
            }],
            bridging_header: None,
            overlay: None,
        },
    )
    .expect("the dependent plans");

    let argv = dependent.argv();
    let plugin_position = argv
        .iter()
        .position(|element| element == "-load-plugin-executable")
        .expect("the dependent loads the plugin executable");
    assert_eq!(
        argv[plugin_position + 1],
        "build/macros/MyMacros/MyMacros#MyMacros",
        "the -load-plugin-executable value is the repo-relative executable and module: {argv:?}"
    );
    assert!(
        dependent
            .deps()
            .iter()
            .any(|dep| dep.as_str() == "macro:MyMacros"),
        "the macro build is a graph dependency of the dependent"
    );
    // The constructive trace: the macro action's key rides the
    // dependent's key, so a macro source edit (a different macro key)
    // moves exactly the dependents' keys.
    let dependent_unit = |macro_key: hbr_cas::ActionKey| SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "App".to_owned(),
        sources: vec!["Sources/App/App.swift".to_owned()],
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: BTreeMap::new(),
        parse_as_library: false,
        num_threads: None,
        module_inputs: Vec::new(),
        macro_plugins: vec![MacroPluginInput {
            module: "MyMacros".to_owned(),
            executable: "build/macros/MyMacros/MyMacros".to_owned(),
            key: macro_key,
        }],
        bridging_header: None,
        overlay: None,
    };
    let with_first = swiftc_action(&config, &dependent_unit(macro_action.key()))
        .expect("the dependent plans over the first macro build");
    exec::put(&root, "Sources/MyMacros/MyMacros.swift", "let macro = 2\n");
    let macro_edited =
        macro_executable_action(&config, &macro_unit("MacroSample", "MyMacros"), &trust)
            .expect("the edited macro plans");
    assert_ne!(
        macro_action.key(),
        macro_edited.key(),
        "the macro source edit moves the macro action's key"
    );
    let with_second = swiftc_action(&config, &dependent_unit(macro_edited.key()))
        .expect("the dependent plans over the edited macro build");
    assert_ne!(
        with_first.key(),
        with_second.key(),
        "the macro key edit moves the dependent's key (constructive trace)"
    );
}

/// The end-to-end run: the macro action and its dependent execute through
/// the scheduler graph over the `FakeDriver` seam, macro first.
#[test]
fn a1_macro_and_dependent_execute_end_to_end() {
    let root = common::scratch("a1-e2e");
    exec::put(&root, "Sources/MyMacros/MyMacros.swift", "let macro = 1\n");
    exec::put(&root, "Sources/App/App.swift", "let app = 1\n");

    let trust = MacroTrust::from_manifest(
        &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED).expect("manifest parses"),
    );
    let driver = StdArc::new(CountingDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-emit-executable", "-module-name", "MyMacros"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/macros/MyMacros/MyMacros",
            b"plugin(MyMacros)".to_vec(),
        ),
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/App/Sources/App/App.o", b"obj(app)".to_vec())
        .creates("build/App/App.swiftmodule", b"module(app)".to_vec()),
    ]));
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        driver: StdArc::clone(&driver) as StdArc<dyn ToolDriver>,
        ..common::config(&root, StdArc::new(FakeDriver::new(Vec::new())))
    };
    let macro_action =
        macro_executable_action(&config, &macro_unit("MacroSample", "MyMacros"), &trust)
            .expect("the trusted macro plans");
    let dependent = swiftc_action(
        &config,
        &SwiftUnit {
            swift_module_deps: Vec::new(),
            module_name: "App".to_owned(),
            sources: vec!["Sources/App/App.swift".to_owned()],
            module_map: None,
            imported_modules: Vec::new(),
            min_os: "13.0".to_owned(),
            platform: "macos".to_owned(),
            settings: BTreeMap::new(),
            parse_as_library: false,
            num_threads: None,
            module_inputs: Vec::new(),
            macro_plugins: vec![MacroPluginInput {
                module: "MyMacros".to_owned(),
                executable: "build/macros/MyMacros/MyMacros".to_owned(),
                key: macro_action.key(),
            }],
            bridging_header: None,
            overlay: None,
        },
    )
    .expect("the dependent plans");

    let mut graph = ActionGraph::default();
    graph
        .add(StdArc::new(macro_action) as StdArc<dyn Action>)
        .expect("the macro id is unique");
    graph
        .add(StdArc::new(dependent) as StdArc<dyn Action>)
        .expect("the dependent id is unique");
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    let store = StdArc::new(hbr_cas::CasStore::open(&cache_dir).expect("CAS opens"));
    let cache_provider: StdArc<dyn CacheProvider> = StdArc::new(CasCache::new(
        StdArc::clone(&store),
        hbr_cas::ActionCache::open(&cache_dir).expect("action cache opens"),
    ));
    let build_id = BuildId::parse("hm44-a1").expect("valid id");
    let journal = StdArc::new(Journal::open(&cache_dir, &build_id).expect("journal opens"));
    std::fs::create_dir_all(root.join("build/tmp")).expect("scratch dir");
    let report = tokio::runtime::Runtime::new()
        .expect("runtime starts")
        .block_on(
            Scheduler::new(
                StdArc::new(graph),
                cache_provider,
                journal,
                2,
                build_id,
                &root.join("build/tmp"),
            )
            .with_driver(StdArc::clone(&driver) as StdArc<dyn ToolDriver>)
            .run(),
        )
        .expect("the macro build runs end to end");
    assert!(
        report.is_success(),
        "the macro build succeeds: {:?}",
        report.diagnostics
    );
    assert_eq!(
        driver.calls.load(Ordering::Relaxed),
        2,
        "the macro executable and the dependent compile both ran"
    );
    assert!(
        root.join("build/macros/MyMacros/MyMacros").exists(),
        "the macro executable landed at the deterministic path"
    );
}

/// A2: the planned macro build is root-independent (R0) — identical keys
/// and normalized argv from two different checkout roots — and identical
/// faked products digest identically. The binary-level nondeterminism
/// source (`LC_UUID` + ad-hoc signature at real link time) is reported by
/// ADR-0019 (`docs/adr/0019-s14-macro-plugin-determinism.md`); the key
/// contract never consumes binary bytes.
#[test]
fn a2_macro_builds_across_roots_are_r0_stable() {
    let root_a = common::scratch("a2-root-a");
    let root_b = common::scratch("a2-root-b");
    assert_ne!(root_a, root_b, "the two planning roots differ");
    // Identical fixture bytes at both roots: the R0 premise.
    for root in [&root_a, &root_b] {
        exec::put(root, "Sources/MyMacros/MyMacros.swift", "let macro = 1\n");
    }

    let trust = MacroTrust::from_manifest(
        &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED).expect("manifest parses"),
    );
    let unit = macro_unit("MacroSample", "MyMacros");
    let action_a = macro_executable_action(
        &common::config(&root_a, StdArc::new(FakeDriver::new(Vec::new()))),
        &unit,
        &trust,
    )
    .expect("root A plans");
    let action_b = macro_executable_action(
        &common::config(&root_b, StdArc::new(FakeDriver::new(Vec::new()))),
        &unit,
        &trust,
    )
    .expect("root B plans");

    assert_eq!(
        action_a.key().to_string(),
        action_b.key().to_string(),
        "the macro action key is identical across checkout roots (R0)"
    );
    assert_eq!(
        action_a.normalized_argv(),
        action_b.normalized_argv(),
        "the normalized argv carries no checkout path"
    );

    // Identical products digest identically: run both actions over faked
    // executables with the same bytes and compare the payloads.
    let bytes = b"plugin(MyMacros)".to_vec();
    let run = |root: &std::path::Path| {
        let driver = StdArc::new(FakeDriver::new(vec![
            ScriptStep::new(
                &["swiftc", "-emit-executable"],
                ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates("build/macros/MyMacros/MyMacros", bytes.clone()),
        ]));
        let config = CompileConfig {
            jobs: 0,
            swift_module_closure: Vec::new(),
            driver: StdArc::clone(&driver) as StdArc<dyn ToolDriver>,
            ..common::config(root, StdArc::new(FakeDriver::new(Vec::new())))
        };
        let action = macro_executable_action(
            &config,
            &macro_unit("MacroSample", "MyMacros"),
            &MacroTrust::from_manifest(
                &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED)
                    .expect("manifest parses"),
            ),
        )
        .expect("plans");
        let ctx = exec::exec_ctx(root);
        action.run(&ctx).expect("the faked macro build runs")
    };
    let payload_a = run(&root_a).payload;
    let payload_b = run(&root_b).payload;
    assert_eq!(
        payload_a, payload_b,
        "identical macro products from different roots digest identically"
    );
}

/// A3: an untrusted macro package fails closed with a diagnostic naming
/// the trust setting (`[macros] trusted` in `hobereau.toml`).
#[test]
fn a3_untrusted_macro_package_fails_closed_naming_the_trust_setting() {
    let root = common::scratch("a3-untrusted");
    // The positive control needs the source on disk; the refusal itself
    // happens before any digesting.
    exec::put(&root, "Sources/MyMacros/MyMacros.swift", "let macro = 1\n");
    let trust = MacroTrust::from_manifest(
        &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_UNTRUSTED).expect("manifest parses"),
    );
    let config = common::config(&root, StdArc::new(FakeDriver::new(Vec::new())));
    let Err(error) =
        macro_executable_action(&config, &macro_unit("UntrustedPkg", "MyMacros"), &trust)
    else {
        panic!("an untrusted macro package must refuse to plan");
    };
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code().to_string(),
        "HBR-3101",
        "the refusal carries the macro-trust diagnostic"
    );
    assert!(
        diagnostic.message().contains("[macros] trusted"),
        "the diagnostic names the trust setting"
    );
    assert!(
        diagnostic.message().contains("UntrustedPkg"),
        "the diagnostic names the untrusted package"
    );

    // Positive control: the trusted package plans over the same policy.
    let trusted = macro_executable_action(
        &config,
        &macro_unit("MacroSample", "MyMacros"),
        &MacroTrust::from_manifest(
            &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED).expect("manifest parses"),
        ),
    );
    assert!(
        trusted.is_ok(),
        "the trusted package plans: {:?}",
        trusted.err().map(|e| e.diagnostic().message().to_owned())
    );
}

/// A4: toolchain-provided plugins are discovered via the toolchain model
/// (`hbr-toolchain`'s `probe` over the real `DEVELOPER_DIR` contract), not
/// hard-coded paths: the argv paths come from the probe, and the key side
/// drops the toolchain paths (their identity rides the toolchain
/// fingerprint).
#[test]
fn a4_toolchain_plugins_are_discovered_via_the_toolchain_model() {
    let root = common::scratch("a4-toolchain");
    let dev_dir = root.join("toolchain-dev");
    let toolchain_dir = dev_dir.join("Toolchains/XcodeDefault.xctoolchain");
    let plugin_dir = toolchain_dir.join("usr/lib/swift/host/pm");
    std::fs::create_dir_all(&plugin_dir).expect("the fake toolchain tree is creatable");
    std::fs::write(plugin_dir.join("SwiftTesting"), b"plugin(swift-testing)").expect("plugin 1");
    std::fs::write(plugin_dir.join("Observation"), b"plugin(observation)").expect("plugin 2");

    let env = BTreeMap::from([("DEVELOPER_DIR".to_owned(), dev_dir.display().to_string())]);
    let layout =
        probe(&env, &FakeDriver::new(Vec::new())).expect("the probe reads the fake toolchain");
    let plugins = discover_toolchain_plugins(&layout);
    let names: Vec<&str> = plugins.iter().map(|plugin| plugin.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["Observation", "SwiftTesting"],
        "discovery enumerates the toolchain's plugin executables, sorted"
    );
    for plugin in &plugins {
        assert!(
            plugin.path.starts_with(&toolchain_dir),
            "a discovered plugin sits inside the probed toolchain: {plugin:?}"
        );
    }

    // The dependent's argv carries the discovered paths; the KEY side
    // drops them (toolchain identity rides the fingerprint): moving the
    // toolchain to a second root with the same fingerprint leaves the key
    // untouched.
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        toolchain_plugins: plugins.clone(),
        ..common::config(&root, StdArc::new(FakeDriver::new(Vec::new())))
    };
    let unit = SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "App".to_owned(),
        sources: vec!["Sources/App/App.swift".to_owned()],
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings: BTreeMap::new(),
        parse_as_library: false,
        num_threads: None,
        module_inputs: Vec::new(),
        macro_plugins: Vec::new(),
        bridging_header: None,
        overlay: None,
    };
    exec::put(&root, "Sources/App/App.swift", "let app = 1\n");
    let action = swiftc_action(&config, &unit).expect("the dependent plans");
    let argv = action.argv();
    // Every discovered plugin rides one `-external-plugin-path <path>#<name>`
    // pair; compare the whole pair set (order-stable, sorted by name).
    let mut pairs: Vec<(String, String)> = argv
        .windows(2)
        .filter(|pair| pair[0] == "-external-plugin-path")
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect();
    pairs.sort();
    let mut expected: Vec<(String, String)> = plugins
        .iter()
        .map(|plugin| {
            (
                "-external-plugin-path".to_owned(),
                format!("{}#{}", plugin.path.display(), plugin.name),
            )
        })
        .collect();
    expected.sort();
    assert_eq!(pairs, expected, "the discovered paths ride the argv");
    let normalized = action.normalized_argv();
    for plugin in &plugins {
        assert!(
            !normalized
                .iter()
                .any(|token| token.contains(&plugin.path.display().to_string())),
            "the toolchain path never enters the key rendering: {:?}",
            plugin.path
        );
    }

    // The discovery is honest on a toolchain without plugins: an empty
    // host-plugin directory yields an empty set, never a hard-coded
    // substitute.
    let empty_dev = root.join("toolchain-empty");
    let empty_toolchain = empty_dev.join("Toolchains/XcodeDefault.xctoolchain");
    std::fs::create_dir_all(&empty_toolchain).expect("the empty toolchain tree is creatable");
    let empty_layout = probe(
        &BTreeMap::from([("DEVELOPER_DIR".to_owned(), empty_dev.display().to_string())]),
        &FakeDriver::new(Vec::new()),
    )
    .expect("the empty probe reads");
    assert!(
        discover_toolchain_plugins(&empty_layout).is_empty(),
        "no plugins in the toolchain model, no plugins discovered"
    );
}

/// Smoke: the toolchain plugin type is name-comparable and clonable for
/// the config wiring.
#[test]
fn toolchain_plugin_helpers_are_deterministic() {
    let plugin = ToolchainPlugin {
        name: "SwiftTesting".to_owned(),
        path: PathBuf::from("/toolchain/SwiftTesting"),
    };
    assert_eq!(plugin.name, "SwiftTesting");
    assert_eq!(plugin.clone().name, plugin.name);
}

/// The macro action key must track the SDK identity even though the
/// `-sdk <root>` pair is dropped from the key preimage: the SDK
/// fingerprint is the key's SDK identity (the same contract the swift
/// compile key follows).
#[test]
fn macro_action_key_tracks_the_sdk_fingerprint() {
    let root = common::scratch("macro-sdk-key");
    lower_fixture(&root);
    let trust = MacroTrust::from_manifest(
        &hbr_model::Manifest::from_toml_str(MANIFEST_TOML_TRUSTED).expect("manifest parses"),
    );
    let unit = macro_unit("MacroSample", "MyMacros");
    let mut first = common::config(&root, StdArc::new(FakeDriver::new(Vec::new())));
    first.sdk_fingerprint = Some("sdk-a".to_owned());
    let mut second = first.clone();
    second.sdk_fingerprint = Some("sdk-b".to_owned());
    let a = macro_executable_action(&first, &unit, &trust).expect("the first key plans");
    let b = macro_executable_action(&second, &unit, &trust).expect("the second key plans");
    assert_ne!(
        a.key(),
        b.key(),
        "a different SDK fingerprint must produce a different macro action key"
    );
}
