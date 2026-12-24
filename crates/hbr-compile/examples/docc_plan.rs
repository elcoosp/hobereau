//! HM-114 — `DocC` documentation actions over the real seams: a fixture
//! target with a `.docc` catalog plans through the real `docc_plan` (the
//! symbol-graph extraction `swiftc -emit-symbol-graph` / `clang
//! -extract-api` argvs and the `docc convert` surface, every action keyed
//! in the A.6 `doc` domain over input digests), the actions run over the
//! §5.4 `ToolDriver` seam with the fake script (zero real tool
//! invocations on Linux), the convert output tree transforms under the
//! static hosting base path (the deterministic pass, digest-stable), and
//! the symbol-graph-only fallback synthesizes a minimal catalog for a
//! target without one (A3).
//!
//! Run: `cargo run -p hbr-compile --example docc_plan`

use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    CatalogDetection, CompileConfig, DoccOptions, SymbolGraphTool, apply_hosting_transform,
    detect_catalogs, docc_plan, docc_tree_digest,
};
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::ExecCtx;
use hbr_model::{Product, Target};

/// Writes `root`/`rel` with `text`, creating parent directories.
fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent is creatable");
    std::fs::write(&path, text).expect("fixture file is writable");
}

/// The fixture worktree: one Swift source, one C-family TU and a `.docc`
/// catalog under the source dir (the A1 shape).
fn fixture(root: &Path) -> Target {
    put(root, "Sources/App/App.swift", "struct App {}\n");
    put(root, "Sources/App/Shim.m", "int shim(void) { return 0; }\n");
    put(
        root,
        "Sources/App/Docs.docc/Info.plist",
        "<plist><dict><key>CFBundleIdentifier</key><string>app</string></dict></plist>",
    );
    put(root, "Sources/App/Docs.docc/App.md", "# App\n");
    Target::new(
        "App",
        Product::Application,
        vec![
            "Sources/App/App.swift".to_owned(),
            "Sources/App/Shim.m".to_owned(),
        ],
    )
}

fn main() {
    let root = std::env::temp_dir().join("hbr-compile-docc-plan-example");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch is creatable");
    let target = fixture(&root);

    // The auto-detection finds the catalog before anything is planned.
    let detection = detect_catalogs(&root, &target).expect("detection succeeds");
    println!("catalog detection: {detection:?}");

    // The scripted driver plays every tool at run time; the plan carries
    // it (the actions invoke the driver they were planned with).
    let scripted = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/docs/App/App.symbols.json", "{}"),
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates("build/docs/App/Shim.symbols.json", "{}"),
        ScriptStep::new(&["docc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                "build/docs/App/output/index.html",
                "<html><link rel=stylesheet href=\"/css/site.css\"></html>",
            )
            .creates(
                "build/docs/App/output/css/site.css",
                "body { color: red }\n",
            ),
    ]));
    let driver: Arc<dyn ToolDriver> = Arc::clone(&scripted) as Arc<dyn ToolDriver>;
    let config = CompileConfig {
        jobs: 0,
        swift_module_closure: Vec::new(),
        root: root.clone(),
        driver: Arc::clone(&driver),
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
    let plan = docc_plan(&config, &target, &DoccOptions::default()).expect("the plan is plannable");
    println!("— planned actions —\n{}", plan.rendered());
    let _ = SymbolGraphTool::Swift;

    // The run: the same script plays every tool, the actions read their
    // declared outputs back as payloads.
    let ctx = ExecCtx {
        build_id: "docc-example".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::clone(&scripted) as Arc<dyn ToolDriver>,
        sink: Arc::new(NullSink),
        cancel: hbr_graph::CancelToken::new(),
    };
    for action in &plan.actions {
        action.run(&ctx).expect("the action runs over the seam");
    }
    println!("tool invocations: {}", scripted.invocations().len());

    // The static hosting transform: deterministic, idempotent, digest
    // stable across roots (A2).
    let output = root.join("build/docs/App/output");
    let report = apply_hosting_transform(&output, "/docs").expect("the transform succeeds");
    let digest = docc_tree_digest(&output).expect("the tree is digestable");
    println!(
        "hosting: {} reference(s) rewritten across {} file(s); tree digest {digest}",
        report.rewritten, report.files,
    );

    // The A3 fallback: no catalog, symbol-graph-only docs.
    std::fs::remove_dir_all(root.join("Sources/App/Docs.docc")).expect("the catalog is removed");
    let fallback_target = Target::new(
        "App",
        Product::Application,
        vec!["Sources/App/App.swift".to_owned()],
    );
    assert!(matches!(
        detect_catalogs(&root, &fallback_target).expect("detection succeeds"),
        CatalogDetection::None
    ));
    let fallback = docc_plan(
        &config,
        &fallback_target,
        &DoccOptions {
            symbol_graph_only: true,
            ..DoccOptions::default()
        },
    )
    .expect("the fallback plans");
    let synthesized = fallback.synthesized_catalog.expect("synthesized");
    println!(
        "symbol-graph-only: synthesized {} ({} file(s), Info.plist carries the identity)",
        synthesized.catalog_rel,
        synthesized.files.len(),
    );
}

/// The no-op sink (the example reads tool behavior, not journal output).
struct NullSink;

impl hbr_events::EventSink for NullSink {
    fn emit(&self, _event: hbr_events::Event) {}
}
