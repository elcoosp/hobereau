//! HM-55 pin contract tests (`hbr-cli` III: real-project commands): the
//! v0.2 query surface over the real argv (A.11 contract: exit codes,
//! one final JSON object on stdout with `--json`). Every acceptance pin
//! from `milestones/HM-55.md` that is T2-provable is quoted verbatim
//! above the test that encodes it; the corpus gate (A4, T3) rides the
//! macOS CI job and is NOT-RUN here (C.7).

use std::path::{Path, PathBuf};

use hbr_cli::cli::run_argv_with_output;
use hbr_fixtures::FixtureTree;

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("hbr-cli-hm55-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = fs_remove(&self.root);
    }
}

/// `std::fs::remove_dir_all` with the error swallowed (the guard drop).
fn fs_remove(path: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(path)
}

/// Runs one argv slice with captured stdout/stderr and returns
/// `(exit, stdout, stderr)`.
fn run(argv: &[&str]) -> (i32, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(argv, None, None, &mut out, &mut err).expect("argv runs");
    (
        exit,
        String::from_utf8(out).expect("stdout utf8"),
        String::from_utf8(err).expect("stderr utf8"),
    )
}

/// Places a pinned `SwiftPM` fixture package named `HelloApp` (the pinned
/// tuple's target) with one source file.
fn hello_app(root: &FixtureGuard) -> PathBuf {
    let pkg = root.path("hello-macos");
    FixtureTree::swiftpm_package("HelloApp")
        .place(&pkg)
        .expect("fixture tree");
    pkg
}

// HM-55 A2, quoted verbatim: "list --json is stable and schema-versioned."
#[test]
fn a2_list_json_is_stable_and_schema_versioned() {
    let root = FixtureGuard::new("a2-list");
    let pkg = hello_app(&root);

    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        pkg.to_str().expect("utf8"),
        "list",
    ];
    let (exit, first, _) = run(&argv);
    assert_eq!(exit, 0, "list succeeds: {first}");

    // The schema version is stamped.
    let value: serde_json::Value = serde_json::from_str(first.trim()).expect("one JSON object");
    assert_eq!(value["schema"], "hobereau-list-v1");
    assert_eq!(
        value["project"], "App",
        "a manifest-less package carries the phase-1 default project name"
    );
    assert_eq!(value["targets"][0]["name"], "HelloApp");
    assert_eq!(
        value["targets"][0]["product"], "Application",
        "the lowered canonical product rides the list"
    );
    assert_eq!(
        value["configurations"],
        serde_json::json!(["Debug", "Release"]),
        "the phase-1 configurations"
    );

    // Stability: a second run renders byte-identical output.
    let (_, second, _) = run(&argv);
    assert_eq!(first, second, "list --json is stable across runs");

    // Sorted determinism: two targets render in name order.
    let extra = root.path("multi");
    FixtureTree::swiftpm_package("Zeta")
        .add_text(
            "Package.swift",
            "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
             name: \"Multi\",\n    targets: [\n        .target(name: \"Zeta\"),\n        \
             .target(name: \"Alpha\")\n    ]\n)\n",
        )
        .add_text("Sources/Zeta/lib.swift", "// zeta\n")
        .add_text("Sources/Alpha/lib.swift", "// alpha\n")
        .place(&extra)
        .expect("fixture tree");
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        extra.to_str().expect("utf8"),
        "list",
    ];
    let (exit, out, _) = run(&argv);
    assert_eq!(exit, 0, "{out}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("json");
    let names: Vec<&str> = value["targets"]
        .as_array()
        .expect("targets array")
        .iter()
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["Alpha", "Zeta"], "targets sort by name");
}

// HM-55 A1, quoted verbatim: "show-settings output equals the oracle
// fixtures for the tuple."
#[test]
fn a1_show_settings_output_equals_the_oracle_fixture_for_the_tuple() {
    let root = FixtureGuard::new("a1-show-settings");
    let pkg = hello_app(&root);

    // The oracle fixture for the tuple: the recorded capture schema
    // (settings-oracle-capture-v1) with clearly-fake stamps — the real
    // capture runs on the nightly macOS job (the HM-39 A3 pattern). The
    // captured values are the ones the pinned fixture declares.
    let capture = serde_json::json!({
        "schema": "settings-oracle-capture-v1",
        "tuple": {
            "id": "hello-macos-app-debug",
            "project": "hello-macos",
            "target": "HelloApp",
            "configuration": "Debug",
            "sdk": "macosx",
        },
        "stamps": {
            "xcode_version": "Xcode 99.0 (scripted fixture)",
            "xcode_build": "99F1000 (scripted fixture)",
            "sdk_version": "99.0 (scripted fixture)",
        },
        "build_settings": {
            "CONFIGURATION": "Debug",
            "PROJECT_NAME": "App",
            "TARGET_NAME": "HelloApp",
        },
    });
    let capture_path = root.path("oracle-capture.json");
    std::fs::write(
        &capture_path,
        serde_json::to_string_pretty(&capture).expect("json"),
    )
    .expect("capture fixture written");

    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        pkg.to_str().expect("utf8"),
        "show-settings",
        "--target",
        "HelloApp",
        "--configuration",
        "Debug",
        "--sdk",
        "macosx",
        "--oracle",
        capture_path.to_str().expect("utf8"),
    ];
    let (exit, out, _) = run(&argv);
    assert_eq!(exit, 0, "show-settings succeeds: {out}");

    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(value["schema"], "show-settings-v1");
    assert_eq!(value["tuple"]["target"], "HelloApp");
    assert_eq!(value["tuple"]["configuration"], "Debug");
    assert_eq!(value["tuple"]["sdk"], "macosx");

    // Every captured key renders exactly the oracle's value (the parity
    // engine's `matched` class; the ratchet lives in the xtask lane).
    let settings = value["settings"].as_object().expect("settings object");
    for (key, expected) in capture["build_settings"]
        .as_object()
        .expect("captured keys")
    {
        assert_eq!(
            settings.get(key),
            Some(expected),
            "show-settings equals the oracle for {key}"
        );
    }
}

/// The resolved table renders deterministically: the settings keys are
/// sorted (A.11 machine output; without `--json` the same object rides
/// stderr), and the builtins of the tuple resolve.
#[test]
fn show_settings_renders_the_resolved_table_sorted() {
    let root = FixtureGuard::new("show-settings-human");
    let pkg = hello_app(&root);
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        pkg.to_str().expect("utf8"),
        "show-settings",
        "--target",
        "HelloApp",
        "--configuration",
        "Release",
        "--sdk",
        "macosx",
    ];
    let (exit, out, _) = run(&argv);
    assert_eq!(exit, 0, "{out}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("json");
    let settings = value["settings"].as_object().expect("settings object");
    let keys: Vec<&String> = settings.keys().collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "the settings render sorted");
    assert_eq!(
        settings.get("TARGET_NAME").and_then(|v| v.as_str()),
        Some("HelloApp"),
        "the builtin resolves"
    );
    assert_eq!(
        settings.get("CONFIGURATION").and_then(|v| v.as_str()),
        Some("Release"),
        "the configuration resolves"
    );
    // Stability: a second run is byte-identical.
    let (_, second, _) = run(&argv);
    assert_eq!(out, second);
}

/// An unknown target is a typed failure, not a success with empty
/// output (the A.11 `failure` exit code).
#[test]
fn show_settings_refuses_an_unknown_target() {
    let root = FixtureGuard::new("show-settings-unknown");
    let pkg = hello_app(&root);
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        pkg.to_str().expect("utf8"),
        "show-settings",
        "--target",
        "NoSuchTarget",
        "--configuration",
        "Debug",
    ];
    let (exit, _, err) = run(&argv);
    assert_eq!(exit, 1, "an unknown target fails");
    assert!(
        err.contains("NoSuchTarget"),
        "the failure names the target: {err}"
    );
}
