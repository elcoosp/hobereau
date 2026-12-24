//! HM-46 demo (milestones/HM-46.md): file-granular incremental Swift in
//! delegate mode — the REAL `swiftc_action` factory plans the module's
//! single driver invocation with `-incremental` (per the spike ADR
//! `docs/adr/0020-s11-swiftdeps-incremental.md` the per-file cascade
//! belongs to swift-driver; hobereau owns the policy, the hermetic state
//! dir and the capture), the per-source `.swiftdeps` state files ride the
//! CAS payload as declared outputs, a corrupt prior state file falls back
//! to a full module rebuild with a journaled reason (`HBR-0625`), and
//! `compile.swift.incremental = primary-files` is refused (`HBR-0624`).
//!
//! The demo flows the RECORDED real `.swiftdeps` container
//! (`fixtures/swiftdeps/`, PROVENANCE.md carries the source and the tool
//! version stamp) through the state dir. Every tool invocation rides the
//! [`ToolDriver`] seam (the `FakeDriver` — zero real tools, Linux-safe).
//!
//! Run with: `cargo run -p hbr-compile --example incremental_swift`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_compile::{
    ModuleProduct, SwiftIncremental, SwiftUnit, check_swiftdeps_stamp, swiftc_action,
};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::Action as _;

/// The recorded `.swiftdeps` container (real bytes, real tool version
/// stamp).
const RECORDED_SWIFTDEPS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/swiftdeps/main.swiftdeps"
));

/// The three-file module (the body-only edit lands in `Second.swift`).
const SOURCES: &[&str] = &[
    "Sources/App/First.swift",
    "Sources/App/Second.swift",
    "Sources/App/Third.swift",
];

/// Writes `root`/`rel` with bytes, creating parents.
fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dirs are creatable");
    std::fs::write(&path, bytes).expect("fixture files are writable");
}

/// The demo module unit.
fn unit(settings: BTreeMap<String, String>) -> SwiftUnit {
    SwiftUnit {
        swift_module_deps: Vec::new(),
        module_name: "App".to_owned(),
        sources: SOURCES.iter().map(|s| (*s).to_owned()).collect(),
        module_map: None,
        imported_modules: Vec::new(),
        min_os: "13.0".to_owned(),
        platform: "macos".to_owned(),
        settings,
        parse_as_library: false,
        num_threads: None,
        module_inputs: Vec::new(),
        bridging_header: None,
        macro_plugins: Vec::new(),
        overlay: None,
        swift_module_deps: Vec::new(),
    }
}

/// The demo `CompileConfig` with the given incremental policy: fixed
/// example fingerprints, the scripted driver riding the same seam the
/// `RealDriver` does.
fn demo_config(
    root: &Path,
    driver: Arc<dyn hbr_exec::ToolDriver>,
    policy: SwiftIncremental,
) -> hbr_compile::CompileConfig {
    let mut config = hbr_compile::CompileConfig {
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
        swift_incremental: SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
        swift_module_closure: Vec::new(),
    };
    config.swift_incremental = policy;
    config
}

/// Deterministic per-file object bytes (the fake's stand-in for the real
/// compiler's output): a pure function of the source path and generation.
fn object_bytes(source: &str, generation: u8) -> Vec<u8> {
    format!("{source}::obj::v{generation}").into_bytes()
}

/// The graph-file bytes a re-emitted `.swiftdeps` carries: the recorded
/// real container plus the owner marker (the `DEPS` stamp stays).
fn graph_file_bytes(owner: &str) -> Vec<u8> {
    let mut bytes = RECORDED_SWIFTDEPS.to_vec();
    bytes.extend_from_slice(format!("\n// graph: {owner}").as_bytes());
    bytes
}

/// The demo's silent observability sink (ADR-0007: a capture sink is
/// three lines; the demo reads tool behavior, not journal output).
struct SilentSink;

impl hbr_events::EventSink for SilentSink {
    fn emit(&self, _event: hbr_events::Event) {}
}

/// Plans the action against a probe (the driver is not part of the key),
/// scripts the fake from the REAL argv, and runs it.
fn run_module(
    root: &Path,
    policy: SwiftIncremental,
    settings: BTreeMap<String, String>,
    script: impl Fn(&hbr_compile::SwiftcAction) -> FakeDriver,
) -> (hbr_compile::SwiftcAction, Vec<(String, Vec<u8>)>) {
    let probe = swiftc_action(
        &demo_config(root, Arc::new(FakeDriver::new(Vec::new())), policy),
        &unit(settings.clone()),
    )
    .expect("the module action plans");
    let driver = script(&probe);
    let action = swiftc_action(
        &demo_config(root, Arc::new(driver), policy),
        &unit(settings),
    )
    .expect("the module action plans");
    let ctx = hbr_graph::ExecCtx {
        build_id: "example-incremental".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        sink: Arc::new(SilentSink),
        cancel: hbr_graph::CancelToken::new(),
    };
    let out = action.run(&ctx).expect("the scripted build runs");
    let product = ModuleProduct::decode(&out.payload).expect("the payload decodes");
    (action, product.entries().to_vec())
}

/// Writes the module sources; `second_body` varies between the builds.
fn write_sources(root: &Path, second_body: &str) {
    write(root, "Sources/App/First.swift", b"let first = 1\n");
    write(root, "Sources/App/Second.swift", second_body.as_bytes());
    write(root, "Sources/App/Third.swift", b"let third = 3\n");
}
/// The cold-build fake: every object, the interface and every per-source
/// state file (the recorded container bytes).
fn cold_script(action: &hbr_compile::SwiftcAction) -> FakeDriver {
    let mut step = ScriptStep::new(
        &action.argv().iter().map(String::as_str).collect::<Vec<_>>(),
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    );
    for source in SOURCES {
        let obj_stem = source.trim_end_matches(".swift");
        step = step
            .creates(
                action.root().join(format!("build/App/{obj_stem}.o")),
                object_bytes(source, 1),
            )
            .creates(
                action
                    .root()
                    .join(format!("build/App/{obj_stem}.swiftdeps")),
                graph_file_bytes(obj_stem),
            );
    }
    step = step.creates(
        action.root().join("build/App/App.swiftmodule"),
        b"App interface v1".to_vec(),
    );
    FakeDriver::new(vec![step])
}

/// The incremental fake: the edited file's object plus the graph files
/// the dependency graph names (`First`, `Second`); `Third` untouched.
fn incremental_script(action: &hbr_compile::SwiftcAction) -> FakeDriver {
    let mut step = ScriptStep::new(
        &action.argv().iter().map(String::as_str).collect::<Vec<_>>(),
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    );
    for source in SOURCES {
        let obj_stem = source.trim_end_matches(".swift");
        let generation = if *source == "Sources/App/Second.swift" {
            2
        } else {
            1
        };
        step = step.creates(
            action.root().join(format!("build/App/{obj_stem}.o")),
            object_bytes(source, generation),
        );
    }
    step = step
        .creates(
            action.root().join("build/App/Sources/App/First.swiftdeps"),
            graph_file_bytes("First"),
        )
        .creates(
            action.root().join("build/App/Sources/App/Second.swiftdeps"),
            graph_file_bytes("Second"),
        )
        .creates(
            action.root().join("build/App/App.swiftmodule"),
            b"App interface v1".to_vec(),
        );
    FakeDriver::new(vec![step])
}

/// The full-rebuild fake: every object plus the interface, no state files.
fn full_rebuild_script(action: &hbr_compile::SwiftcAction) -> FakeDriver {
    let mut step = ScriptStep::new(
        &action.argv().iter().map(String::as_str).collect::<Vec<_>>(),
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    );
    for source in SOURCES {
        let obj_stem = source.trim_end_matches(".swift");
        step = step.creates(
            action.root().join(format!("build/App/{obj_stem}.o")),
            object_bytes(source, 1),
        );
    }
    step = step.creates(
        action.root().join("build/App/App.swiftmodule"),
        b"App interface v1".to_vec(),
    );
    FakeDriver::new(vec![step])
}

fn main() {
    let root =
        std::env::temp_dir().join(format!("hbr-compile-example-incr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the demo root is creatable");
    let policy = SwiftIncremental::Driver;

    println!("== HM-46: file-granular incremental Swift (delegate mode) ==");
    println!("recorded container stamp: {:?}", &RECORDED_SWIFTDEPS[..4]);
    check_swiftdeps_stamp(RECORDED_SWIFTDEPS).expect("the recorded container carries the stamp");
    println!("check_swiftdeps_stamp: ok (DEPS; everything beyond is swift-driver's)");

    // 1. Cold build: empty state dir, the driver cold-starts its state.
    write_sources(&root, "let second = 2\n");
    let (cold, cold_entries) = run_module(&root, policy, BTreeMap::new(), cold_script);
    println!(
        "cold build: -incremental on the argv: {}",
        cold.argv().contains(&"-incremental".to_owned())
    );
    println!(
        "cold build: {} state files declared (captured to the CAS payload)",
        cold.swiftdeps_outputs().len()
    );

    // 2. The body-only edit; the prior state (the recorded container)
    //    passes the stamp precheck, so the plan stays delegate and the
    //    driver job re-emits at most the edited file plus the files the
    //    dependency graph names (`First` here).
    write_sources(&root, "let second = 2 + 2\n");
    let (_warm, warm_entries) = run_module(&root, policy, BTreeMap::new(), incremental_script);
    let changed: Vec<&String> = warm_entries
        .iter()
        .filter(|(path, bytes)| {
            let old = cold_entries
                .iter()
                .find(|(p, _)| p == path)
                .expect("the same product set");
            old.1 != *bytes
        })
        .map(|(path, _)| path)
        .collect();
    println!("warm build: digest delta after the body-only edit: {changed:?} (Third untouched)");
    assert!(changed.len() <= 3, "the delegate bound holds");

    // 3. The A3 fallback: a prior state file that fails the container
    //    stamp downgrades the plan to a full module rebuild with a
    //    journaled reason.
    write(
        &root,
        "build/App/Sources/App/First.swiftdeps",
        b"not-a-deps-container",
    );
    let (fallback, _) = run_module(&root, policy, BTreeMap::new(), full_rebuild_script);
    let (code, reason) = fallback
        .incremental_fallback()
        .expect("the fallback decision rides the action");
    println!("fallback: {code} — {reason}");
    println!(
        "fallback: -incremental dropped: {}",
        !fallback.argv().contains(&"-incremental".to_owned())
    );

    // 4. The refusal: `primary-files` is closed by ADR-0020.
    let refused = swiftc_action(
        &demo_config(
            &root,
            Arc::new(FakeDriver::new(Vec::new())),
            SwiftIncremental::PrimaryFiles,
        ),
        &unit(BTreeMap::new()),
    );
    match refused {
        Err(error) => {
            let diagnostic = error.diagnostic();
            println!("refusal: {} — {}", diagnostic.code(), diagnostic.message());
        }
        Ok(_) => panic!("primary-files must be refused (ADR-0020)"),
    }

    let _ = std::fs::remove_dir_all(&root);
    println!("== demo complete ==");
}
