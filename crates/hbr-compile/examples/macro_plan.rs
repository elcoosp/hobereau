//! HM-44 — Swift macros and compiler plugins over the REAL seams: a
//! fixture package lowers through the real `hbr-swiftpm` lowering
//! (`parse_manifest` + `lower_package_at`, the `.macro` target arrives as
//! `Product::Macro`), the trust policy parses the real `[macros]`
//! `trusted` manifest setting (`hbr-model`), the macro target plans as a
//! host-platform `swiftc -emit-executable` action keyed in the A.6
//! `plugin` domain over the R0 host-tool contract (ADR-0019: repo-relative
//! argv, both prefix maps, deterministic output; the key is identical from
//! any checkout root), and the dependent's compile argv loads the plugin
//! with `-load-plugin-executable`. Toolchain-provided plugins come from
//! the probed toolchain model (A4). Everything runs over the §5.4
//! `ToolDriver` seam with fake tools — zero real invocations on Linux.
//!
//! Run: `cargo run -p hbr-compile --example macro_plan`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    CompileConfig, MacroPluginInput, MacroTrust, MacroUnit, SwiftUnit, macro_executable_action,
    swiftc_action,
};
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::Action;
use hbr_model::Product;
use hbr_swiftpm::{lower_package_at, parse_manifest};

/// The fixture package: one `.macro` target and one library target
/// depending on it.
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

/// The demo manifest: the trust policy names the fixture package (A3).
const MANIFEST_TOML: &str = r#"[project]
name = "Sample"
platforms = ["macos"]
min_os = "13.0"

[macros]
trusted = ["MacroSample"]
"#;

/// A scripted fake swiftc: the macro build writes the plugin executable,
/// the dependent compile writes its object and interface — the same
/// creates contract the real tool honors per the output-file-map.
fn fake_script() -> FakeDriver {
    FakeDriver::new(vec![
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
    ])
}

fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().expect("parent dir")).expect("fixture dir");
    std::fs::write(&path, text).expect("fixture file");
}

/// The no-op sink for direct `Action::run` drives (the assertions read
/// tool behavior, not journal output).
struct NullSink;

impl hbr_events::EventSink for NullSink {
    fn emit(&self, _event: hbr_events::Event) {}
}

/// The demo `CompileConfig` over the given root and driver.
fn demo_config(root: &Path, driver: Arc<dyn ToolDriver>) -> CompileConfig {
    CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        root: root.to_path_buf(),
        driver,
        toolchain_fingerprint: "example-toolchain-fingerprint".to_owned(),
        sdk_fingerprint: None,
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
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-macro-plan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root");
    put(&root, "Package.swift", PACKAGE_SWIFT);
    put(&root, "Sources/MyMacros/MyMacros.swift", "let macro = 1\n");
    put(&root, "Sources/App/App.swift", "let app = 1\n");

    // The REAL lowering: the `.macro` target arrives as Product::Macro.
    let manifest = parse_manifest(PACKAGE_SWIFT).expect("the fixture package parses");
    let lowered = lower_package_at(&root, &manifest, None).expect("the fixture package lowers");
    let macro_target = lowered
        .targets
        .iter()
        .find(|target| target.name == "MyMacros")
        .expect("the macro target lowers");
    println!("lowered targets:");
    for target in &lowered.targets {
        println!(
            "  {:>10} -> {:?}",
            target.name,
            Product::from_name(target.product.as_str()).expect("round-trips")
        );
    }

    // The REAL trust policy: parsed from the [macros] trusted manifest
    // setting. Deny-all by default — flip the fixture package out of the
    // list and the plan refuses with HBR-3101.
    let parsed_manifest = hbr_model::Manifest::from_toml_str(MANIFEST_TOML).expect("parses");
    let trust = MacroTrust::from_manifest(&parsed_manifest);

    let driver = Arc::new(fake_script()) as Arc<dyn ToolDriver>;
    let config = demo_config(&root, Arc::clone(&driver));

    // A1, host-platform half: no -target, no -sdk, no module cache.
    let macro_action = macro_executable_action(
        &config,
        &MacroUnit {
            package: "MacroSample".to_owned(),
            module_name: macro_target.name.clone(),
            sources: macro_target.sources.clone(),
            settings: BTreeMap::new(),
            dependencies: Vec::new(),
        },
        &trust,
    )
    .expect("the trusted macro plans");
    println!("\nmacro argv (host action):");
    for token in macro_action.argv() {
        println!("  {token}");
    }

    // Run the macro action over the driver seam (fake swiftc).
    let ctx = hbr_graph::ExecCtx {
        build_id: "macro-plan-example".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        sink: Arc::new(NullSink),
        cancel: hbr_graph::CancelToken::new(),
    };
    let output = hbr_graph::Action::run(&macro_action, &ctx).expect("the macro build runs");
    println!(
        "\nmacro executable: {} bytes at build/macros/MyMacros/MyMacros, key {}",
        output.payload.len(),
        macro_action.key()
    );

    // A1, dependent half: -load-plugin-executable plus the constructive
    // trace (the macro action's key rides the dependent's key).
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
    let position = argv
        .iter()
        .position(|token| token == "-load-plugin-executable")
        .expect("the dependent loads the plugin");
    println!(
        "\ndependent plugin edge: {} {}",
        argv[position],
        argv[position + 1]
    );
    println!(
        "dependent graph deps: {:?}",
        dependent
            .deps()
            .iter()
            .map(hbr_graph::ActionId::as_str)
            .collect::<Vec<_>>()
    );

    // A2: the SAME unit planned from a different checkout root carries an
    // identical key (R0; ADR-0019 is the binary-level nondeterminism
    // report).
    let twin = cross_root_twin(&root, &trust);
    println!(
        "\nA2: cross-root keys equal: {}",
        twin.key() == macro_action.key()
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Plans the same macro unit from a second checkout root (the A2 demo).
fn cross_root_twin(root: &Path, trust: &MacroTrust) -> hbr_compile::MacroAction {
    let other_root = root.join("../hbr-macro-plan-other-root");
    std::fs::create_dir_all(&other_root).expect("other root");
    put(
        &other_root.canonicalize().expect("other root resolves"),
        "Sources/MyMacros/MyMacros.swift",
        "let macro = 1\n",
    );
    let twin = macro_executable_action(
        &demo_config(
            &other_root.canonicalize().expect("other root resolves"),
            Arc::new(FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>,
        ),
        &MacroUnit {
            package: "MacroSample".to_owned(),
            module_name: "MyMacros".to_owned(),
            sources: vec!["Sources/MyMacros/MyMacros.swift".to_owned()],
            settings: BTreeMap::new(),
            dependencies: Vec::new(),
        },
        trust,
    )
    .expect("the twin plans");
    let _ = std::fs::remove_dir_all(&other_root);
    twin
}
