//! HM-46 acceptance pins: file-granular incremental Swift (delegate mode).
//!
//! Plan pins (milestones/HM-46.md, quoted verbatim in the tests below):
//! - A1 "A body-only edit in one file of an N-file module triggers at most
//!   that file's frontend job plus files the dependency graph names (T2
//!   with recorded .swiftdeps)."
//! - A2 "After any incremental build, verify shows output digests equal a
//!   clean build."
//! - A3 "A dependency-graph read failure falls back to a full module
//!   rebuild and journals the reason."
//!
//! The seams: the policy rides the REAL `CompileConfig` and the REAL
//! `swiftc_action` factory (the same argv synthesis the graph scheduler
//! runs; the scripted driver rides the same `config.driver` seam the
//! `RealDriver` does), the prior state files are the recorded `.swiftdeps`
//! container (`fixtures/swiftdeps/main.swiftdeps`, see its PROVENANCE.md)
//! whose `DEPS` stamp the precheck reads, and the per-file capture rides
//! the REAL `ModuleProduct` CAS payload. Per ADR-0020 (spike S11) hobereau
//! delegates the cascade to swift-driver (`driver` mode) and refuses
//! `primary-files` with a typed diagnostic; the fake driver stands in for
//! the tool edge only (T2), re-emitting exactly the files a delegate build
//! names, so the digest-delta bound is measurable over captured bytes.

mod common;

#[path = "common/exec.rs"]
mod exec;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use hbr_compile::{ModuleProduct, SwiftIncremental, SwiftUnit, SwiftcAction, swiftc_action};
use hbr_events::{Event, EventSink};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_graph::{Action as _, ActionOutput, ExecCtx};

/// The recorded `.swiftdeps` container (real bytes, real tool version
/// stamp — PROVENANCE.md).
const RECORDED_SWIFTDEPS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/swiftdeps/main.swiftdeps"
));

/// The three-file module under test (N=3; the body-only edit lands in
/// `Sources/App/Second.swift`).
const SOURCES: &[&str] = &[
    "Sources/App/First.swift",
    "Sources/App/Second.swift",
    "Sources/App/Third.swift",
];

/// One swift unit for the `App` module over [`SOURCES`] with the given
/// settings.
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
    }
}

/// A config with the given incremental policy (every other field the
/// harness default). The driver rides the SAME seam the real tool does —
/// the action runs with `config.driver`.
fn config_with(
    root: &Path,
    driver: Arc<dyn hbr_exec::ToolDriver>,
    policy: SwiftIncremental,
) -> hbr_compile::CompileConfig {
    let mut config = common::config(root, driver);
    config.swift_incremental = policy;
    config
}

/// Writes `root`/`rel` with raw bytes, creating parent directories (the
/// corrupt-container fixture).
fn put_bytes(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dir is creatable");
    std::fs::write(&path, bytes).expect("fixture file is writable");
}

/// Writes the module sources; `second_body` varies between the two builds
/// (the body-only edit).
fn write_sources(root: &Path, second_body: &str) {
    exec::put(root, "Sources/App/First.swift", "let first = 1\n");
    exec::put(root, "Sources/App/Second.swift", second_body);
    exec::put(root, "Sources/App/Third.swift", "let third = 3\n");
}

/// Deterministic per-file object bytes: a pure function of the source path
/// and generation (the fake's stand-in for the real compiler's output).
fn object_bytes(source: &str, generation: u8) -> Vec<u8> {
    format!("{source}::obj::v{generation}").into_bytes()
}

/// The `.swiftdeps` bytes a re-emitted graph file carries: the real
/// recorded container plus the owner's name marker (the stamp precheck
/// still sees `DEPS`; a clean build of the same post-edit sources produces
/// the same bytes for the same file — the fake is deterministic).
fn graph_file_bytes(owner: &str) -> Vec<u8> {
    let mut bytes = RECORDED_SWIFTDEPS.to_vec();
    bytes.extend_from_slice(format!("\n// graph: {owner}").as_bytes());
    bytes
}

/// Plans the module action with a probe driver, scripts the fake from the
/// REAL argv, then plans the action that RUNS with the scripted driver
/// (the key does not depend on the driver — the seam type rides the same
/// call for fakes and real tools) and executes it.
fn scripted_run(
    root: &Path,
    policy: SwiftIncremental,
    settings: BTreeMap<String, String>,
    script: impl Fn(&SwiftcAction) -> FakeDriver,
) -> (SwiftcAction, ActionOutput) {
    let probe = swiftc_action(
        &config_with(root, Arc::new(FakeDriver::new(Vec::new())), policy),
        &unit(settings.clone()),
    )
    .expect("the module action plans");
    let driver = script(&probe);
    let action = swiftc_action(
        &config_with(root, Arc::new(driver), policy),
        &unit(settings),
    )
    .expect("the module action plans");
    let out = action
        .run(&exec::exec_ctx(root))
        .expect("the scripted build runs");
    (action, out)
}

/// Decodes the payload into the captured `path -> bytes` list.
fn captured(out: &ActionOutput) -> Vec<(String, Vec<u8>)> {
    let product = ModuleProduct::decode(&out.payload).expect("payload decodes");
    product.entries().to_vec()
}

/// The cold-build fake: one step matching the action's argv, creating
/// every object, the interface and every per-source `.swiftdeps` (the
/// recorded container bytes — the state the next build reads).
fn cold_script(action: &SwiftcAction) -> FakeDriver {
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

/// The incremental-build fake (after the body-only edit in `Second`): the
/// driver job re-emits the edited file's object and the `.swiftdeps` of
/// exactly the files the dependency graph names (`Second` itself and its
/// named dependent `First`); `Third`'s products pass through untouched.
fn incremental_script(action: &SwiftcAction) -> FakeDriver {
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
    // The named cascade: `Second` rewrites its own graph file; `First` is
    // the one dependent the graph names. `Third`'s `.swiftdeps` is NOT
    // rewritten (its bytes stay the cold build's).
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

/// The clean-build fake: every file re-emitted from scratch at its
/// post-edit generation — the same deterministic bytes the incremental
/// path ends with.
fn clean_script(action: &SwiftcAction) -> FakeDriver {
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
        // The post-edit graph files: `First` and `Second` re-emitted (the
        // same bytes the incremental path ends with), `Third`'s unchanged
        // — a clean build's bytes are the same deterministic function.
        let graph = if *source == "Sources/App/First.swift" {
            graph_file_bytes("First")
        } else if *source == "Sources/App/Second.swift" {
            graph_file_bytes("Second")
        } else {
            graph_file_bytes(obj_stem)
        };
        step = step
            .creates(
                action.root().join(format!("build/App/{obj_stem}.o")),
                object_bytes(source, generation),
            )
            .creates(
                action
                    .root()
                    .join(format!("build/App/{obj_stem}.swiftdeps")),
                graph,
            );
    }
    step = step.creates(
        action.root().join("build/App/App.swiftmodule"),
        b"App interface v1".to_vec(),
    );
    FakeDriver::new(vec![step])
}

/// The full-rebuild fake for the fallback run: every object plus the
/// interface re-emitted, no state files (the fallback rebuild does not
/// capture `.swiftdeps`).
fn full_rebuild_script(action: &SwiftcAction) -> FakeDriver {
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

/// A sink that records every event for journal assertions.
struct CaptureSink(Mutex<Vec<Event>>);

impl EventSink for CaptureSink {
    fn emit(&self, event: Event) {
        self.0.lock().expect("sink lock").push(event);
    }
}

/// An `ExecCtx` whose sink captures (for journal assertions).
fn capturing_ctx(root: &Path, sink: Arc<CaptureSink>) -> ExecCtx {
    ExecCtx {
        build_id: "compile-test".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        sink,
        cancel: hbr_graph::CancelToken::new(),
    }
}

/// HM-46 A1: "A body-only edit in one file of an N-file module triggers at
/// most that file's frontend job plus files the dependency graph names (T2
/// with recorded .swiftdeps)."
///
/// Cold build → body-only edit in `Second.swift` → incremental build. The
/// delegation contract: hobereau schedules exactly ONE driver job (no
/// `-primary-file` tokens — per ADR-0020 the cascade belongs to
/// swift-driver), the prior state files (the recorded container) pass the
/// stamp precheck, `-incremental` rides the real synthesis, and the
/// digest-delta over the captured CAS payload is bounded by the edited
/// file plus the files the graph names (`First`), with `Third` untouched.
#[test]
fn a1_body_only_edit_triggers_at_most_the_file_plus_the_graph_named_files() {
    let root = common::scratch("hm46-a1");
    write_sources(&root, "let second = 2\n");
    let policy = SwiftIncremental::Driver;

    // Cold build (empty state dir → the driver cold-starts its state).
    let (cold, out1) = scripted_run(&root, policy, BTreeMap::new(), cold_script);
    assert!(
        cold.argv().contains(&"-incremental".to_owned()),
        "delegate mode synthesizes -incremental"
    );
    assert!(
        !cold.argv().iter().any(|token| token == "-primary-file"),
        "delegate mode never schedules primary-file jobs (ADR-0020)"
    );
    let p1 = captured(&out1);

    // The cold capture already carries the per-source `.swiftdeps` state
    // (outputs captured to CAS after each build — HM-46 scope).
    for source in SOURCES {
        let obj_stem = source.trim_end_matches(".swift");
        let path = format!("build/App/{obj_stem}.swiftdeps");
        assert!(
            p1.iter().any(|(p, _)| p == &path),
            "the state file {path} is captured to the CAS payload"
        );
    }

    // The body-only edit.
    write_sources(&root, "let second = 2 + 2\n");

    // Second build: the prior state (the recorded container) passes the
    // stamp precheck, so the plan stays delegate.
    let (warm, out2) = scripted_run(&root, policy, BTreeMap::new(), incremental_script);
    assert!(
        warm.argv().contains(&"-incremental".to_owned()),
        "prior state present → still delegate"
    );
    assert!(
        warm.incremental_fallback().is_none(),
        "no fallback when the state reads cleanly"
    );
    assert_eq!(
        warm.swiftdeps_outputs().len(),
        SOURCES.len(),
        "every state file is a declared output"
    );
    let p2 = captured(&out2);

    // The digest delta over the captured products: at most the edited
    // file's object, its graph file, and the graph-named dependent's
    // graph file. `Third`'s object AND graph file are byte-identical.
    let changed: Vec<String> = p2
        .iter()
        .filter(|(path, bytes)| {
            let old = p1
                .iter()
                .find(|(p, _)| p == path)
                .expect("same product set");
            old.1 != *bytes
        })
        .map(|(path, _)| path.clone())
        .collect();
    let bound = [
        "build/App/Sources/App/Second.o".to_owned(),
        "build/App/Sources/App/Second.swiftdeps".to_owned(),
        "build/App/Sources/App/First.swiftdeps".to_owned(),
    ];
    assert!(
        changed.iter().all(|path| bound.contains(path)),
        "changed set {changed:?} exceeds the delegate bound {bound:?}"
    );
    assert_eq!(
        changed.len(),
        3,
        "exactly the edited file's object + its graph file + the named dependent's graph file"
    );
    let third_before = p1
        .iter()
        .find(|(p, _)| p == "build/App/Sources/App/Third.o")
        .expect("Third.o captured");
    let third_after = p2
        .iter()
        .find(|(p, _)| p == "build/App/Sources/App/Third.o")
        .expect("Third.o captured");
    assert_eq!(third_before.1, third_after.1, "Third's object is untouched");
}

/// HM-46 A2: "After any incremental build, verify shows output digests
/// equal a clean build."
///
/// The incremental path's final captured payload (warm build over the
/// edited sources) must be byte-identical — entry by entry, the digests
/// the CAS keys on — to a clean build of the same post-edit sources in a
/// fresh checkout root (the R0 shape: same inputs, same bytes).
#[test]
fn a2_incremental_output_digests_equal_a_clean_build() {
    let incremental_root = common::scratch("hm46-a2-incr");
    let clean_root = common::scratch("hm46-a2-clean");
    let policy = SwiftIncremental::Driver;

    // Build 1 in the incremental root (cold), then the edit, then the
    // incremental build 2.
    write_sources(&incremental_root, "let second = 2\n");
    let _ = scripted_run(&incremental_root, policy, BTreeMap::new(), cold_script);
    write_sources(&incremental_root, "let second = 2 + 2\n");
    let (_, warm_out) = scripted_run(
        &incremental_root,
        policy,
        BTreeMap::new(),
        incremental_script,
    );
    let incremental_payload = captured(&warm_out);

    // The clean build of the same post-edit sources in a fresh root.
    write_sources(&clean_root, "let second = 2 + 2\n");
    let (_, clean_out) = scripted_run(&clean_root, policy, BTreeMap::new(), clean_script);
    let clean_payload = captured(&clean_out);

    // The verify gate: per-entry digests equal — which for the CAS payload
    // means byte-identical entries, and therefore an identical payload.
    assert_eq!(
        incremental_payload.len(),
        clean_payload.len(),
        "the same product set"
    );
    for (incremental_entry, clean_entry) in incremental_payload.iter().zip(clean_payload.iter()) {
        assert_eq!(incremental_entry.0, clean_entry.0, "same capture paths");
        assert_eq!(
            incremental_entry.1, clean_entry.1,
            "the digest of {} equals the clean build's",
            incremental_entry.0
        );
    }
}

/// HM-46 A3: "A dependency-graph read failure falls back to a full module
/// rebuild and journals the reason."
///
/// A prior `.swiftdeps` container that cannot be read back as a `DEPS`
/// container (corrupt magic here; a truncated container in the stamp unit
/// test) fails the graph-read precheck: the plan falls back to the full
/// module rebuild (NO `-incremental` — the safe path per ADR-0020) and the
/// fallback lands in the journal through the real event sink with the
/// reason naming `HBR-0625`.
#[test]
fn a3_graph_read_failure_falls_back_to_full_module_rebuild_and_journals() {
    let root = common::scratch("hm46-a3");
    write_sources(&root, "let second = 2\n");
    // The corrupt prior state: a file the driver wrote before, now
    // unreadable as a `.swiftdeps` container.
    put_bytes(
        &root,
        "build/App/Sources/App/First.swiftdeps",
        b"not-a-deps-container",
    );

    // The plan (no prior state read happens in the probe — it does: the
    // precheck reads the worktree at plan time, so both plannings see the
    // corrupt container and fall back).
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let action = swiftc_action(
        &config_with(&root, Arc::clone(&driver), SwiftIncremental::Driver),
        &unit(BTreeMap::new()),
    )
    .expect("the fallback plan still plans (a full module rebuild is valid)");

    assert!(
        !action.argv().contains(&"-incremental".to_owned()),
        "the fallback rebuild drops -incremental"
    );
    let (code, reason) = action
        .incremental_fallback()
        .expect("the fallback decision rides the action");
    assert_eq!(code, "HBR-0625", "the registry code rides the decision");
    assert!(
        reason.contains("First.swiftdeps"),
        "the reason names the unreadable container: {reason}"
    );
    assert_eq!(
        action.swiftdeps_outputs().len(),
        0,
        "no state capture on the fallback rebuild"
    );

    // The journal: the fallback event fires through the REAL sink seam
    // when the action executes.
    let sink = Arc::new(CaptureSink(Mutex::new(Vec::new())));
    let scripted = full_rebuild_script(&action);
    let exec_action = swiftc_action(
        &config_with(&root, Arc::new(scripted), SwiftIncremental::Driver),
        &unit(BTreeMap::new()),
    )
    .expect("the fallback plan replays identically");
    let ctx = capturing_ctx(&root, Arc::clone(&sink));
    let _ = exec_action.run(&ctx).expect("the full module rebuild runs");
    let fallbacks: Vec<(String, String)> = sink
        .0
        .lock()
        .expect("sink lock")
        .iter()
        .filter_map(|event| match event {
            Event::Fallback {
                backend, reason, ..
            } => Some((backend.clone(), reason.clone())),
            _ => None,
        })
        .collect();
    assert!(
        fallbacks
            .iter()
            .any(|(backend, reason)| backend == "swift-incremental" && reason.contains("HBR-0625")),
        "the journal carries the fallback reason: {fallbacks:?}"
    );
}

/// HM-46 scope (ADR-0020 decision): `compile.swift.incremental =
/// primary-files` is refused with a typed diagnostic — never silently
/// accepted, never silently downgraded (P2).
#[test]
fn primary_files_mode_is_refused_with_a_typed_diagnostic() {
    let root = common::scratch("hm46-pf");
    write_sources(&root, "let second = 2\n");
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let Err(error) = swiftc_action(
        &config_with(&root, driver, SwiftIncremental::PrimaryFiles),
        &unit(BTreeMap::new()),
    ) else {
        panic!("primary-files is refused");
    };
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0624");
    assert!(
        diagnostic.message().contains("ADR-0020"),
        "the refusal cites the spike ADR: {}",
        diagnostic.message()
    );
    assert!(
        diagnostic.remediation().contains("driver"),
        "the remediation names the shipped mode: {}",
        diagnostic.remediation()
    );
}

/// HM-46 scope (ADR-0020 consequence): `-incremental` does not mix with
/// whole-module builds (swift `docs/Driver.md`) — a whole-module job plans
/// WITHOUT the flag and journals the fallback (`HBR-0626`) instead of
/// emitting a flag pair the driver would ignore.
#[test]
fn driver_mode_under_whole_module_compilation_falls_back_with_a_reason() {
    let root = common::scratch("hm46-wmo");
    write_sources(&root, "let second = 2\n");
    let mut settings = BTreeMap::new();
    settings.insert(
        "SWIFT_COMPILATION_MODE".to_owned(),
        "wholemodule".to_owned(),
    );

    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let action = swiftc_action(
        &config_with(&root, Arc::clone(&driver), SwiftIncremental::Driver),
        &unit(settings.clone()),
    )
    .expect("the whole-module plan is valid");
    assert!(
        !action.argv().contains(&"-incremental".to_owned()),
        "whole-module builds never carry -incremental"
    );
    let (code, reason) = action
        .incremental_fallback()
        .expect("the wmo conflict journals");
    assert_eq!(code, "HBR-0626");
    assert!(
        reason.contains("whole-module"),
        "the reason cites the incompatibility: {reason}"
    );

    // The journal event fires on execution.
    let sink = Arc::new(CaptureSink(Mutex::new(Vec::new())));
    let scripted = full_rebuild_script(&action);
    let exec_action = swiftc_action(
        &config_with(&root, Arc::new(scripted), SwiftIncremental::Driver),
        &unit(settings),
    )
    .expect("the whole-module plan replays identically");
    let ctx = capturing_ctx(&root, sink);
    let _ = exec_action
        .run(&ctx)
        .expect("the whole-module rebuild runs");
}

/// HM-46 scope: the documented values of `compile.swift.incremental`.
/// `driver` and `primary-files` parse; anything else is `HBR-0627`.
#[test]
fn incremental_mode_parses_the_documented_values() {
    assert_eq!(
        SwiftIncremental::parse("driver"),
        Ok(SwiftIncremental::Driver)
    );
    assert_eq!(
        SwiftIncremental::parse("primary-files"),
        Ok(SwiftIncremental::PrimaryFiles)
    );
    assert_eq!(SwiftIncremental::Driver.as_str(), "driver");
    assert_eq!(SwiftIncremental::PrimaryFiles.as_str(), "primary-files");
    let error = SwiftIncremental::parse("warp").expect_err("unknown mode refused");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0627");
}

/// The recorded container passes the stamp precheck; corrupt or truncated
/// bytes fail it (the A3 trigger, unit level).
#[test]
fn the_state_stamp_accepts_the_recorded_fixture_and_rejects_corruption() {
    assert!(
        hbr_compile::check_swiftdeps_stamp(RECORDED_SWIFTDEPS).is_ok(),
        "the real recorded container carries the DEPS stamp"
    );
    let corrupt = hbr_compile::check_swiftdeps_stamp(b"XEPS-not-really");
    assert!(corrupt.is_err(), "a wrong magic fails the stamp");
    let truncated = hbr_compile::check_swiftdeps_stamp(&RECORDED_SWIFTDEPS[..2]);
    assert!(truncated.is_err(), "a truncated container fails the stamp");
}

/// Policy `Off` (the default) leaves the synthesis untouched: no
/// `-incremental`, no state capture, no fallback — the pre-HM-46 argv and
/// payload, so goldens and keys do not churn.
#[test]
fn policy_off_leaves_the_synthesis_untouched() {
    let root = common::scratch("hm46-off");
    write_sources(&root, "let second = 2\n");
    let driver: Arc<dyn hbr_exec::ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let action = swiftc_action(
        &config_with(&root, driver, SwiftIncremental::Off),
        &unit(BTreeMap::new()),
    )
    .expect("action plans");
    assert!(!action.argv().contains(&"-incremental".to_owned()));
    assert_eq!(action.swiftdeps_outputs().len(), 0);
    assert!(action.incremental_fallback().is_none());
}
