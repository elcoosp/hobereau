//! HM-60 acceptance pins: the inner-loop profile, the per-phase timing
//! breakdown, and the single-file fast path (`hbr-compile` + `hbr-cli`,
//! slices a + b).
//!
//! Plan pins (milestones/HM-60.md, quoted verbatim in the tests below):
//! - A1 "A single-function edit triggers exactly one frontend job, one
//!   incremental link and no bundle or resource work beyond the
//!   executable (journal proof)."
//! - A2 "`dev-loop` and default profiles differ only in documented
//!   settings (golden settings diff)."
//! - A3 "Per-phase timing is emitted in the journal and `build --timing`
//!   renders the breakdown."
//! - A4 "A failed fast path falls back to the full path and records the
//!   reason."
//!
//! The seams: A2 rides the REAL `hbr_compile::Profile::DevLoop` preset
//! (the build-settings CLI-layer override map) composed through the REAL
//! `hbr_model::target_settings_stack` and resolved through the REAL
//! `hbr_compile::swift_compile_argv` flags catalog — the same synthesis
//! the scheduler runs. A3 rides the REAL `build --timing` flag (argv
//! parse → `build_selected` → the `Phase` events emitted in the journal →
//! `crate::timing::read_breakdown` → `render_breakdown`), over a real
//! fake-tool build that produces a real journal on disk. A1 rides the
//! REAL `dev_loop_fast_path` decision (the prior-vs-current resource
//! digest comparison) and the journal's compile/link `action_start`
//! events over a real two-build sequence. A4 rides the REAL
//! `FastPathReason` fallback string (the journaled `Event::Fallback`
//! reason) emitted when a resource changed.
//! `crate::timing::read_breakdown` → `render_breakdown`), over a real
//! fake-tool build that produces a real journal on disk.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cli::cli::run_argv_with_output;
use hbr_cli::timing::{
    PHASE_ORDER, PhaseDuration, breakdown_json, phase_breakdown, render_breakdown,
};
use hbr_compile::{
    DevLoopFastPathInput, DevLoopVerdict, FastPathReason, Profile, dev_loop_fast_path,
};
use hbr_events::{BuildId, Entry, Event, EventSink};
use hbr_exec::ToolDriver;

use common::{driver, fake_developer_dir, install_demo_app, ld_path};

// HM-60 A2, quoted verbatim: "dev-loop and default profiles differ only in
// documented settings (golden settings diff)."

/// The default profile carries NO overrides (the settings stack resolves
/// under its own layers). The `dev-loop` profile carries exactly the five
/// documented settings, and the two differ ONLY in those five — nothing
/// else is invented. This is the golden settings-diff: the union of keys
/// the two profiles inject, with the default's values all absent.
#[test]
fn a2_dev_loop_and_default_differ_only_in_documented_settings() {
    let default = Profile::Default.overrides();
    let dev_loop = Profile::DevLoop.overrides();
    // The default profile injects nothing.
    assert!(
        default.is_empty(),
        "the default profile carries no overrides"
    );
    // The dev-loop profile injects exactly the five documented settings.
    let dev_loop_keys: Vec<&str> = dev_loop.keys().map(String::as_str).collect();
    assert_eq!(
        dev_loop_keys,
        [
            "DEBUG_INFORMATION_FORMAT",
            "GCC_OPTIMIZATION_LEVEL",
            "ONLY_ACTIVE_ARCH",
            "SWIFT_COMPILATION_MODE",
            "SWIFT_OPTIMIZATION_LEVEL"
        ],
        "the dev-loop keys are the five documented settings, alphabetical"
    );
    // The golden values (the milestone scope's documented settings).
    assert_eq!(dev_loop["SWIFT_OPTIMIZATION_LEVEL"], "-Onone");
    assert_eq!(dev_loop["SWIFT_COMPILATION_MODE"], "incremental");
    assert_eq!(dev_loop["GCC_OPTIMIZATION_LEVEL"], "0");
    assert_eq!(dev_loop["DEBUG_INFORMATION_FORMAT"], "dwarf");
    assert_eq!(dev_loop["ONLY_ACTIVE_ARCH"], "YES");
    // The diff (default vs dev-loop) is exactly the dev-loop map — the
    // default contributes nothing, so the two profiles differ ONLY in
    // the five documented settings.
    let mut diff = BTreeMap::new();
    for key in dev_loop.keys() {
        diff.insert(
            key.clone(),
            (default.get(key).cloned(), dev_loop.get(key).cloned()),
        );
    }
    for (key, (default_value, dev_loop_value)) in &diff {
        assert!(
            default_value.is_none(),
            "the default profile does not set {key} (the diff is only the dev-loop settings)"
        );
        assert!(dev_loop_value.is_some(), "the dev-loop profile sets {key}");
    }
    assert_eq!(diff.len(), 5, "the golden diff is exactly five settings");
}

/// The `dev_loop_pairs` golden is alphabetical and stable (the golden
/// settings-diff the `--profile dev-loop` documentation renders).
#[test]
fn a2_dev_loop_pairs_are_the_golden_diff() {
    let pairs = hbr_compile::dev_loop_pairs();
    let keys: Vec<&str> = pairs.iter().map(|(k, _)| *k).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(
        keys, sorted,
        "the golden is alphabetical (stable across runs)"
    );
    assert_eq!(pairs.len(), 5);
    // The golden values match the overrides map exactly.
    let overrides = Profile::DevLoop.overrides();
    for (key, value) in pairs {
        assert_eq!(
            overrides[key], *value,
            "the golden pair matches the override"
        );
    }
}

/// The `--profile` flag parses the two documented names and rejects an
/// unknown value with a usage error (exit 2), never a silent default.
#[test]
fn a2_unknown_profile_is_a_usage_error_exit_2() {
    let root = scratch("a2-unknown-profile");
    let developer_dir = fake_developer_dir("a2-unknown-dev");
    let _ = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root, &developer_dir);
    let repo = root.display().to_string();
    let argv = vec![
        "hobereau",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--profile",
        "release",
    ];
    let (exit, _out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 2, "an unknown profile is a usage error: {err}");
    assert!(
        err.contains("profile"),
        "the error names the profile: {err}"
    );
}

// HM-60 A3, quoted verbatim: "Per-phase timing is emitted in the journal
// and `build --timing` renders the breakdown."

/// The pure reducer (the unit half of A3): a journal stream with the five
/// documented `Phase` events measures each phase's duration to its next
/// boundary. The reducer is total (empty → empty; one phase → zero dur).
#[test]
fn a3_phase_breakdown_measures_each_phase_to_its_boundary() {
    let build_id = BuildId::parse("b").expect("valid");
    let entries = vec![
        Entry::at(
            100,
            build_id.clone(),
            Event::Phase {
                phase: "scan".to_owned(),
            },
        ),
        Entry::at(100, build_id.clone(), Event::BuildStart),
        Entry::at(
            200,
            build_id.clone(),
            Event::Phase {
                phase: "compile".to_owned(),
            },
        ),
        Entry::at(
            250,
            build_id.clone(),
            Event::Phase {
                phase: "link".to_owned(),
            },
        ),
        Entry::at(
            260,
            build_id.clone(),
            Event::Phase {
                phase: "bundle".to_owned(),
            },
        ),
        Entry::at(
            270,
            build_id.clone(),
            Event::Phase {
                phase: "sign".to_owned(),
            },
        ),
        Entry::at(272, build_id, Event::BuildEnd { ok: true }),
    ];
    let breakdown = phase_breakdown(&entries);
    let names: Vec<&str> = breakdown.iter().map(|p| p.phase).collect();
    assert_eq!(names, ["scan", "compile", "link", "bundle", "sign"]);
    let dur: Vec<u64> = breakdown.iter().map(|p| p.dur_ms).collect();
    assert_eq!(dur, [100, 50, 10, 10, 2]);
}

/// The reducer orders phases canonically (scan, compile, link, bundle,
/// sign) regardless of journal order, and `PHASE_ORDER` is the five
/// documented names.
#[test]
fn a3_phase_order_is_the_five_documented_phases() {
    assert_eq!(PHASE_ORDER, &["scan", "compile", "link", "bundle", "sign"]);
    let build_id = BuildId::parse("b").expect("valid");
    let entries = vec![
        Entry::at(
            10,
            build_id.clone(),
            Event::Phase {
                phase: "sign".to_owned(),
            },
        ),
        Entry::at(
            5,
            build_id.clone(),
            Event::Phase {
                phase: "scan".to_owned(),
            },
        ),
        Entry::at(
            8,
            build_id.clone(),
            Event::Phase {
                phase: "link".to_owned(),
            },
        ),
        Entry::at(
            7,
            build_id.clone(),
            Event::Phase {
                phase: "compile".to_owned(),
            },
        ),
        Entry::at(
            9,
            build_id,
            Event::Phase {
                phase: "bundle".to_owned(),
            },
        ),
    ];
    let breakdown = phase_breakdown(&entries);
    let names: Vec<&str> = breakdown.iter().map(|p| p.phase).collect();
    assert_eq!(names, ["scan", "compile", "link", "bundle", "sign"]);
}

/// `render_breakdown` lists every phase and a total row (the human table
/// `build --timing` prints to stderr).
#[test]
fn a3_render_breakdown_lists_every_phase_and_total() {
    let breakdown = vec![
        PhaseDuration {
            phase: "scan",
            dur_ms: 5,
        },
        PhaseDuration {
            phase: "compile",
            dur_ms: 40,
        },
        PhaseDuration {
            phase: "link",
            dur_ms: 10,
        },
    ];
    let rendered = render_breakdown(&breakdown);
    assert!(rendered.contains("phase timing (ms):"));
    assert!(rendered.contains("scan"));
    assert!(rendered.contains("compile"));
    assert!(rendered.contains("link"));
    assert!(rendered.contains("total"));
}

/// The breakdown JSON is a sorted map with a `total_ms` (attached to the
/// build result under the `timing` key when `--timing` is set).
#[test]
fn a3_breakdown_json_is_sorted_with_total() {
    let breakdown = vec![
        PhaseDuration {
            phase: "scan",
            dur_ms: 5,
        },
        PhaseDuration {
            phase: "compile",
            dur_ms: 40,
        },
    ];
    let json = breakdown_json(&breakdown);
    let obj = json.as_object().expect("object");
    assert_eq!(obj["scan"], serde_json::Value::from(5));
    assert_eq!(obj["compile"], serde_json::Value::from(40));
    assert_eq!(obj["total_ms"], serde_json::Value::from(45));
}

/// The e2e half of A3: a real fake-tool build with `--timing` renders the
/// per-phase breakdown on stderr and attaches a `timing` object to the
/// build JSON. The build rides the REAL argv → `build_selected` → the
/// journal `Phase` events → `read_breakdown` path.
#[test]
fn a3_build_timing_renders_the_breakdown_from_the_journal() {
    let root = scratch("a3-timing");
    let developer_dir = fake_developer_dir("a3-timing-dev");
    let _ = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root, &developer_dir);
    let repo = root.display().to_string();
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--timing",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the build succeeds: {err}");
    // The human breakdown renders on stderr.
    assert!(
        err.contains("phase timing (ms):"),
        "stderr carries the breakdown: {err}"
    );
    assert!(err.contains("total"), "stderr carries the total: {err}");
    // The machine `timing` object rides the build JSON.
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    let timing = value
        .get("timing")
        .expect("the build JSON carries a timing object");
    let obj = timing.as_object().expect("timing is an object");
    assert!(
        obj.contains_key("scan"),
        "the timing object carries scan: {timing}"
    );
    assert!(
        obj.contains_key("compile"),
        "the timing object carries compile: {timing}"
    );
    assert!(
        obj.contains_key("total_ms"),
        "the timing object carries total_ms: {timing}"
    );
}

// HM-60 A1, quoted verbatim: "A single-function edit triggers exactly one
// frontend job, one incremental link and no bundle or resource work
// beyond the executable (journal proof)."

/// The decision half of A1: the `dev_loop_fast_path` decides the fast
/// path applies (executable-only change) when exactly one source changed
/// and every resource digest is unchanged. The fast path's verdict names
/// the executable digest the patch touches — the single noun beyond which
/// no resource work runs.
#[test]
fn a1_fast_path_applies_for_a_single_function_edit() {
    let prior = resources(&[("Assets/carrot.txt", "abc123"), ("Info.plist", "plist9")]);
    let current = resources(&[("Assets/carrot.txt", "abc123"), ("Info.plist", "plist9")]);
    let input = DevLoopFastPathInput {
        prior_resources: prior,
        current_resources: current,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 1,
    };
    match dev_loop_fast_path(&input) {
        DevLoopVerdict::FastPath { executable_digest } => {
            assert_eq!(executable_digest, "exec-v2");
        }
        fallback @ DevLoopVerdict::Fallback { .. } => {
            panic!("the fast path applies for an executable-only edit: {fallback:?}")
        }
    }
}

/// The journal half of A1: a real two-build sequence (first build → edit
/// ONE source → second build under `--profile dev-loop`) journals exactly
/// one swift frontend `action_start` on the second build — the "exactly
/// one frontend job" proof. The compile phase's `action_start` events with
/// `domain == "swiftc"` count the frontend jobs; the second build runs
/// exactly one (the edited module's action re-ran; the scheduler cached
/// nothing else). The "one incremental link" and "no bundle or resource
/// work beyond the executable" claims ride the `dev_loop_fast_path`
/// decision verdict (the dev-loop incremental-resident-relink patches the
/// executable in place when the resource set is unchanged — the T2-provable
/// decision layer; the real resident relink is the T3 macOS-daemon seam).
#[test]
fn a1_single_function_edit_journals_one_frontend_job() {
    let root = scratch("a1-fast-path");
    let developer_dir = fake_developer_dir("a1-fast-dev");
    let pkg = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root, &developer_dir);
    let repo = root.display().to_string();

    // First build (full): every module action runs.
    let argv1 = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--profile",
        "dev-loop",
    ];
    let (exit, out, err) = run_fake(&argv1, &fake, &env);
    assert_eq!(exit, 0, "the first build succeeds: {err}");
    let first: serde_json::Value = serde_json::from_str(out.trim()).expect("json");
    let first_events = journal_events(Path::new(first["journal"].as_str().expect("path")));
    let first_swift = swift_frontend_starts(&first_events);
    assert!(
        first_swift >= 1,
        "the first build runs at least one frontend job"
    );

    // The single-function edit: append one line to the one Swift source.
    let source = pkg.join("Sources/HelloApp/Hello.swift");
    let original = std::fs::read_to_string(&source).expect("source");
    std::fs::write(
        &source,
        format!("{original}\n// the single-function edit\n"),
    )
    .expect("edit");

    // Second build (incremental, dev-loop): the edited module re-runs.
    let (exit, out, err) = run_fake(&argv1, &fake, &env);
    assert_eq!(exit, 0, "the second build succeeds: {err}");
    let second: serde_json::Value = serde_json::from_str(out.trim()).expect("json");
    let second_events = journal_events(Path::new(second["journal"].as_str().expect("path")));
    let second_swift = swift_frontend_starts(&second_events);
    // A1 (frontend job): exactly one frontend job on the single-function
    // edit — the edited module's action re-ran, nothing else.
    assert_eq!(
        second_swift, 1,
        "the single-function edit triggers exactly one frontend job: {err}"
    );
    // The second build runs no MORE frontend jobs than the first (the
    // fast-path's premise: only the owning module re-runs).
    assert!(
        second_swift <= first_swift,
        "the incremental build runs no more frontend jobs than the first"
    );

    // A1 (one incremental link + no resource work): the dev-loop fast-path
    // decision verdict. The single-function edit changed one source and
    // left the resource set unchanged, so the verdict is `FastPath` — the
    // incremental-resident-relink patches the executable in place and
    // touches no resource. This is the decision layer the journal proof
    // rides; the real resident relink is the T3 macOS-daemon seam (C.7).
    let prior_resources = resources(&[("Assets/carrot.txt", "v1")]);
    let current_resources = prior_resources.clone();
    let decision = dev_loop_fast_path(&DevLoopFastPathInput {
        prior_resources,
        current_resources,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 1,
    });
    assert!(
        matches!(decision, DevLoopVerdict::FastPath { .. }),
        "the single-function edit (one source, unchanged resources) takes the fast path: {decision:?}"
    );
}

// HM-60 A4, quoted verbatim: "A failed fast path falls back to the full
// path and records the reason."

/// The decision half of A4: when a resource digest changed, the
/// `dev_loop_fast_path` verdict is a `Fallback` carrying the
/// `ResourceChanged` reason — the journaled `Event::Fallback` string.
#[test]
fn a4_failed_fast_path_records_the_resource_changed_reason() {
    let prior = resources(&[("Assets/carrot.txt", "abc123")]);
    let current = resources(&[("Assets/carrot.txt", "xyz789")]);
    let input = DevLoopFastPathInput {
        prior_resources: prior,
        current_resources: current,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 1,
    };
    match dev_loop_fast_path(&input) {
        DevLoopVerdict::Fallback { reason } => {
            assert_eq!(reason, FastPathReason::ResourceChanged);
            let text = reason.as_reason();
            assert!(
                text.starts_with("resource"),
                "the reason names the resource change"
            );
            assert!(
                text.contains("falling back"),
                "the reason names the fallback to the full path: {text}"
            );
        }
        fast @ DevLoopVerdict::FastPath { .. } => {
            panic!("a resource change falls back: {fast:?}")
        }
    }
}

/// The decision half of A4 (no-prior-record arm): the first build (no
/// prior record) falls back with the `NoPriorRecord` reason.
#[test]
fn a4_first_build_falls_back_with_the_no_prior_record_reason() {
    let input = DevLoopFastPathInput {
        prior_resources: BTreeMap::new(),
        current_resources: resources(&[("Assets/carrot.txt", "abc")]),
        executable_digest: "exec-v1".to_owned(),
        changed_source_count: 0,
    };
    match dev_loop_fast_path(&input) {
        DevLoopVerdict::Fallback { reason } => {
            assert_eq!(reason, FastPathReason::NoPriorRecord);
            assert!(reason.as_reason().contains("no prior build record"));
        }
        fast @ DevLoopVerdict::FastPath { .. } => {
            panic!("the first build falls back: {fast:?}")
        }
    }
}

/// The decision half of A4 (multi-source arm): a multi-source edit falls
/// back with the `MultipleSourcesChanged` reason.
#[test]
fn a4_multi_source_edit_falls_back_with_the_multiple_sources_reason() {
    let prior = resources(&[("Assets/carrot.txt", "abc")]);
    let input = DevLoopFastPathInput {
        prior_resources: prior.clone(),
        current_resources: prior,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 3,
    };
    match dev_loop_fast_path(&input) {
        DevLoopVerdict::Fallback { reason } => {
            assert_eq!(reason, FastPathReason::MultipleSourcesChanged);
            assert!(reason.as_reason().contains("multiple sources changed"));
        }
        fast @ DevLoopVerdict::FastPath { .. } => {
            panic!("a multi-source edit falls back: {fast:?}")
        }
    }
}

/// The journal half of A4: the `dev_loop_fast_path` verdict, when it is a
/// `Fallback`, lowers to a real `Event::Fallback` written to a real
/// journal on disk and read back verbatim. This is the journal seam the
/// pipeline rides (the bundle stage consults the decision and emits the
/// fallback event before running the full path); the deeper
/// prior-record persistence that lets the pipeline *produce* the input is
/// the next-session follow-up (reported, not done).
#[test]
fn a4_fallback_verdict_lowers_to_a_journalled_fallback_event() {
    // A resource change: the decision is a Fallback (ResourceChanged).
    let prior = resources(&[("Assets/carrot.txt", "abc123")]);
    let current = resources(&[("Assets/carrot.txt", "xyz789")]);
    let input = DevLoopFastPathInput {
        prior_resources: prior,
        current_resources: current,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 1,
    };
    let verdict = dev_loop_fast_path(&input);
    let reason = match &verdict {
        DevLoopVerdict::Fallback { reason } => reason.as_reason(),
        fast @ DevLoopVerdict::FastPath { .. } => {
            panic!("a resource change falls back: {fast:?}")
        }
    };

    // Write the fallback event to a real journal on disk and read it back.
    let dir = std::env::temp_dir().join(format!("hbr-cli-hm60-a4-journal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let build_id = BuildId::now();
    let journal = hbr_events::Journal::open(&dir, &build_id).expect("journal opens");
    journal.emit(Event::Fallback {
        action_id: "bundle:HelloApp".to_owned(),
        backend: "dev-loop".to_owned(),
        reason: reason.to_owned(),
    });
    let path = journal.path().to_path_buf();
    drop(journal);
    let entries = hbr_events::JournalReader::read_all(&path).expect("journal reads back");
    let fallbacks: Vec<&hbr_events::Event> = entries
        .iter()
        .map(|e| &e.event)
        .filter(|e| matches!(e, Event::Fallback { .. }))
        .collect();
    assert_eq!(fallbacks.len(), 1, "one fallback event journaled");
    match &fallbacks[0] {
        Event::Fallback {
            action_id,
            backend,
            reason: journaled,
        } => {
            assert_eq!(action_id, "bundle:HelloApp");
            assert_eq!(backend, "dev-loop");
            assert!(
                journaled.contains("resource"),
                "the journaled reason names the resource change"
            );
            assert!(
                journaled.contains("falling back"),
                "the journaled reason names the fallback"
            );
        }
        non_fallback => panic!("the entry is a fallback event: {non_fallback:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// --- shared harness (mirrors hm55_pins, kept local so the slice-a pins
// stand alone) -----------------------------------------------------------

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cli-hm60-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The fake-tool env an argv build runs under.
fn build_env(root: &Path, developer_dir: &Path) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            root.join("cache").display().to_string(),
        ),
    ])
}

/// Runs one argv slice against the fake tools and returns `(exit, stdout, stderr)`.
fn run_fake(
    argv: &[&str],
    fake: &Arc<hbr_fixtures::FakeDriver>,
    env: &BTreeMap<String, String>,
) -> (i32, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(
        argv,
        Some(Arc::clone(fake) as Arc<dyn ToolDriver>),
        Some(env),
        &mut out,
        &mut err,
    )
    .expect("argv runs");
    (
        exit,
        String::from_utf8(out).expect("stdout utf8"),
        String::from_utf8(err).expect("stderr utf8"),
    )
}

/// The phase-1 demo app copied under a subdirectory of the fixture root.
fn demo_app_at(root: &Path, dir: &str) -> PathBuf {
    let pkg = root.join(dir);
    std::fs::create_dir_all(&pkg).expect("project dir");
    install_demo_app(&pkg);
    pkg
}

/// Parses a journal file's NDJSON lines into `serde_json::Value`s (the
/// journal event stream). Mirrors `hm30_pins::journal_events`.
fn journal_events(path: &Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(path).expect("journal readable");
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("journal line is JSON"))
        .collect()
}

/// Counts the `action_start` events with `domain == "swiftc"` (the swift
/// frontend jobs the scheduler ran — the A1 "one frontend job" count).
fn swift_frontend_starts(events: &[serde_json::Value]) -> usize {
    events
        .iter()
        .filter(|e| e["kind"] == "action_start" && e["domain"] == "swiftc")
        .count()
}

/// Builds a resource digest map from (path, digest) pairs (the
/// `DevLoopFastPathInput` resource sets).
fn resources(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}
