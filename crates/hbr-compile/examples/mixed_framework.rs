//! HM-43 — the mixed `ObjC`/Swift framework lowering over a scratch worktree:
//! the phase-ordered plan (clang modules for Swift first, the swift module
//! emitting the generated `-Swift.h`, dependent `ObjC` TUs after), the
//! bridging header as a swift key input, the deterministic root-independent
//! VFS overlay for the framework headers (public + private + module map —
//! no copies), the C++ interop flags (`-cxx-interoperability-mode` +
//! `-Xcc -std=`) and the identifier modifier. Every tool invocation rides
//! the §5.4 `ToolDriver` seam through scripted fakes — zero real
//! invocations on Linux.
//!
//! Run: `cargo run -p hbr-compile --example mixed_framework`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    CompileConfig, MixedTargetPlan, SwiftcAction, mixed_target_plan, sanitize_module_name,
};
use hbr_events::{Event, EventSink};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{Action, ExecCtx};
use hbr_model::{Product, Target};

/// The scripted fake: every `clang` invocation exits 0 and creates its
/// declared objects, every `swiftc` invocation exits 0 and creates the
/// module's products — so the e2e drive below runs the swift module action
/// and both `ObjC` TUs without any real toolchain.
fn fake_script() -> Arc<FakeDriver> {
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["clang"], ToolResponse::default())
            .creates(
                "build/MyKit/Sources/MyKit/ObjcUser.o",
                "pretend objc object\n",
            )
            .creates(
                "build/MyKit/Sources/MyKit/PlainObjc.o",
                "pretend objc object\n",
            ),
        ScriptStep::new(&["swiftc"], ToolResponse::default())
            .creates(
                "build/MyKit/Sources/MyKit/MyKit.o",
                "pretend swift object\n",
            )
            .creates("build/MyKit/MyKit.swiftmodule", "pretend interface\n")
            .creates("build/MyKit/MyKit-Swift.h", "@interface MyKit; end\n"),
    ]))
}

/// The no-op event sink for the direct `Action::run` drive: the demo reads
/// tool behavior, not journal output.
struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: Event) {}
}

/// Writes `root`/`rel` with `text`, creating parent directories.
fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(&path, text).expect("write");
}

/// The scratch worktree fixture: sources, the bridging header and the
/// framework headers (public, private, module map).
fn fixture(root: &Path) {
    put(root, "Sources/MyKit/MyKit.swift", "public let kit = 1\n");
    put(
        root,
        "Sources/MyKit/ObjcUser.m",
        "#import \"MyKit-Swift.h\"\nint user(void) { return 1; }\n",
    );
    put(
        root,
        "Sources/MyKit/PlainObjc.m",
        "#import <Foundation/Foundation.h>\nint plain(void) { return 2; }\n",
    );
    put(
        root,
        "Sources/MyKit/Bridging-Header.h",
        "#import <Foundation/Foundation.h>\n",
    );
    put(root, "Sources/MyKit/Headers/MyKit.h", "int kit_header;\n");
    put(
        root,
        "Sources/MyKit/PrivateHeaders/Secret.h",
        "int secret_header;\n",
    );
    put(
        root,
        "Sources/MyKit/Headers/module.modulemap",
        "framework module MyKit { umbrella header \"MyKit.h\" }\n",
    );
}

/// The mixed framework fixture target (bridging header + C++ interop
/// settings on the target layer).
fn mixed_target() -> Target {
    Target::new(
        "MyKit",
        Product::Framework,
        vec![
            "Sources/MyKit/ObjcUser.m".to_owned(),
            "Sources/MyKit/PlainObjc.m".to_owned(),
            "Sources/MyKit/MyKit.swift".to_owned(),
        ],
    )
    .with_headers(vec![
        "Sources/MyKit/Headers/MyKit.h".to_owned(),
        "Sources/MyKit/PrivateHeaders/Secret.h".to_owned(),
        "Sources/MyKit/Headers/module.modulemap".to_owned(),
    ])
    .with_settings(BTreeMap::from([
        (
            "SWIFT_OBJC_BRIDGING_HEADER".to_owned(),
            "Sources/MyKit/Bridging-Header.h".to_owned(),
        ),
        ("SWIFT_OBJC_INTEROP_MODE".to_owned(), "objcxx".to_owned()),
        (
            "CLANG_CXX_LANGUAGE_STANDARD".to_owned(),
            "gnu++20".to_owned(),
        ),
    ]))
}

/// The compile config over the scripted fakes (the §5.4 seam).
fn compile_config(root: &Path, driver: &Arc<FakeDriver>) -> CompileConfig {
    let mut stack = hbr_model::SettingsStack::new();
    stack.push_layer(hbr_model::layer_names::TARGET, mixed_target().settings);
    CompileConfig {
        swift_module_closure: Vec::new(),
        root: root.to_path_buf(),
        driver: Arc::clone(driver) as Arc<dyn hbr_exec::ToolDriver>,
        toolchain_fingerprint: "example-toolchain-fingerprint".to_owned(),
        sdk_fingerprint: None,
        sdk_root: None,
        sdk: None,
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
        swift_module_closure: Vec::new(),
    }
}

/// Prints the identifier modifier and the phase order (A1).
fn print_order(plan: &MixedTargetPlan) {
    println!("== the identifier modifier ==");
    println!("  target MyKit -> module {}", sanitize_module_name("MyKit"));
    println!(
        "  target `10-Foot Kit` -> module {}",
        sanitize_module_name("10-Foot Kit")
    );
    println!("== the phase order (A1) ==");
    for phase in &plan.phases {
        for action in &phase.actions {
            println!("  [{:>7}] {}", phase.kind.as_str(), action.id().as_str());
        }
    }
}

/// Prints the generated-header contract and the A3 invalidation wiring.
fn print_header_contract(plan: &MixedTargetPlan, swift: &SwiftcAction) {
    println!("== the generated header (A1/A3) ==");
    println!(
        "  declared output: {:?}",
        swift.objc_header_path().expect("the -Swift.h")
    );
    for label in ["ObjcUser", "PlainObjc"] {
        let tu = plan
            .clang_units()
            .iter()
            .find(|tu| tu.id().as_str().contains(label))
            .expect("the TU");
        println!(
            "  {} deps: {:?}",
            tu.id().as_str(),
            tu.deps()
                .iter()
                .map(hbr_graph::ActionId::as_str)
                .collect::<Vec<_>>()
        );
    }
}

/// Prints the bridging header and the C++ interop argv highlights (A4).
fn print_flags(swift: &SwiftcAction) {
    println!("== the bridging header ==");
    println!(
        "  `-import-objc-header` on the swift argv: {:?}",
        swift
            .argv()
            .windows(2)
            .find(|w| w[0] == "-import-objc-header")
            .map(|w| &w[1])
    );
    println!("== the C++ interop argv (A4) ==");
    for element in swift.argv() {
        if element == "-cxx-interoperability-mode=default" || element == "-std=gnu++20" {
            println!("  swiftc argv: {element}");
        }
    }
}

/// Drives every action of the plan over the scripted fakes and prints the
/// settled outputs (the overlay and the generated header land on disk
/// before their consumers run — A2's write-before-invoke).
fn drive(plan: &MixedTargetPlan, root: &Path, driver: &Arc<FakeDriver>) {
    println!("== the e2e drive over the scripted fakes ==");
    let ctx = ExecCtx {
        build_id: "mixed-framework-example".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::clone(driver) as Arc<dyn hbr_exec::ToolDriver>,
        sink: Arc::new(NullSink),
        cancel: hbr_graph::CancelToken::new(),
    };
    for action in plan.actions() {
        let output = action.run(&ctx).expect("the action runs");
        println!(
            "  ran {} ({} payload bytes)",
            action.id().as_str(),
            output.payload.len()
        );
    }
    let header = std::fs::read_to_string(root.join("build/MyKit/MyKit-Swift.h"))
        .expect("the generated header lands on disk");
    println!("  -Swift.h on disk: {header:?}");
    if let Some(overlay) = &plan.overlay {
        let written = std::fs::read_to_string(root.join(&overlay.path))
            .expect("the overlay lands on disk before the tool runs");
        println!("  overlay bytes on disk: {}", written.len());
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-mixed-framework-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("scratch root");
    fixture(&root);

    let driver = fake_script();
    let config = compile_config(&root, &driver);
    let plan = mixed_target_plan(&config, &mixed_target(), None).expect("the mixed plan builds");
    let swift = plan.swift().expect("the swift module action");

    print_order(&plan);
    print_header_contract(&plan, swift);
    print_flags(swift);
    println!("== the VFS overlay (A2) ==");
    let overlay = plan.overlay.as_ref().expect("the framework overlay");
    println!("  file: {}", overlay.path);
    println!(
        "  bytes: {} (no checkout root inside)",
        overlay.content.len()
    );
    drive(&plan, &root, &driver);

    let _ = std::fs::remove_dir_all(&root);
    println!("mixed_framework example done (exit 0)");
}
