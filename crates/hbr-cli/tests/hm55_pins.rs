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

// --- slice b: the build command consuming the selection -----------------

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_exec::{ToolDriver, ToolResponse};

mod common;

use common::{driver, fake_developer_dir, install_demo_app, ld_path};

/// The fake-tool env an argv build runs under: the shared fake developer
/// dir (the probe's `DEVELOPER_DIR`) and a per-root cache dir (the A.11
/// env layer), exactly the injection the pipeline tests use.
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

/// Runs one argv slice against the fake tools and returns
/// `(exit, stdout, stderr)`.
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

/// The phase-1 demo app copied under a subdirectory of the fixture root,
/// so the `--project` selector names it relative to the `--repo` root.
fn demo_app_at(root: &FixtureGuard, dir: &str) -> PathBuf {
    let pkg = root.path(dir);
    std::fs::create_dir_all(&pkg).expect("project dir");
    install_demo_app(&pkg);
    pkg
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// The build command consumes the selection: `--project` re-roots the
// build at the selected project (the outputs land under ITS tree), the
// report carries the tuple, and `--target` filters the build to the
// named target.
#[test]
fn b_build_consumes_the_project_selection_target_and_tuple() {
    let root = FixtureGuard::new("b-build-selection");
    let developer_dir = fake_developer_dir("b-build-dev");
    let pkg = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--target",
        "HelloApp",
        "--configuration",
        "Release",
        "--sdk",
        "macosx",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the selected project builds: {err}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(value["command"], "build");
    // The tuple rides the report exactly as typed (deterministic output
    // never carries a canonicalized absolute path).
    assert_eq!(value["selection"]["project"], "AppPkg");
    assert_eq!(value["selection"]["target"], "HelloApp");
    assert_eq!(value["selection"]["configuration"], "Release");
    assert_eq!(value["selection"]["sdk"], "macosx");
    // The target filter holds: exactly the named target built.
    assert_eq!(value["targets"].as_array().map(Vec::len), Some(1));
    assert_eq!(value["targets"][0]["name"], "HelloApp");
    // The build landed under the SELECTED project's tree, not the repo
    // root (the re-rooted build the `--project` selector promises).
    assert!(pkg.join("build/bin/HelloApp").is_file());
    assert!(pkg.join("build/HelloApp.app/Contents/Info.plist").is_file());
    assert!(
        !root.path("build").exists(),
        "the repo root carries no build tree when a project is selected"
    );

    // `--configuration` is a real selector: Debug and Release report the
    // tuple they were given (the same build, the other configuration).
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--configuration",
        "Debug",
    ];
    let (exit, out, _) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "{out}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("json");
    assert_eq!(value["selection"]["configuration"], "Debug");
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// An unknown `--target` is a typed failure naming it; two project
// selectors are the usage error (the query surface's contract).
#[test]
fn b_build_refuses_an_unknown_target_and_ambiguous_selectors() {
    let root = FixtureGuard::new("b-build-usage");
    let developer_dir = fake_developer_dir("b-build-usage-dev");
    let _pkg = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let argv = vec![
        "hobereau",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--target",
        "NoSuchTarget",
    ];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 1, "an unknown target fails the build");
    assert!(err.contains("NoSuchTarget"), "the failure names it: {err}");

    let argv = vec![
        "hobereau",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--workspace",
        "Ws",
    ];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 2, "two project selectors are a usage error");
    assert!(
        err.contains("--project"),
        "the usage error names them: {err}"
    );
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// `--print-commands` prints one line per EXECUTED tool invocation — the
// argv exactly as the RecordingDriver recorded it — on stderr, keeping
// the one-final-JSON-object stdout contract.
#[test]
fn b_build_print_commands_lists_the_executed_argv() {
    let root = FixtureGuard::new("b-print-commands");
    let developer_dir = fake_developer_dir("b-print-dev");
    let _pkg = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--print-commands",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "{err}");
    // stdout stays the one final JSON object; the commands ride stderr.
    serde_json::from_str::<serde_json::Value>(out.trim()).expect("one JSON object on stdout");

    // One line per recorded invocation, the argv rendered space-joined:
    // the fake compiles (swiftc -module-name …) and links (ld -o …).
    let invocations = fake.invocations();
    assert!(invocations.len() >= 2, "the build compiles and links");
    let ld = ld_path(&developer_dir).to_str().expect("utf8").to_owned();
    let is_command_line = |line: &str| line.starts_with("swiftc ") || line.starts_with(&ld);
    let mut lines: Vec<String> = err
        .lines()
        .filter(|line| is_command_line(line))
        .map(ToOwned::to_owned)
        .collect();
    lines.sort();
    let mut expected: Vec<String> = invocations
        .iter()
        .map(|request| request.argv.join(" "))
        .collect();
    expected.sort();
    assert_eq!(
        lines, expected,
        "every executed argv is printed exactly once"
    );

    // A no-change rebuild prints NOTHING (cached actions invoke no tools;
    // --print-commands never invents commands).
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "{err}");
    assert!(
        !err.lines().any(is_command_line),
        "a cached rebuild prints no commands: {err}"
    );
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// `--result-json PATH` writes the final JSON result object to PATH
// atomically — the same object the `--json` contract prints.
#[test]
fn b_build_result_json_writes_the_final_object() {
    let root = FixtureGuard::new("b-result-json");
    let developer_dir = fake_developer_dir("b-result-dev");
    let _pkg = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let result_path = root.path("result.json");
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
        "--result-json",
        result_path.to_str().expect("utf8"),
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "{err}");
    let written = std::fs::read_to_string(&result_path).expect("result file written");
    let file_value: serde_json::Value = serde_json::from_str(written.trim()).expect("json file");
    let stdout_value: serde_json::Value = serde_json::from_str(out.trim()).expect("stdout json");
    assert_eq!(file_value, stdout_value, "the file carries the same object");
    assert_eq!(file_value["command"], "build");
    assert_eq!(file_value["selection"]["project"], "AppPkg");
}

// --- slice c: the multi-project workspace (A3) --------------------------

use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

/// The fake swiftc step for one module: the deterministic object and
/// module-interface layout hbr-compile declares
/// (`build/<module>/<source>.o` plus `build/<module>/<module>.swiftmodule`),
/// relative to the request cwd (= the build root).
fn fake_module_step(module: &str, source: &str) -> ScriptStep {
    let object =
        macho_object(format!("{module} compile product").as_bytes()).expect("fixture fits");
    ScriptStep::new(
        &["swiftc", "-module-name", module],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )
    .creates(format!("build/{module}/{source}.o"), object)
    .creates(
        format!("build/{module}/{module}.swiftmodule"),
        format!("{module} interface").into_bytes(),
    )
}

/// The fake ld step for one executable output.
fn fake_link_step(ld: &Path, output: &str) -> ScriptStep {
    let binary = macho_object(output.as_bytes()).expect("fixture fits");
    ScriptStep::new(
        &[ld.display().to_string().as_str(), "-o", output],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )
    .creates(output, binary)
}

/// The multi-project workspace fixture: `ws/App` (executable target `App`
/// consuming the `MathLib` product of the local package `../MathLib`) and
/// `ws/MathLib` (library target `MathLib`), each with one source file.
fn workspace_at(root: &FixtureGuard) -> PathBuf {
    let app = root.path("ws/App");
    let mathlib = root.path("ws/MathLib");
    std::fs::create_dir_all(app.join("Sources/App")).expect("app sources");
    std::fs::create_dir_all(mathlib.join("Sources/MathLib")).expect("lib sources");
    std::fs::write(
        app.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"App\",\n    dependencies: [\n        .package(name: \"MathLib\", path: \
         \"../MathLib\")\n    ],\n    targets: [\n        .executableTarget(\n            name: \
         \"App\",\n            dependencies: [\n                .product(name: \"MathLib\", \
         package: \"MathLib\")\n            ]\n        )\n    ]\n)\n",
    )
    .expect("app manifest");
    std::fs::write(
        mathlib.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathLib\",\n    targets: [\n        .target(name: \"MathLib\")\n    ]\n)\n",
    )
    .expect("lib manifest");
    std::fs::write(app.join("Sources/App/App.swift"), "// app\n").expect("app source");
    std::fs::write(mathlib.join("Sources/MathLib/MathLib.swift"), "// lib\n").expect("lib source");
    // The workspace app's manifest (the phase-1 init shape): the bundle
    // identifier the HM-29 bundle stage synthesizes the Info.plist from.
    std::fs::write(
        app.join("hobereau.toml"),
        "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.workspace\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("app manifest");
    root.path("ws")
}

/// The scripted driver for the workspace build: one fake compile per
/// module and one fake link for the executable.
fn workspace_driver(ld: &Path) -> Arc<FakeDriver> {
    Arc::new(FakeDriver::new(vec![
        fake_module_step("MathLib", "MathLib/Sources/MathLib/MathLib"),
        fake_module_step("App", "App/Sources/App/App"),
        fake_link_step(ld, "build/bin/App"),
    ]))
}

/// Parses the NDJSON journal into its event objects.
fn journal_events(path: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .expect("journal readable")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("journal line is JSON"))
        .collect()
}

// HM-55 A3, quoted verbatim: "A multi-project workspace builds targets in
// dependency order across projects (fake)."
#[test]
fn a3_a_multi_project_workspace_builds_targets_in_dependency_order_across_projects() {
    let root = FixtureGuard::new("a3-workspace");
    let developer_dir = fake_developer_dir("a3-workspace-dev");
    let ws = workspace_at(&root);
    let ld = ld_path(&developer_dir);
    let fake = workspace_driver(&ld);
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--workspace",
        "ws",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the workspace builds: {err}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");

    // The report names the loaded workspace: both projects, every target
    // with its project, and the dependency order (dependencies first).
    assert_eq!(
        value["workspace"]["projects"],
        serde_json::json!(["App", "MathLib"])
    );
    let order: Vec<&str> = value["workspace"]["order"]
        .as_array()
        .expect("order array")
        .iter()
        .map(|name| name.as_str().expect("name"))
        .collect();
    assert_eq!(
        order,
        ["MathLib", "App"],
        "the dependency builds before the dependent"
    );
    let workspace_targets = value["workspace"]["targets"]
        .as_array()
        .expect("workspace targets");
    assert_eq!(workspace_targets.len(), 2, "both projects' targets load");
    assert!(
        workspace_targets
            .iter()
            .any(|target| target["name"] == "MathLib" && target["project"] == "MathLib"),
        "the library target rides the workspace: {workspace_targets:?}"
    );
    assert!(
        workspace_targets
            .iter()
            .any(|target| target["name"] == "App" && target["project"] == "App"),
        "the application target rides the workspace: {workspace_targets:?}"
    );

    // The executable built and bundled under the workspace root.
    assert!(ws.join("build/bin/App").is_file());
    assert!(ws.join("build/App.app/Contents/Info.plist").is_file());

    // The journal proves the ordering contract: every App action declares
    // MathLib's actions among its dependencies (the scheduler runs the
    // graph in dependency order, not insertion order).
    let events = journal_events(value["journal"].as_str().expect("journal path"));
    let starts: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["kind"] == "action_start")
        .collect();
    let mathlib_ids: Vec<&str> = starts
        .iter()
        .copied()
        .filter_map(|event| event["action_id"].as_str())
        .filter(|id| id.contains("MathLib"))
        .collect();
    assert!(!mathlib_ids.is_empty(), "MathLib's actions ran: {starts:?}");
    let app_starts: Vec<&serde_json::Value> = starts
        .iter()
        .copied()
        .filter(|event| {
            event["action_id"].as_str().is_some_and(|id| {
                id.contains("App")
                    && !id.starts_with("link:")
                    && !id.starts_with("bundle:")
                    && !id.starts_with("sign:")
            })
        })
        .collect();
    assert!(!app_starts.is_empty(), "App's actions ran: {starts:?}");
    for event in &app_starts {
        let deps = event["deps"].as_array().expect("deps array");
        assert!(
            deps.iter()
                .any(|dep| mathlib_ids.contains(&dep.as_str().expect("dep id"))),
            "the App action {} declares MathLib's actions: {}",
            event["action_id"],
            event["deps"]
        );
    }

    // With one worker the fake tools execute in dependency order: the
    // MathLib invocation completes before the App invocation starts.
    let invocations = fake.invocations();
    let mathlib_pos = invocations
        .iter()
        .position(|request| request.argv.iter().any(|part| part == "MathLib"))
        .expect("MathLib compiled");
    let app_pos = invocations
        .iter()
        .position(|request| request.argv.iter().any(|part| part == "App"))
        .expect("App compiled");
    assert!(
        mathlib_pos < app_pos,
        "dependency order holds at execution: {mathlib_pos} < {app_pos}"
    );
}

// HM-55 A3, quoted verbatim: "A multi-project workspace builds targets in
// dependency order across projects (fake)."
//
// A workspace whose target graph is cyclic is refused with a typed
// failure naming the cycle — the scheduler would deadlock otherwise.
#[test]
fn a3_refuses_a_cyclic_workspace_target_graph() {
    let root = FixtureGuard::new("a3-cycle");
    let developer_dir = fake_developer_dir("a3-cycle-dev");
    let ws = root.path("ws");
    for (dir, depends_on) in [("Alpha", "Beta"), ("Beta", "Alpha")] {
        let pkg = ws.join(dir);
        std::fs::create_dir_all(pkg.join(format!("Sources/{dir}"))).expect("sources");
        std::fs::write(
            pkg.join("Package.swift"),
            format!(
                "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
                 name: \"{dir}\",\n    dependencies: [\n        .package(name: \
                 \"{depends_on}\", path: \"../{depends_on}\")\n    ],\n    targets: [\n        \
                 .target(\n            name: \"{dir}\",\n            dependencies: [\n                \
                 .product(name: \"{depends_on}\", package: \"{depends_on}\")\n            ]\n        \
                 )\n    ]\n)\n"
            ),
        )
        .expect("manifest");
        std::fs::write(pkg.join(format!("Sources/{dir}/{dir}.swift")), "// cycle\n")
            .expect("source");
    }
    let fake = Arc::new(FakeDriver::new(Vec::new()));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let argv = vec![
        "hobereau",
        "--repo",
        repo.as_str(),
        "build",
        "--workspace",
        "ws",
    ];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 1, "a cyclic workspace fails the build");
    assert!(err.contains("cycle"), "the failure names the cycle: {err}");
}

// --- the intra-project dependency edges (the 24-module corpus gap) -------

/// The single-package multi-target fixture: one package whose executable
/// target `App` imports the library target `MathLib` — declared AFTER it
/// in the manifest, so the insertion order is exactly the order the
/// dependency-first ordering must override.
fn single_package_at(root: &FixtureGuard) -> PathBuf {
    let pkg = root.path("pkg");
    std::fs::create_dir_all(pkg.join("Sources/App")).expect("app sources");
    std::fs::create_dir_all(pkg.join("Sources/MathLib")).expect("lib sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"Pkg\",\n    targets: [\n        .executableTarget(\n            name: \"App\",\n            \
         dependencies: [.target(name: \"MathLib\")]\n        ),\n        \
         .target(name: \"MathLib\")\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(pkg.join("Sources/App/App.swift"), "// app\n").expect("app source");
    std::fs::write(pkg.join("Sources/MathLib/MathLib.swift"), "// lib\n").expect("lib source");
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"Pkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.single-package\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("app manifest");
    pkg
}

// HM-55 A3, quoted verbatim: "A multi-project workspace builds targets in
// dependency order across projects (fake)."
//
// The intra-project half of the same contract: the ordering edges are the
// manifest's OWN target edges too, so a module never compiles before the
// modules it imports (the 24-module corpus caught App compiling first
// because only the cross-project edges reached the ordering), and an
// executable links its objects plus every library target it transitively
// depends on — the link's inputs are the closure, not the target alone.
#[test]
fn a3_intra_project_edges_order_the_plan_and_the_link_takes_the_closure() {
    let root = FixtureGuard::new("a3-intra-project");
    let developer_dir = fake_developer_dir("a3-intra-dev");
    let pkg = single_package_at(&root);
    let ld = ld_path(&developer_dir);
    // The single-package object layout hbr-compile declares: the source
    // stem is package-relative (`build/<module>/Sources/<module>/<stem>.o`).
    let mathlib_object = macho_object(b"MathLib compile product".as_slice()).expect("fixture fits");
    let app_object = macho_object(b"App compile product".as_slice()).expect("fixture fits");
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "MathLib"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/MathLib/Sources/MathLib/MathLib.o", mathlib_object)
        .creates(
            "build/MathLib/MathLib.swiftmodule",
            b"MathLib interface".to_vec(),
        ),
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/App/Sources/App/App.o", app_object)
        .creates("build/App/App.swiftmodule", b"App interface".to_vec()),
        fake_link_step(&ld, "build/bin/App"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();

    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "pkg",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the package builds: {err}");
    serde_json::from_str::<serde_json::Value>(out.trim()).expect("one JSON object");

    // The executable built and bundled under the package.
    assert!(pkg.join("build/bin/App").is_file());
    assert!(pkg.join("build/App.app/Contents/Info.plist").is_file());

    // Dependency order at execution: MathLib's compile completes before
    // App's starts (the manifest declares App first, so only the
    // dependency-first ordering can produce this sequence).
    let invocations = fake.invocations();
    let mathlib_pos = invocations
        .iter()
        .position(|request| {
            request.argv.iter().any(|part| part == "-module-name")
                && request.argv.iter().any(|part| part == "MathLib")
        })
        .expect("MathLib compiled");
    let app_pos = invocations
        .iter()
        .position(|request| {
            request.argv.iter().any(|part| part == "-module-name")
                && request.argv.iter().any(|part| part == "App")
        })
        .expect("App compiled");
    assert!(
        mathlib_pos < app_pos,
        "the imported module compiles before its importer: {mathlib_pos} < {app_pos}"
    );

    // The link's inputs are the closure: the ld invocation carries App's
    // own object AND MathLib's (the executable links every library target
    // it transitively depends on).
    let link = invocations
        .iter()
        .find(|request| {
            request
                .argv
                .first()
                .is_some_and(|part| part.as_str() == ld.display().to_string().as_str())
        })
        .expect("the executable links");
    assert!(
        link.argv.iter().any(|part| part.contains("build/App/")),
        "the link carries the executable's own object: {:?}",
        link.argv
    );
    assert!(
        link.argv.iter().any(|part| part.contains("build/MathLib/")),
        "the link carries the imported library's object: {:?}",
        link.argv
    );
}

/// The real T3 corpus run over the external `SwiftPM` packages surfaced
/// the project-loading half of the compiler-parity gaps: a target's
/// `headerSearchPath` is relative to the target's own directory, `SwiftPM`
/// exposes the target's and its C dependencies' public `include` directory
/// to clang, and Swift's `package` access level needs the package name.
/// The loaded project carries all three.
#[test]
fn corpus_swiftpm_header_search_paths_and_package_name_lower_into_the_targets() {
    let root = FixtureGuard::new("corpus-settings");
    let pkg = root.path("pkg");
    for dir in [
        "Core/Private",
        "Core/include/Core",
        "App/include/App",
        "App/Sources",
    ] {
        std::fs::create_dir_all(pkg.join(dir)).expect("fixture dir");
    }
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\n\
         let package = Package(\n    name: \"CorpusFix\",\n    targets: [\n        \
         .target(name: \"Core\", path: \"Core\", cSettings: [.headerSearchPath(\"Private\")]),\n        \
         .target(name: \"App\", dependencies: [\"Core\"], path: \"App\")\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(pkg.join("Core/Foo.m"), "@implementation Foo @end\n").expect("core source");
    std::fs::write(pkg.join("Core/Private/Secret.h"), "#define SECRET 1\n")
        .expect("private header");
    std::fs::write(pkg.join("Core/include/Core/Core.h"), "#define CORE 1\n").expect("core header");
    std::fs::write(pkg.join("App/Sources/main.swift"), "print(1)\n").expect("app source");
    std::fs::write(pkg.join("App/include/App/App.h"), "#define APP 1\n").expect("app header");
    let env = std::collections::BTreeMap::new();
    let driver = std::sync::Arc::new(hbr_fixtures::FakeDriver::new(Vec::new()))
        as std::sync::Arc<dyn hbr_exec::ToolDriver>;
    let loaded = hbr_cli::project::load_project(&pkg, &env, &driver).expect("the package loads");
    let settings_of = |name: &str| -> std::collections::BTreeMap<String, String> {
        loaded
            .targets
            .iter()
            .find(|target| target.name == name)
            .unwrap_or_else(|| panic!("target {name} is loaded"))
            .settings
            .clone()
    };
    let core = settings_of("Core");
    let search = core.get("HEADER_SEARCH_PATHS").cloned().unwrap_or_default();
    let entries: Vec<&str> = search.split_whitespace().collect();
    assert!(
        entries.contains(&"Core/Private"),
        "the declared headerSearchPath joins the target path: {search:?}"
    );
    assert!(
        entries.contains(&"Core/include"),
        "the target's public include dir joins the search path: {search:?}"
    );
    assert_eq!(
        core.get("CLANG_ENABLE_OBJC_ARC").map(String::as_str),
        Some("YES"),
        "the SwiftPM ARC default reaches the target settings"
    );
    let app = settings_of("App");
    let app_search = app.get("HEADER_SEARCH_PATHS").cloned().unwrap_or_default();
    let app_entries: Vec<&str> = app_search.split_whitespace().collect();
    assert!(
        app_entries.contains(&"App/include"),
        "the target's own public include dir is searchable: {app_search:?}"
    );
    assert!(
        app_entries.contains(&"Core/include"),
        "a C dependency's public include dir is searchable: {app_search:?}"
    );
    assert_eq!(
        core.get("SWIFT_PACKAGE_NAME").map(String::as_str),
        Some("CorpusFix")
    );
    assert_eq!(
        app.get("SWIFT_PACKAGE_NAME").map(String::as_str),
        Some("CorpusFix")
    );
}

/// The cached link path materializes the linked binary itself: after the
/// build output directory is removed, the cache-hit rebuild must recreate
/// `build/bin` before the atomic write (the real T3 corpus run hit the
/// missing directory creation on `hello-macos` with a warm cache).
#[test]
fn cached_link_hit_creates_the_missing_build_bin_directory() {
    let root = FixtureGuard::new("corpus-link-dir");
    let developer_dir = fake_developer_dir("corpus-link-dir-dev");
    let pkg = demo_app_at(&root, "AppPkg");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = root.path(".").to_str().expect("utf8").to_owned();
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--project",
        "AppPkg",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the first build: {err} {out}");
    assert!(pkg.join("build/bin/HelloApp").is_file());
    std::fs::remove_dir_all(pkg.join("build/bin")).expect("the binary directory is cleared");
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 0,
        "the cache-hit rebuild recreates the directory: {err} {out}"
    );
    assert!(
        pkg.join("build/bin/HelloApp").is_file(),
        "the cached binary materializes into the recreated directory"
    );
}

// --- the external SwiftPM package dependency build lane ----------------

/// The pinned revision of the external `MathKit` dependency fixture.
const EXT_REV: &str = "532d8b529501fb73a2455b179e8aaa96b35ab308";

/// The declarative manifest of the external dependency package: one
/// library product `MathKit` provided by the target `MathKit`.
const EXT_DEP_MANIFEST: &str = "// swift-tools-version:5.9\nimport PackageDescription\n\
let package = Package(\n    name: \"MathKit\",\n    products: [\n        \
.library(name: \"MathKit\", targets: [\"MathKit\"])\n    ],\n    targets: [\n        \
.target(name: \"MathKit\")\n    ]\n)\n";

/// The remote-dependency fixture: `Pkg` declares one remote `.package`
/// pinned in `Package.resolved`, and the pinned checkout already sits
/// under `.hobereau/deps/mathkit` at the pin (a `.git` marker plus the
/// dependency package's manifest and sources — the fetch lane re-verifies
/// the revision through `git rev-parse HEAD`).
fn external_dep_at(root: &FixtureGuard, dep_manifest: &str, dep_files: &[(&str, &str)]) -> PathBuf {
    let pkg = root.path("Pkg");
    std::fs::create_dir_all(pkg.join("Sources/Root")).expect("root sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"RootPkg\",\n    dependencies: [\n        .package(url: \
         \"https://github.com/example/MathKit.git\", from: \"1.0.0\")\n    ],\n    targets: [\n        \
         .executableTarget(\n            name: \"Root\",\n            dependencies: [\n                \
         .product(name: \"MathKit\", package: \"mathkit\")\n            ]\n        )\n    ]\n)\n",
    )
    .expect("root manifest");
    std::fs::write(pkg.join("Sources/Root/main.swift"), "// root\n").expect("root source");
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"RootPkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.extdeps\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("project manifest");
    std::fs::write(
        pkg.join("Package.resolved"),
        format!(
            "{{\n  \"pins\" : [\n    {{\n      \"identity\" : \"mathkit\",\n      \"kind\" : \
             \"remoteSourceControl\",\n      \"location\" : \
             \"https://github.com/example/MathKit.git\",\n      \"state\" : {{ \"revision\" : \
             \"{EXT_REV}\", \"version\" : \"1.0.0\" }}\n    }}\n  ],\n  \"version\" : 2\n}}\n"
        ),
    )
    .expect("resolved");
    let checkout = pkg.join(".hobereau/deps/mathkit");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout git");
    std::fs::write(checkout.join("Package.swift"), dep_manifest).expect("dep manifest");
    for (path, text) in dep_files {
        let file = checkout.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dep dir");
        std::fs::write(file, text).expect("dep source");
    }
    pkg
}

/// An external dependency's targets build before their dependent root
/// targets: the resolved checkout feeds the fetch lane through the
/// `ToolDriver` seam, its package loads through the manifest path, its
/// lowered targets compile first and the importer's `swiftc` carries the
/// dependency module search path (the hm55-extdeps slice of the corpus
/// `SwiftPM` lane).
#[test]
fn external_swiftpm_dependency_targets_build_before_their_dependents() {
    let root = FixtureGuard::new("extdeps-build");
    let developer_dir = fake_developer_dir("extdeps-build-dev");
    let pkg = external_dep_at(
        &root,
        EXT_DEP_MANIFEST,
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        fake_module_step("MathKit", ".hobereau/deps/mathkit/Sources/MathKit/MathKit"),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the dependency builds: {err} {out}");
    assert!(
        pkg.join("build/bin/Root").is_file(),
        "the executable links the dependency closure"
    );

    let invocations = fake.invocations();
    let git_calls: Vec<&hbr_exec::ToolRequest> = invocations
        .iter()
        .filter(|request| request.argv.first().map(String::as_str) == Some("git"))
        .collect();
    assert_eq!(
        git_calls.len(),
        1,
        "the checkout at the pin verifies with one rev-parse (no clone): {git_calls:?}"
    );
    assert_eq!(git_calls[0].argv, vec!["git", "rev-parse", "HEAD"]);
    assert_eq!(git_calls[0].tag, "swiftpm-fetch");
    assert!(
        git_calls[0].cwd.ends_with(".hobereau/deps/mathkit"),
        "the verify runs inside the checkout: {}",
        git_calls[0].cwd.display()
    );

    let module_invocation = |module: &str| {
        invocations
            .iter()
            .position(|request| {
                request.argv.len() > 2
                    && request.argv[0] == "swiftc"
                    && request.argv[1] == "-module-name"
                    && request.argv[2] == module
            })
            .unwrap_or_else(|| panic!("{module} compiled"))
    };
    let dep_pos = module_invocation("MathKit");
    let root_pos = module_invocation("Root");
    assert!(
        dep_pos < root_pos,
        "the dependency module compiles before its importer: {dep_pos} < {root_pos}"
    );
    let dep_argv = &invocations[dep_pos].argv;
    assert!(
        dep_argv
            .iter()
            .any(|part| part == ".hobereau/deps/mathkit/Sources/MathKit/MathKit.swift"),
        "the dependency compiles its repo-relative checkout source: {dep_argv:?}"
    );
    let root_argv = &invocations[root_pos].argv;
    assert!(
        root_argv.iter().any(|part| part == "-Ibuild/MathKit"),
        "the importer searches the dependency module directory: {root_argv:?}"
    );
    assert!(
        root_argv
            .iter()
            .any(|part| part == "Sources/Root/main.swift"),
        "the root target compiles its own source: {root_argv:?}"
    );
    let link = invocations
        .iter()
        .find(|request| {
            request
                .argv
                .first()
                .is_some_and(|part| part.as_str() == ld.display().to_string().as_str())
        })
        .expect("the executable links");
    assert!(
        link.argv.iter().any(|part| part.contains("build/MathKit/")),
        "the link carries the dependency's object: {:?}",
        link.argv
    );
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// An unpinned remote dependency fails closed before any subprocess runs:
// the fetch lane's pin gate refuses it through the real loader.
#[test]
fn external_swiftpm_dependency_without_a_pin_fails_closed_before_any_git_call() {
    let root = FixtureGuard::new("extdeps-unpinned");
    let developer_dir = fake_developer_dir("extdeps-unpinned-dev");
    let pkg = external_dep_at(
        &root,
        EXT_DEP_MANIFEST,
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    std::fs::remove_file(pkg.join("Package.resolved")).expect("the pin file is removed");
    let fake = Arc::new(FakeDriver::new(Vec::new()));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--repo", repo.as_str(), "build"];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 1, "an unpinned dependency fails the build: {err}");
    assert!(
        err.contains("no usable pin in Package.resolved"),
        "the failure names the missing pin: {err}"
    );
    assert!(
        !fake
            .invocations()
            .iter()
            .any(|request| request.argv.first().map(String::as_str) == Some("git")),
        "no git invocation runs before the pin gate: {:?}",
        fake.invocations()
    );
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// A root target naming a product no resolved package provides fails
// closed, naming the product — never a silently dropped edge.
#[test]
fn external_swiftpm_dependency_product_with_no_provider_fails_closed() {
    let root = FixtureGuard::new("extdeps-missing-product");
    let developer_dir = fake_developer_dir("extdeps-missing-product-dev");
    let pkg = external_dep_at(
        &root,
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [\n        .library(name: \"OtherKit\", targets: \
         [\"MathKit\"])\n    ],\n    targets: [\n        .target(name: \"MathKit\")\n    ]\n)\n",
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    let fake = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
    )]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--repo", repo.as_str(), "build"];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 1, "an unprovided product fails the build: {err}");
    assert!(
        err.contains("MathKit") && err.contains("no resolved package provides"),
        "the failure names the product and the provider gap: {err}"
    );
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// Two loaded targets sharing a name would collide in `build/<name>`:
// the loader refuses the merge typed instead of overwriting outputs.
#[test]
fn external_swiftpm_dependency_target_name_collision_fails_closed() {
    let root = FixtureGuard::new("extdeps-collision");
    let developer_dir = fake_developer_dir("extdeps-collision-dev");
    let pkg = external_dep_at(
        &root,
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [\n        .library(name: \"MathKit\", targets: \
         [\"Root\"])\n    ],\n    targets: [\n        .target(name: \"Root\")\n    ]\n)\n",
        &[("Sources/Root/Root.swift", "// clash\n")],
    );
    let fake = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
    )]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--repo", repo.as_str(), "build"];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 1, "a target name collision fails the build: {err}");
    assert!(
        err.contains("Root") && err.contains("twice"),
        "the failure names the colliding target: {err}"
    );
}

// --- the transitive pinned dependency packages --------------------------

/// The manifest of the pinned dependency whose own target depends on a
/// product of a second, transitively pinned package (`inlinekit`): the
/// root manifest declares only `MathKit`, never `InlineKit`.
const TRANSITIVE_MATHKIT_MANIFEST: &str = "// swift-tools-version:5.9\n\
import PackageDescription\nlet package = Package(\n    name: \"MathKit\",\n    products: [\n        \
.library(name: \"MathKit\", targets: [\"MathKit\"])\n    ],\n    dependencies: [\n        \
.package(url: \"https://github.com/example/InlineKit.git\", from: \"1.0.0\")\n    ],\n    \
targets: [\n        .target(name: \"MathKit\", dependencies: [\n            \
.product(name: \"InlineKit\", package: \"inlinekit\")\n        ])\n    ]\n)\n";

/// The manifest of the transitively pinned `InlineKit` package.
const TRANSITIVE_INLINE_MANIFEST: &str = "// swift-tools-version:5.9\n\
import PackageDescription\nlet package = Package(\n    name: \"InlineKit\",\n    products: [\n        \
.library(name: \"InlineKit\", targets: [\"InlineKit\"])\n    ],\n    targets: [\n        \
.target(name: \"InlineKit\")\n    ]\n)\n";

/// The transitive fixture: `Pkg` declares only `MathKit`; `Package.resolved`
/// pins `mathkit` and the transitive `inlinekit`, and both pinned checkouts
/// sit under `.hobereau/deps` at the pin.
fn external_transitive_dep_at(root: &FixtureGuard, inline_state: &str) -> PathBuf {
    let pkg = external_dep_at(
        root,
        TRANSITIVE_MATHKIT_MANIFEST,
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    std::fs::write(
        pkg.join("Package.resolved"),
        format!(
            "{{\n  \"pins\" : [\n    {{\n      \"identity\" : \"mathkit\",\n      \"kind\" : \
             \"remoteSourceControl\",\n      \"location\" : \
             \"https://github.com/example/MathKit.git\",\n      \"state\" : {{ \"revision\" : \
             \"{EXT_REV}\", \"version\" : \"1.0.0\" }}\n    }},\n    {{\n      \"identity\" : \
             \"inlinekit\",\n      \"kind\" : \"remoteSourceControl\",\n      \"location\" : \
             \"https://github.com/example/InlineKit.git\",\n      \"state\" : {{ {inline_state} \
             }}\n    }}\n  ],\n  \"version\" : 2\n}}\n"
        ),
    )
    .expect("resolved");
    let inline = pkg.join(".hobereau/deps/inlinekit");
    std::fs::create_dir_all(inline.join(".git")).expect("inline checkout git");
    std::fs::create_dir_all(inline.join("Sources/InlineKit")).expect("inline sources");
    std::fs::write(inline.join("Package.swift"), TRANSITIVE_INLINE_MANIFEST)
        .expect("inline manifest");
    std::fs::write(
        inline.join("Sources/InlineKit/InlineKit.swift"),
        "// inline\n",
    )
    .expect("inline source");
    pkg
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// The pinned packages the root manifest does not declare (the transitive
// pins of `Package.resolved`) load into the plan too: the dependency
// `MathKit` depends on the `InlineKit` product of the transitively pinned
// package, so its target compiles before `MathKit`, its module search
// path reaches the dependent and the link carries its object.
#[test]
fn transitive_pinned_dependency_targets_load_and_satisfy_the_product_edge() {
    let root = FixtureGuard::new("extdeps-transitive");
    let developer_dir = fake_developer_dir("extdeps-transitive-dev");
    let pkg = external_transitive_dep_at(
        &root,
        &format!("\"revision\" : \"{EXT_REV}\", \"version\" : \"1.0.0\""),
    );
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        fake_module_step(
            "InlineKit",
            ".hobereau/deps/inlinekit/Sources/InlineKit/InlineKit",
        ),
        fake_module_step("MathKit", ".hobereau/deps/mathkit/Sources/MathKit/MathKit"),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the transitive dependency builds: {err} {out}");
    assert!(
        pkg.join("build/bin/Root").is_file(),
        "the executable links the transitive closure"
    );

    let invocations = fake.invocations();
    let git_cwds: Vec<String> = invocations
        .iter()
        .filter(|request| request.argv.first().map(String::as_str) == Some("git"))
        .map(|request| request.cwd.display().to_string())
        .collect();
    assert!(
        git_cwds
            .iter()
            .any(|cwd| cwd.ends_with(".hobereau/deps/mathkit")),
        "the declared checkout verifies: {git_cwds:?}"
    );
    assert!(
        git_cwds
            .iter()
            .any(|cwd| cwd.ends_with(".hobereau/deps/inlinekit")),
        "the transitive checkout verifies at its pin: {git_cwds:?}"
    );

    let module_invocation = |module: &str| {
        invocations
            .iter()
            .position(|request| {
                request.argv.len() > 2
                    && request.argv[0] == "swiftc"
                    && request.argv[1] == "-module-name"
                    && request.argv[2] == module
            })
            .unwrap_or_else(|| panic!("{module} compiled"))
    };
    let inline_pos = module_invocation("InlineKit");
    let math_pos = module_invocation("MathKit");
    let root_pos = module_invocation("Root");
    assert!(
        inline_pos < math_pos && math_pos < root_pos,
        "the transitive module compiles before its consumer: {inline_pos} < {math_pos} < \
         {root_pos}"
    );
    let math_argv = &invocations[math_pos].argv;
    assert!(
        math_argv.iter().any(|part| part == "-Ibuild/InlineKit"),
        "the dependent searches the transitive module directory: {math_argv:?}"
    );
    let link = invocations
        .iter()
        .find(|request| {
            request
                .argv
                .first()
                .is_some_and(|part| part.as_str() == ld.display().to_string().as_str())
        })
        .expect("the executable links");
    assert!(
        link.argv
            .iter()
            .any(|part| part.contains("build/InlineKit/")),
        "the link carries the transitive object: {:?}",
        link.argv
    );
}

// HM-55 Scope (in), quoted verbatim: "build with -workspace/-project/
// -package/-scheme/-target/-configuration/-destination/-sdk/-arch; list;
// show-settings [--json]; --print-commands; --result-json."
//
// A transitive pin without a revision fails closed before the fetch lane
// touches its checkout: the same pin gate as the root-declared
// dependencies.
#[test]
fn transitive_pin_without_revision_fails_closed_before_its_git_call() {
    let root = FixtureGuard::new("extdeps-transitive-unpinned");
    let developer_dir = fake_developer_dir("extdeps-transitive-unpinned-dev");
    let pkg = external_transitive_dep_at(&root, "\"version\" : \"1.0.0\"");
    let fake = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
    )]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--repo", repo.as_str(), "build"];
    let (exit, _, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 1, "a revision-less transitive pin fails: {err}");
    assert!(
        err.contains("inlinekit") && err.contains("no revision"),
        "the failure names the transitive pin and its missing revision: {err}"
    );
    assert!(
        !fake
            .invocations()
            .iter()
            .any(|request| request.cwd.ends_with(".hobereau/deps/inlinekit")),
        "no git call touches the unpinned transitive checkout: {:?}",
        fake.invocations()
    );
}

// --- the xcodeproj frontier (the corpus `xcodeproj-app` entries) --------

/// A minimal but real `.pbxproj` document: one native application target
/// `name` whose one Swift source lives at `Sources/<name>/main.swift`,
/// built under `sdkroot`. The template's `__NAME__`/`__SDKROOT__` slots
/// keep the `OpenStep` plist braces out of the format string.
fn xcodeproj_document(name: &str, sdkroot: &str) -> String {
    const TEMPLATE: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
		AA00000000000000000000A1 = { isa = PBXBuildFile; fileRef = AA00000000000000000000A2; };
		AA00000000000000000000A2 = { isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = "main.swift"; sourceTree = "<group>"; };
		AA00000000000000000000A3 = { isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = (AA00000000000000000000A1); runOnlyForDeploymentPostprocessing = 0; };
		AA00000000000000000000B1 = { isa = PBXFileReference; explicitFileType = "wrapper.application"; includeInIndex = 0; path = "__NAME__.app"; sourceTree = BUILT_PRODUCTS_DIR; };
		AA00000000000000000000C1 = { isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; };
		AA00000000000000000000D1 = { isa = PBXGroup; children = (AA00000000000000000000D2, AA00000000000000000000D3); sourceTree = "<group>"; };
		AA00000000000000000000D2 = { isa = PBXGroup; children = (AA00000000000000000000A2); path = "Sources/__NAME__"; sourceTree = "<group>"; };
		AA00000000000000000000D3 = { isa = PBXGroup; name = Products; children = (AA00000000000000000000B1); sourceTree = "<group>"; };
		AA00000000000000000000E1 = {
			isa = PBXNativeTarget;
			buildConfigurationList = AA00000000000000000000E2;
			buildPhases = (AA00000000000000000000A3, AA00000000000000000000C1);
			buildRules = ();
			dependencies = ();
			name = __NAME__;
			productName = __NAME__;
			productReference = AA00000000000000000000B1;
			productType = "com.apple.product-type.application";
		};
		AA00000000000000000000E2 = { isa = XCConfigurationList; buildConfigurations = (AA00000000000000000000E3, AA00000000000000000000E4); };
		AA00000000000000000000E3 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_NAME = "$(TARGET_NAME)";
				PRODUCT_BUNDLE_IDENTIFIER = "dev.hobereau.__NAME__";
				GENERATE_INFOPLIST_FILE = YES;
				CODE_SIGN_IDENTITY = "-";
				SDKROOT = __SDKROOT__;
				SWIFT_VERSION = 5.0;
			};
			name = Debug;
		};
		AA00000000000000000000E4 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				PRODUCT_NAME = "$(TARGET_NAME)";
				PRODUCT_BUNDLE_IDENTIFIER = "dev.hobereau.__NAME__";
				GENERATE_INFOPLIST_FILE = YES;
				CODE_SIGN_IDENTITY = "-";
				SDKROOT = __SDKROOT__;
				SWIFT_VERSION = 5.0;
			};
			name = Release;
		};
		AA00000000000000000000F1 = {
			isa = PBXProject;
			name = __NAME__;
			buildConfigurationList = AA00000000000000000000F2;
			mainGroup = AA00000000000000000000D1;
			productRefGroup = AA00000000000000000000D3;
			targets = (AA00000000000000000000E1);
		};
		AA00000000000000000000F2 = { isa = XCConfigurationList; buildConfigurations = (AA00000000000000000000F3, AA00000000000000000000F4); };
		AA00000000000000000000F3 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				MACOSX_DEPLOYMENT_TARGET = 13.0;
				SDKROOT = __SDKROOT__;
			};
			name = Debug;
		};
		AA00000000000000000000F4 = {
			isa = XCBuildConfiguration;
			buildSettings = {
				MACOSX_DEPLOYMENT_TARGET = 13.0;
				SDKROOT = __SDKROOT__;
			};
			name = Release;
		};
	};
	rootObject = AA00000000000000000000F1;
}
"#;
    TEMPLATE
        .replace("__NAME__", name)
        .replace("__SDKROOT__", sdkroot)
}

/// Places the xcodeproj fixture at `root`: `<Name>.xcodeproj/project.pbxproj`
/// plus its one Swift source.
fn place_xcodeproj(root: &Path, name: &str, sdkroot: &str) {
    let project = root.join(format!("{name}.xcodeproj"));
    std::fs::create_dir_all(&project).expect("xcodeproj dir");
    std::fs::write(
        project.join("project.pbxproj"),
        xcodeproj_document(name, sdkroot),
    )
    .expect("pbxproj written");
    let sources = root.join(format!("Sources/{name}"));
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "print(\"hello\")\n").expect("source written");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The corpus `xcodeproj-app` entries failed `hobereau verify` with
/// "Package.swift is unreadable": the project frontier only knew
/// `SwiftPM`. An `.xcodeproj` root lowers through the real
/// `hbr-pbxproj`/`hbr-model` stack (`load_project`, the shared frontier
/// `show-settings` and the build consume), and `verify` plans, compiles,
/// links and mirrors the real target.
#[test]
fn a4_xcodeproj_project_root_loads_and_verifies_through_the_pbxproj_frontier() {
    let root = FixtureGuard::new("xcodeproj-verify");
    let app = root.path("app");
    place_xcodeproj(&app, "HelloApp", "macosx");

    // The frontier: the real pbxproj lowering fills the loaded project.
    let env = BTreeMap::new();
    let empty = Arc::new(hbr_fixtures::FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let loaded = hbr_cli::project::load_project(&app, &env, &empty).expect("the xcodeproj loads");
    assert_eq!(loaded.manifest.project.name, "HelloApp");
    let target = loaded
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("the native target lowers");
    assert_eq!(target.sources, vec!["Sources/HelloApp/main.swift"]);
    assert_eq!(
        target.settings.get("SDKROOT").map(String::as_str),
        Some("macosx")
    );

    // The query surface consumes the same frontier (no "Package.swift is
    // unreadable"): `list` publishes the real target and `show-settings`
    // resolves the tuple's table.
    let repo = app.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run(&["hobereau", "--json", "--repo", &repo, "list"]);
    assert_eq!(exit, 0, "list over the xcodeproj: {err}");
    let listed: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(listed["schema"], "hobereau-list-v1");
    assert_eq!(listed["project"], "HelloApp");
    assert_eq!(listed["targets"][0]["name"], "HelloApp");

    let (exit, out, err) = run(&[
        "hobereau",
        "--json",
        "--repo",
        &repo,
        "show-settings",
        "--target",
        "HelloApp",
    ]);
    assert_eq!(exit, 0, "show-settings over the xcodeproj: {err}");
    let settings: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(settings["schema"], "show-settings-v1");
    assert_eq!(settings["settings"]["PRODUCT_NAME"], "HelloApp");

    // `verify` plans and builds the xcodeproj at the original root and in
    // the mirror checkout with the scripted tools (T2) and reports R0.
    let developer_dir = fake_developer_dir("xcodeproj-verify-dev");
    let fake = driver(&ld_path(&developer_dir));
    let verify_env = build_env(&root.path("."), &developer_dir);
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", &repo, "verify"],
        &fake,
        &verify_env,
    );
    assert_eq!(exit, 0, "verify over the xcodeproj: {err} {out}");
    let verdict: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(verdict["reproducible"], true, "{verdict}");
    assert_eq!(verdict["targets"][0]["name"], "HelloApp");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// A root carrying neither `Package.swift` nor an `.xcodeproj` fails
/// closed with the orchestration diagnostic naming both frontiers (never
/// the old misleading "Package.swift is unreadable" when the root simply
/// has no frontier), and an ambiguous root with two `.xcodeproj` bundles
/// refuses naming both instead of guessing (`HBR-0935`).
#[test]
fn a4_the_xcodeproj_frontier_fails_closed_when_missing_or_ambiguous() {
    let root = FixtureGuard::new("xcodeproj-frontier-negative");
    let empty = root.path("empty");
    std::fs::create_dir_all(&empty).expect("empty root");
    let env = BTreeMap::new();
    let driver = Arc::new(hbr_fixtures::FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let error = hbr_cli::project::load_project(&empty, &env, &driver)
        .err()
        .expect("a root without a frontier refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0902");
    let message = error.diagnostic().message().to_owned();
    assert!(message.contains("Package.swift"), "{message}");
    assert!(message.contains(".xcodeproj"), "{message}");

    let ambiguous = root.path("ambiguous");
    place_xcodeproj(&ambiguous, "First", "macosx");
    place_xcodeproj(&ambiguous, "Second", "macosx");
    let error = hbr_cli::project::load_project(&ambiguous, &env, &driver)
        .err()
        .expect("two xcodeproj bundles refuse");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0935");
    let message = error.diagnostic().message().to_owned();
    assert!(message.contains("First.xcodeproj"), "{message}");
    assert!(message.contains("Second.xcodeproj"), "{message}");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The non-macOS `xcodeproj-app` entries (iOS, watchOS, visionOS) load
/// through the real pbxproj stack and stop at its phase-1 platform fence
/// with the pbxproj diagnostic (`HBR-0404`), not a generic frontier
/// error — the honest refusal for the parts this slice cannot reach.
#[test]
fn a4_xcodeproj_non_macos_sdkroot_fails_closed_with_the_pbxproj_diagnostic() {
    let root = FixtureGuard::new("xcodeproj-platform");
    let app = root.path("ios-app");
    place_xcodeproj(&app, "IosApp", "iphoneos");
    let env = BTreeMap::new();
    let driver = Arc::new(hbr_fixtures::FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let error = hbr_cli::project::load_project(&app, &env, &driver)
        .err()
        .expect("an iOS xcodeproj refuses at the phase-1 platform fence");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
    assert!(
        error.diagnostic().message().contains("iphoneos"),
        "the diagnostic names the SDKROOT: {}",
        error.diagnostic().message()
    );
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// iina's `OpenInIINA` extension carries `INFOPLIST_FILE =
/// $(TARGET_NAME)/Info.plist` and `PRODUCT_BUNDLE_IDENTIFIER =
/// com.colliderli.iina.$(TARGET_NAME)` in its xcconfig: the bundle stage
/// resolves the target's settings through the canonical stack before it
/// reads the plist and synthesizes the bundle identity, rather than
/// treating the raw templates as paths and literal strings.
#[test]
fn a4_xcodeproj_infoplist_file_and_bundle_identifier_resolve_through_the_settings_stack() {
    let root = FixtureGuard::new("xcodeproj-infoplist");
    let app = root.path("app");
    place_xcodeproj(&app, "HelloApp", "macosx");
    let project = app.join("HelloApp.xcodeproj/project.pbxproj");
    let document = std::fs::read_to_string(&project)
        .expect("pbxproj readable")
        .replace(
            "PRODUCT_BUNDLE_IDENTIFIER = \"dev.hobereau.HelloApp\";",
            "PRODUCT_BUNDLE_IDENTIFIER = \"dev.hobereau.$(TARGET_NAME)\";",
        )
        .replace(
            "GENERATE_INFOPLIST_FILE = YES;",
            "GENERATE_INFOPLIST_FILE = YES;\n\t\t\t\tINFOPLIST_FILE = \"$(TARGET_NAME)/Info.plist\";",
        );
    std::fs::write(&project, document).expect("pbxproj rewritten");
    let plist_dir = app.join("HelloApp");
    std::fs::create_dir_all(&plist_dir).expect("plist dir");
    std::fs::write(
        plist_dir.join("Info.plist"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>CFBundleDevelopmentRegion</key>\n  <string>en</string>\n</dict>\n</plist>\n",
    )
    .expect("plist written");

    let developer_dir = fake_developer_dir("xcodeproj-infoplist-dev");
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        fake_module_step("HelloApp", "Sources/HelloApp/main"),
        fake_link_step(&ld, "build/bin/HelloApp"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", &repo, "build"],
        &fake,
        &env,
    );
    assert_eq!(exit, 0, "the xcodeproj builds: {err} {out}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    let bundle = value["targets"][0]["bundle"]
        .as_str()
        .expect("the bundle path is in the summary");
    let plist = std::fs::read_to_string(app.join(bundle).join("Contents/Info.plist"))
        .expect("the assembled Info.plist is readable");
    assert!(
        plist.contains("dev.hobereau.HelloApp"),
        "the bundle identifier resolves $(TARGET_NAME): {plist}"
    );
    assert!(
        !plist.contains("$("),
        "no unresolved setting templates reach the plist: {plist}"
    );
    assert!(
        plist.contains("CFBundleDevelopmentRegion"),
        "the INFOPLIST_FILE entries merge into the synthesized plist: {plist}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A dependency target may copy a resource directory (`.copy("Resources")`,
// the sentry-cocoa KSCrash test targets): the materialization accepts a
// directory as a declared resource and still refuses a missing path.
#[test]
fn external_swiftpm_dependency_accepts_a_resource_directory() {
    let root = FixtureGuard::new("extdeps-resources");
    let developer_dir = fake_developer_dir("extdeps-resources-dev");
    let dep_manifest = "// swift-tools-version:5.9\nimport PackageDescription\n\
let package = Package(\n    name: \"MathKit\",\n    products: [\n        \
.library(name: \"MathKit\", targets: [\"MathKit\"])\n    ],\n    targets: [\n        \
.target(name: \"MathKit\", resources: [.copy(\"Resources\")])\n    ]\n)\n";
    let pkg = external_dep_at(
        &root,
        dep_manifest,
        &[
            ("Sources/MathKit/MathKit.swift", "// kit\n"),
            ("Sources/MathKit/Resources/data.txt", "data\n"),
        ],
    );
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        fake_module_step("MathKit", ".hobereau/deps/mathkit/Sources/MathKit/MathKit"),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 0,
        "a dependency resource directory materializes: {err} {out}"
    );

    let missing_guard = FixtureGuard::new("extdeps-resources-missing");
    let missing = external_dep_at(
        &missing_guard,
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [\n        .library(name: \"MathKit\", \
         targets: [\"MathKit\"])\n    ],\n    targets: [\n        .target(name: \"MathKit\", \
         resources: [.copy(\"Missing\")])\n    ]\n)\n",
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    let fake = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
    )]));
    let env = build_env(&missing_guard.path("."), &developer_dir);
    let repo = missing.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_ne!(
        exit, 0,
        "a missing dependency resource still fails closed: {out}"
    );
    assert!(
        err.contains("does not exist under the target"),
        "the refusal names the missing resource: {err}"
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A local path dependency (`.package(path: "LocalKit")`, the sentry-cocoa
// `Tests/SentryTestUtilsDynamic` shape) loads from its in-root checkout,
// compiles before its dependent root target and keeps repo-relative paths.
#[test]
fn external_swiftpm_local_path_dependency_builds_before_its_dependent() {
    let root = FixtureGuard::new("localdep-build");
    let developer_dir = fake_developer_dir("localdep-build-dev");
    let pkg = root.path("Pkg");
    std::fs::create_dir_all(pkg.join("Sources/Root")).expect("root sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"RootPkg\",\n    dependencies: [\n        .package(path: \"LocalKit\")\n    ],\n    \
         targets: [\n        .executableTarget(\n            name: \"Root\",\n            \
         dependencies: [.product(name: \"LocalKit\", package: \"localkit\")]\n        )\n    ]\n)\n",
    )
    .expect("root manifest");
    std::fs::write(pkg.join("Sources/Root/main.swift"), "// root\n").expect("root source");
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"RootPkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.localdep\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("project manifest");
    let local = pkg.join("LocalKit");
    std::fs::create_dir_all(local.join("Sources/LocalKit")).expect("local sources");
    std::fs::write(
        local.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"LocalKit\",\n    products: [.library(name: \"LocalKit\", targets: [\"LocalKit\"])],\n    \
         targets: [.target(name: \"LocalKit\")]\n)\n",
    )
    .expect("local manifest");
    std::fs::write(local.join("Sources/LocalKit/LocalKit.swift"), "// kit\n").expect("kit source");
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        fake_module_step("LocalKit", "LocalKit/Sources/LocalKit/LocalKit"),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the local dependency builds: {err} {out}");
    let invocations = fake.invocations();
    assert!(
        invocations
            .iter()
            .all(|request| request.argv.first().map(String::as_str) != Some("git")),
        "a local path dependency performs no git call: {invocations:?}"
    );
    let module_pos = |module: &str| {
        invocations
            .iter()
            .position(|request| {
                request.argv.len() > 2
                    && request.argv[0] == "swiftc"
                    && request.argv[1] == "-module-name"
                    && request.argv[2] == module
            })
            .unwrap_or_else(|| panic!("{module} compiled"))
    };
    assert!(
        module_pos("LocalKit") < module_pos("Root"),
        "the local dependency module compiles before its importer"
    );
    let local_argv = &invocations[module_pos("LocalKit")].argv;
    assert!(
        local_argv
            .iter()
            .any(|part| part == "LocalKit/Sources/LocalKit/LocalKit.swift"),
        "the local dependency source stays repo-relative: {local_argv:?}"
    );
}
/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The corpus `xcodeproj-app` documents carry array-valued build
/// settings (iina, meshtastic-apple) and base configuration references
/// whose generated `.xcconfig` is absent from a clean checkout
/// (wikipedia-ios, icecubes-app). The frontier lowering lowers the array
/// space-joined and tolerates the missing base configuration, so the
/// query surface keeps working over the real document shape.
#[test]
fn a4_xcodeproj_array_settings_and_missing_base_config_load() {
    let root = FixtureGuard::new("xcodeproj-array-settings");
    let app = root.path("app");
    let project = app.join("HelloApp.xcodeproj");
    std::fs::create_dir_all(&project).expect("xcodeproj dir");
    let mut document = xcodeproj_document("HelloApp", "macosx");
    document = document.replace(
        "\t\tAA00000000000000000000B1 = {",
        "\t\tAA00000000000000000000BF = { isa = PBXFileReference; lastKnownFileType = \
text.xcconfig; path = \"Generated.xcconfig\"; sourceTree = SOURCE_ROOT; };\n\t\t\
AA00000000000000000000B1 = {",
    );
    document = document.replace(
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n",
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\t\
baseConfigurationReference = AA00000000000000000000BF;\n\t\t\tbuildSettings = {\n\t\t\t\t\
GCC_PREPROCESSOR_DEFINITIONS = (\n\t\t\t\t\t\"DEBUG=1\",\n\t\t\t\t\t\"EXTRA=2\",\n\t\t\t\t);\n",
    );
    std::fs::write(project.join("project.pbxproj"), &document).expect("pbxproj written");
    let sources = app.join("Sources/HelloApp");
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "print(\"hello\")\n").expect("source written");

    let env = BTreeMap::new();
    let empty = Arc::new(hbr_fixtures::FakeDriver::new(Vec::new())) as Arc<dyn ToolDriver>;
    let loaded = hbr_cli::project::load_project(&app, &env, &empty).expect("the xcodeproj loads");
    let target = loaded
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("the native target lowers");
    assert_eq!(
        target
            .settings
            .get("GCC_PREPROCESSOR_DEFINITIONS")
            .map(String::as_str),
        Some("DEBUG=1 EXTRA=2")
    );

    let repo = app.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run(&[
        "hobereau",
        "--json",
        "--repo",
        &repo,
        "show-settings",
        "--target",
        "HelloApp",
    ]);
    assert_eq!(exit, 0, "show-settings over the xcodeproj: {err}");
    let settings: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(settings["schema"], "show-settings-v1");
    assert_eq!(settings["settings"]["PRODUCT_NAME"], "HelloApp");
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The iina `xcodeproj-app` entry carries a base xcconfig whose
/// `SWIFT_ACTIVE_COMPILATION_CONDITIONS` is the deprecated unbracketed
/// macro form `$AVAILABLE_$(SDK_VERSION_MAJOR)`: the probed SDK's
/// version supplies `SDK_VERSION_MAJOR` (13.0 → 130000 on the fake
/// developer dir), the availability chain expands, and the swiftc argv
/// carries one `-D` per condition.
#[test]
fn a4_iina_availability_xcconfig_expands_through_the_probed_sdk_version() {
    let root = FixtureGuard::new("iina-xcconfig");
    let app = root.path("app");
    let project = app.join("HelloApp.xcodeproj");
    std::fs::create_dir_all(&project).expect("xcodeproj dir");
    let mut document = xcodeproj_document("HelloApp", "macosx");
    document = document.replace(
        "\t\tAA00000000000000000000B1 = {",
        "\t\tAA00000000000000000000BF = { isa = PBXFileReference; lastKnownFileType = \
text.xcconfig; path = \"Configs/Availability.xcconfig\"; sourceTree = SOURCE_ROOT; };\n\t\t\
AA00000000000000000000B1 = {",
    );
    document = document.replace(
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n",
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\t\
baseConfigurationReference = AA00000000000000000000BF;\n\t\t\tbuildSettings = {\n",
    );
    std::fs::write(project.join("project.pbxproj"), &document).expect("pbxproj written");
    let configs = app.join("Configs");
    std::fs::create_dir_all(&configs).expect("configs dir");
    std::fs::write(
        configs.join("Availability.xcconfig"),
        "AVAILABLE_120000 = OS_X_10_12_AVAILABLE MACOS_12_AVAILABLE\n\
         AVAILABLE_130000 = $(AVAILABLE_120000) MACOS_13_AVAILABLE\n\
         SWIFT_ACTIVE_COMPILATION_CONDITIONS = $AVAILABLE_$(SDK_VERSION_MAJOR)\n",
    )
    .expect("xcconfig written");
    let sources = app.join("Sources/HelloApp");
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "print(\"hello\")\n").expect("source written");

    let developer_dir = fake_developer_dir("iina-xcconfig-dev");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", &repo, "verify"],
        &fake,
        &env,
    );
    assert_eq!(exit, 0, "verify over the xcconfig: {err} {out}");
    let swiftc = fake
        .invocations()
        .into_iter()
        .find(|request| {
            request
                .argv
                .first()
                .is_some_and(|tool| tool.ends_with("swiftc"))
        })
        .expect("the swift module compiles");
    for condition in [
        "-DOS_X_10_12_AVAILABLE",
        "-DMACOS_12_AVAILABLE",
        "-DMACOS_13_AVAILABLE",
    ] {
        assert!(
            swiftc.argv.iter().any(|arg| arg == condition),
            "the swiftc argv carries {condition}: {:?}",
            swiftc.argv
        );
    }
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The iina `xcodeproj-app` entry's base xcconfig sets
/// `FRAMEWORK_SEARCH_PATHS = $(inherited) $(SYSTEM_LIBRARY_DIR)/PrivateFrameworks`
/// (`Configs/iina.xcconfig`): the xcodebuild system-directory builtin
/// expands instead of failing `HBR-0610`, and the swiftc argv carries the
/// search path.
#[test]
fn a4_iina_framework_search_paths_expand_through_the_system_library_builtin() {
    let root = FixtureGuard::new("iina-syslibdir");
    let app = root.path("app");
    let project = app.join("HelloApp.xcodeproj");
    std::fs::create_dir_all(&project).expect("xcodeproj dir");
    let mut document = xcodeproj_document("HelloApp", "macosx");
    document = document.replace(
        "\t\tAA00000000000000000000B1 = {",
        "\t\tAA00000000000000000000BF = { isa = PBXFileReference; lastKnownFileType = \
text.xcconfig; path = \"Configs/iina.xcconfig\"; sourceTree = SOURCE_ROOT; };\n\t\t\
AA00000000000000000000B1 = {",
    );
    document = document.replace(
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n",
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\t\
baseConfigurationReference = AA00000000000000000000BF;\n\t\t\tbuildSettings = {\n",
    );
    std::fs::write(project.join("project.pbxproj"), &document).expect("pbxproj written");
    let configs = app.join("Configs");
    std::fs::create_dir_all(&configs).expect("configs dir");
    std::fs::write(
        configs.join("iina.xcconfig"),
        "FRAMEWORK_SEARCH_PATHS = $(inherited) $(SYSTEM_LIBRARY_DIR)/PrivateFrameworks\n",
    )
    .expect("xcconfig written");
    let sources = app.join("Sources/HelloApp");
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "print(\"hello\")\n").expect("source written");

    let developer_dir = fake_developer_dir("iina-syslibdir-dev");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", &repo, "verify"],
        &fake,
        &env,
    );
    assert_eq!(exit, 0, "verify over the xcconfig: {err} {out}");
    let swiftc = fake
        .invocations()
        .into_iter()
        .find(|request| {
            request
                .argv
                .first()
                .is_some_and(|tool| tool.ends_with("swiftc"))
        })
        .expect("the swift module compiles");
    assert!(
        swiftc
            .argv
            .iter()
            .any(|arg| arg == "-F/System/Library/PrivateFrameworks"),
        "the swiftc argv carries iina's expanded framework search path: {:?}",
        swiftc.argv
    );
}

/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// An unknown reference in the availability chain still fails closed
/// (`HBR-0610`) naming the setting: the probed SDK version resolves the
/// nested name, and the assembled macro must exist on the stack.
#[test]
fn a4_iina_availability_unknown_chain_fails_closed() {
    let root = FixtureGuard::new("iina-xcconfig-unknown");
    let app = root.path("app");
    let project = app.join("HelloApp.xcodeproj");
    std::fs::create_dir_all(&project).expect("xcodeproj dir");
    let mut document = xcodeproj_document("HelloApp", "macosx");
    document = document.replace(
        "\t\tAA00000000000000000000B1 = {",
        "\t\tAA00000000000000000000BF = { isa = PBXFileReference; lastKnownFileType = \
text.xcconfig; path = \"Configs/Availability.xcconfig\"; sourceTree = SOURCE_ROOT; };\n\t\t\
AA00000000000000000000B1 = {",
    );
    document = document.replace(
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {\n",
        "\t\tAA00000000000000000000E3 = {\n\t\t\tisa = XCBuildConfiguration;\n\t\t\t\
baseConfigurationReference = AA00000000000000000000BF;\n\t\t\tbuildSettings = {\n",
    );
    std::fs::write(project.join("project.pbxproj"), &document).expect("pbxproj written");
    let configs = app.join("Configs");
    std::fs::create_dir_all(&configs).expect("configs dir");
    std::fs::write(
        configs.join("Availability.xcconfig"),
        "SWIFT_ACTIVE_COMPILATION_CONDITIONS = $AVAILABLE_$(SDK_VERSION_MAJOR)\n",
    )
    .expect("xcconfig written");
    let sources = app.join("Sources/HelloApp");
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "print(\"hello\")\n").expect("source written");

    let developer_dir = fake_developer_dir("iina-xcconfig-unknown-dev");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", &repo, "build"],
        &fake,
        &env,
    );
    assert_ne!(exit, 0, "an unknown assembled macro refuses: {out}");
    let combined = format!("{out}{err}");
    assert!(
        combined.contains("build setting failed to expand")
            && combined.contains("SWIFT_ACTIVE_COMPILATION_CONDITIONS"),
        "the failure is the typed expansion diagnostic naming the setting: {combined}"
    );
}

/// A manifest-less `SwiftPM` package carries no bundle identifier (there is
/// no `hobereau.toml` to supply one and `Package.swift` has none): the
/// loader synthesizes the deterministic SwiftPM-shaped
/// `<package>.<target>` identifier so the HM-29 plist synthesis validates
/// the executable's bundle. The real swift-nio corpus run reached the
/// bundle stage after the link lane and stopped at "Info.plist is missing
/// required keys: `CFBundleIdentifier`".
#[test]
fn manifest_less_swiftpm_package_synthesizes_a_bundle_identifier() {
    let root = FixtureGuard::new("manifest-less-id");
    let developer_dir = fake_developer_dir("manifest-less-id-dev");
    let pkg = root.path("HelloApp");
    FixtureTree::swiftpm_package("HelloApp")
        .place(&pkg)
        .expect("fixture tree");
    let ld = ld_path(&developer_dir);
    let object = macho_object(b"HelloApp compile product".as_slice()).expect("fixture fits");
    let binary = macho_object(b"HelloApp linked binary".as_slice()).expect("fixture fits");
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "HelloApp"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/HelloApp.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[
                ld.display().to_string().as_str(),
                "-o",
                "build/bin/HelloApp",
            ],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the manifest-less package builds: {err} {out}");
    let plist = std::fs::read_to_string(pkg.join("build/HelloApp.app/Contents/Info.plist"))
        .expect("the bundle carries its Info.plist");
    assert!(
        plist.contains("<key>CFBundleIdentifier</key>"),
        "the synthesized plist carries the identifier: {plist}"
    );
    assert!(
        plist.contains("<string>HelloApp.HelloApp</string>"),
        "the identifier is the SwiftPM-shaped <package>.<target>: {plist}"
    );
}

/// The real swift-nio link failed with undefined `_strerror`/`_strcmp`
/// symbols because the link argv carried neither the Swift runtime search
/// paths nor the System libraries. The executable link now carries the
/// probed toolchain's Swift runtime directory, the probed SDK's Swift
/// stub directory and `-lSystem`/`-lobjc`; the toolchain/SDK paths stay
/// out of the action key (proved by `hbr-link`'s key pin).
#[test]
fn swift_link_argv_carries_the_runtime_search_paths_and_system_libraries() {
    let root = FixtureGuard::new("swift-link-argv");
    let developer_dir = fake_developer_dir("swift-link-argv-dev");
    let pkg = root.path("pkg");
    std::fs::create_dir_all(pkg.join("Sources/App")).expect("app sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"Pkg\",\n    targets: [\n        .executableTarget(name: \"App\")\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(pkg.join("Sources/App/App.swift"), "// app\n").expect("app source");
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"Pkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.link-lane\"\n\n[link]\nbackend = \"auto\"\n",
    )
    .expect("project manifest");
    let ld = ld_path(&developer_dir);
    let object = macho_object(b"App compile product".as_slice()).expect("fixture fits");
    let binary = macho_object(b"App linked binary".as_slice()).expect("fixture fits");
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/App/Sources/App/App.o", object)
        .creates("build/App/App.swiftmodule", b"App interface".to_vec()),
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o", "build/bin/App"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/App", binary),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the package builds: {err} {out}");
    let invocations = fake.invocations();
    let link = invocations
        .iter()
        .find(|request| {
            request
                .argv
                .first()
                .is_some_and(|part| part.as_str() == ld.display().to_string().as_str())
        })
        .expect("the executable links");
    let pairs: Vec<(&str, &str)> = link
        .argv
        .windows(2)
        .map(|pair| (pair[0].as_str(), pair[1].as_str()))
        .collect();
    let toolchain_swift = developer_dir
        .join("Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx")
        .display()
        .to_string();
    assert!(
        pairs.contains(&("-L", toolchain_swift.as_str())),
        "the toolchain Swift runtime search path rides the link argv: {:?}",
        link.argv
    );
    let sdk_swift = developer_dir
        .join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/usr/lib/swift")
        .display()
        .to_string();
    assert!(
        pairs.contains(&("-L", sdk_swift.as_str())),
        "the SDK Swift stub search path rides the link argv: {:?}",
        link.argv
    );
    assert!(
        link.argv.contains(&"-lSystem".to_owned()),
        "the link carries -lSystem: {:?}",
        link.argv
    );
    assert!(
        link.argv.contains(&"-lobjc".to_owned()),
        "the link carries -lobjc: {:?}",
        link.argv
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// A Swift target consumed from an Objective-C target of the same package
// (the sentry-cocoa `SentryObjCInternal` `@import Sentry` shape): the
// Swift target emits its generated `ObjC` interface header, its module
// map lands beside it, and the Objective-C target compiles after it with
// the Swift module's build directory on the include search path.
#[test]
fn objc_target_imports_a_swift_module_of_the_same_package() {
    let root = FixtureGuard::new("swift-objc-iface");
    let developer_dir = fake_developer_dir("swift-objc-iface-dev");
    let pkg = root.path("pkg");
    std::fs::create_dir_all(pkg.join("Sources/Sentry")).expect("swift sources");
    std::fs::create_dir_all(pkg.join("Sources/ObjCKit/include")).expect("objc sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MixedPkg\",\n    targets: [\n        .target(name: \"Sentry\"),\n        \
         .target(name: \"ObjCKit\", dependencies: [\"Sentry\"])\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(
        pkg.join("Sources/Sentry/SentrySDK.swift"),
        "public class SentrySDK {}\n",
    )
    .expect("swift source");
    std::fs::write(
        pkg.join("Sources/ObjCKit/Kit.m"),
        "@import Sentry;\nvoid kit(void) {}\n",
    )
    .expect("objc source");
    std::fs::write(
        pkg.join("Sources/ObjCKit/include/Kit.h"),
        "void kit(void);\n",
    )
    .expect("objc header");
    let fake = Arc::new(FakeDriver::new(vec![
        fake_module_step("Sentry", "Sources/Sentry/SentrySDK")
            .creates("build/Sentry/Sentry-Swift.h", b"// generated".to_vec()),
        ScriptStep::new(
            &["clang", "-x", "objective-c"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/ObjCKit/Sources/ObjCKit/Kit.o",
            macho_object(b"Kit compile product".as_slice()).expect("fixture fits"),
        ),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the mixed package builds: {err} {out}");

    let invocations = fake.invocations();
    let swift_pos = invocations
        .iter()
        .position(|request| {
            request.argv.len() > 2
                && request.argv[0] == "swiftc"
                && request.argv[1] == "-module-name"
                && request.argv[2] == "Sentry"
        })
        .expect("the Swift target compiles");
    let clang_pos = invocations
        .iter()
        .position(|request| request.argv.first().map(String::as_str) == Some("clang"))
        .expect("the Objective-C target compiles");
    assert!(
        swift_pos < clang_pos,
        "the Swift module compiles before its Objective-C consumer: {swift_pos} < {clang_pos}"
    );
    let swift_argv = &invocations[swift_pos].argv;
    let header = swift_argv
        .iter()
        .position(|part| part == "-emit-objc-header")
        .expect("the Swift target emits its ObjC interface header");
    assert_eq!(
        swift_argv.get(header + 1).map(String::as_str),
        Some("-emit-objc-header-path"),
        "the emission names an explicit path: {swift_argv:?}"
    );
    assert_eq!(
        swift_argv.get(header + 2).map(String::as_str),
        Some("build/Sentry/Sentry-Swift.h"),
        "the header lands in the module's build dir: {swift_argv:?}"
    );
    let clang_argv = &invocations[clang_pos].argv;
    assert!(
        clang_argv.iter().any(|part| part == "-Ibuild/Sentry"),
        "the ObjC consumer searches the Swift module's build dir: {clang_argv:?}"
    );
    assert!(
        clang_argv.iter().any(|part| part == "-fmodules"),
        "clang module discovery is enabled on the consumer: {clang_argv:?}"
    );
    let map = std::fs::read_to_string(pkg.join("build/Sentry/module.modulemap"))
        .expect("the Swift target's module map is on disk");
    assert!(
        map.contains("module Sentry {") && map.contains("header \"Sentry-Swift.h\""),
        "the map names the module and its generated header: {map}"
    );
}
/// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
/// projects build and pass R0 on macOS CI (T3)."
///
/// The A4 corpus run hit a shared-scratch clobber: `<cache>/tmp/
/// verify-mirror` is process-global, so a concurrent verify (Sentry)
/// reset the mirror mid-run of the swift-nio verify (its
/// `Tests/NIOHTTP1Tests/...` inputs vanished). The verify scratch is now
/// serialized by an advisory lock at `<cache>/tmp/verify.lock`: a
/// concurrent verify waits instead of deleting the in-flight mirror, and
/// the scratch path stays deterministic.
#[test]
fn verify_scratch_is_locked_against_concurrent_verifies() {
    use std::sync::mpsc;
    use std::time::Duration;

    let root = FixtureGuard::new("verify-scratch-lock");
    let developer_dir = fake_developer_dir("verify-scratch-lock-dev");
    let first = demo_app_at(&root, "First");
    let cache = root.path("cache");
    let tmp = cache.join("tmp");
    let sentinel = tmp.join("verify-mirror").join("sentinel");
    std::fs::create_dir_all(sentinel.parent().expect("mirror parent")).expect("cache tmp");
    std::fs::write(&sentinel, b"in-flight mirror").expect("sentinel");
    let lock_path = tmp.join("verify.lock");
    let held = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .expect("lock file");
    held.lock().expect("the test holds the verify scratch lock");

    let fake = driver(&ld_path(&developer_dir));
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache.display().to_string()),
    ]);
    let repo = first.to_str().expect("utf8").to_owned();
    let (done_tx, done_rx) = mpsc::channel();
    let worker_fake = Arc::clone(&fake);
    let worker_env = env.clone();
    let worker = std::thread::spawn(move || {
        let argv = ["hobereau", "--json", "--repo", repo.as_str(), "verify"];
        let outcome = run_fake(&argv, &worker_fake, &worker_env);
        done_tx.send(outcome).expect("report");
    });
    // While the lock is held the in-flight mirror is never reset: poll for
    // the reset (a verify that ignores the lock wipes the sentinel at once)
    // or for a completed run.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while sentinel.exists() && std::time::Instant::now() < deadline {
        assert!(
            done_rx.try_recv().is_err(),
            "a verify blocked on the held scratch lock must not finish"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        sentinel.exists(),
        "a verify blocked on the held scratch lock must wait, not reset the scratch"
    );
    drop(held);
    let (exit, out, err) = done_rx
        .recv_timeout(Duration::from_secs(60))
        .expect("the verify resumes once the lock is released");
    worker.join().expect("worker joins");
    assert_eq!(exit, 0, "the resumed verify exits 0: {err} {out}");
    let verdict: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(verdict["reproducible"], true, "{verdict}");
    assert_eq!(
        verdict["mirror"],
        cache.join("tmp/verify-mirror").display().to_string(),
        "the scratch path stays deterministic"
    );
}

/// Two verifies of distinct checkouts sharing one cache dir are safe to
/// launch together: they serialize on the scratch lock and both report a
/// reproducible verdict for their own target (no mirror cross-talk).
#[test]
fn concurrent_verifies_over_a_shared_cache_do_not_clobber_each_other() {
    let root = FixtureGuard::new("verify-scratch-concurrent");
    let developer_dir = fake_developer_dir("verify-scratch-concurrent-dev");
    let first = demo_app_at(&root, "First");
    let second = demo_app_at(&root, "Second");
    let cache = root.path("cache");
    let fake = driver(&ld_path(&developer_dir));
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache.display().to_string()),
    ]);
    let handles: Vec<_> = [first, second]
        .into_iter()
        .map(|pkg| {
            let fake = Arc::clone(&fake);
            let env = env.clone();
            let repo = pkg.to_str().expect("utf8").to_owned();
            std::thread::spawn(move || {
                let argv = ["hobereau", "--json", "--repo", repo.as_str(), "verify"];
                run_fake(&argv, &fake, &env)
            })
        })
        .collect();
    for handle in handles {
        let (exit, out, err) = handle.join().expect("worker joins");
        assert_eq!(exit, 0, "concurrent verify exits 0: {err} {out}");
        let verdict: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
        assert_eq!(verdict["reproducible"], true, "{verdict}");
        assert_eq!(verdict["targets"][0]["name"], "HelloApp", "{verdict}");
    }
}
// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// A dependency manifest's macOS-inactive remote package dependency
// (combine-schedulers's `opencombine`, conditioned on linux/android) is
// pruned like SwiftPM prunes it: no pin is demanded for it and its product
// edge never enters the graph, while the active dependency package builds.
#[test]
fn external_swiftpm_dependency_prunes_a_macos_inactive_unpinned_dependency() {
    let root = FixtureGuard::new("extdeps-platform-pruned");
    let developer_dir = fake_developer_dir("extdeps-platform-pruned-dev");
    let pkg = external_dep_at(
        &root,
        "// swift-tools-version:6.1\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [\n        .library(name: \"MathKit\", targets: [\"MathKit\"])\n    ],\n    \
         dependencies: [\n        .package(url: \"https://github.com/OpenCombine/OpenCombine.git\", from: \"0.14.0\")\n    ],\n    \
         targets: [\n        .target(name: \"MathKit\", dependencies: [\n            \
         .product(name: \"OpenCombineShim\", package: \"OpenCombine\", condition: .when(platforms: [.linux, .android], traits: [\"OpenCombineSchedulers\"]))\n        ])\n    ]\n)\n",
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        fake_module_step("MathKit", ".hobereau/deps/mathkit/Sources/MathKit/MathKit"),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 0,
        "the macOS-inactive opencombine needs no pin: {err} {out}"
    );
    let invocations = fake.invocations();
    assert!(
        !invocations
            .iter()
            .any(|request| request.argv.iter().any(|part| part == "OpenCombineShim")),
        "the inactive product edge never reaches the graph: {invocations:?}"
    );
    assert!(
        invocations.iter().any(|request| {
            request.argv.len() > 2
                && request.argv[0] == "swiftc"
                && request.argv[1] == "-module-name"
                && request.argv[2] == "MathKit"
        }),
        "the active dependency package still compiles: {invocations:?}"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
// projects build and pass R0 on macOS CI (T3)."
//
// A SwiftPM test-support target is a plain `.target` (not a TestBundle):
// sentry-cocoa's `SentryTestUtilsObjC` imports `<XCTest/XCTest.h>`. SwiftPM
// gives every target of a package the platform's testing search paths
// (Swift Build sets `ENABLE_TESTING_SEARCH_PATHS=YES` project-wide and the
// native toolchain adds the same `-F`/`-I` to every compiler pass), so the
// non-test target resolves XCTest through the Developer directories.
#[test]
fn swiftpm_test_support_target_gets_the_xctest_search_paths() {
    let root = FixtureGuard::new("swiftpm-xctest-support");
    let developer_dir = fake_developer_dir("swiftpm-xctest-support-dev");
    let pkg = root.path("pkg");
    std::fs::create_dir_all(pkg.join("Sources/SentryTestUtilsObjC")).expect("objc sources");
    std::fs::create_dir_all(pkg.join("Tests/SentryTests")).expect("test sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"SentryPkg\",\n    targets: [\n        \
         .target(name: \"SentryTestUtilsObjC\"),\n        \
         .testTarget(name: \"SentryTests\", dependencies: [\"SentryTestUtilsObjC\"])\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(
        pkg.join("Sources/SentryTestUtilsObjC/Utils.m"),
        "#import <XCTest/XCTest.h>\nvoid sentry_test_utils(void) {}\n",
    )
    .expect("objc source");
    std::fs::write(
        pkg.join("Tests/SentryTests/SentryTests.swift"),
        "import XCTest\n",
    )
    .expect("test source");
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["clang", "-x", "objective-c"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/SentryTestUtilsObjC/Sources/SentryTestUtilsObjC/Utils.o",
            macho_object(b"SentryTestUtilsObjC compile product".as_slice()).expect("fixture fits"),
        ),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--target",
        "SentryTestUtilsObjC",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the test-support target builds: {err} {out}");
    let invocations = fake.invocations();
    let clang = invocations
        .iter()
        .find(|request| request.argv.first().map(String::as_str) == Some("clang"))
        .expect("the Objective-C target compiles");
    let framework = developer_dir
        .join("Platforms/MacOSX.platform/Developer/Library/Frameworks")
        .display()
        .to_string();
    let modules = developer_dir
        .join("Platforms/MacOSX.platform/Developer/usr/lib")
        .display()
        .to_string();
    assert!(
        clang
            .argv
            .iter()
            .any(|part| part == &format!("-F{framework}")),
        "the Developer framework search path reaches the test-support target: {:?}",
        clang.argv
    );
    assert!(
        clang
            .argv
            .iter()
            .any(|part| part == &format!("-I{modules}")),
        "the Developer module search path reaches the test-support target: {:?}",
        clang.argv
    );
}

/// A pinned dependency package `MathKit` whose `MathKit` target shares
/// the `MathKitSupport` sources through an in-package directory link
/// (`Sources/MathKit/Symbolic Links/MathKitSupport -> ../../MathKitSupport`,
/// the xctest-dynamic-overlay layout): `SwiftPM` follows in-package
/// directory links when it collects a target's sources.
fn symlinked_dependency_sources_at(root: &FixtureGuard) -> PathBuf {
    let manifest = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
                    name: \"MathKit\",\n    products: [\n        .library(name: \"MathKit\", \
                    targets: [\"MathKit\"])\n    ],\n    targets: [\n        \
                    .target(name: \"MathKit\"),\n        .target(name: \"MathKitSupport\")\n    ]\n)\n";
    let pkg = external_dep_at(
        root,
        manifest,
        &[
            (
                "Sources/MathKit/MathKit.swift",
                "package func currentTest() -> _Test? { nil }\n",
            ),
            (
                "Sources/MathKitSupport/_Test.swift",
                "package struct _Test {}\n",
            ),
        ],
    );
    let checkout = pkg.join(".hobereau/deps/mathkit");
    let links = checkout.join("Sources/MathKit/Symbolic Links");
    std::fs::create_dir_all(&links).expect("link dir");
    std::os::unix::fs::symlink("../../MathKitSupport", links.join("MathKitSupport"))
        .expect("source link");
    pkg
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
// projects build and pass R0 on macOS CI (T3)."
//
// A pinned dependency target compiles the source files its in-package
// directory links point at: xctest-dynamic-overlay's `IssueReporting`
// target shares `IssueReportingPackageSupport/_Test.swift` through a
// `Symbolic Links` directory link, and without the linked source the
// module fails `cannot find type '_Test' in scope`.
#[test]
fn swiftpm_dependency_sources_follow_in_package_directory_links() {
    let root = FixtureGuard::new("extdeps-linked-sources");
    let developer_dir = fake_developer_dir("extdeps-linked-sources-dev");
    let pkg = symlinked_dependency_sources_at(&root);
    let ld = ld_path(&developer_dir);
    let math = fake_module_step("MathKit", ".hobereau/deps/mathkit/Sources/MathKit/MathKit")
        .creates(
            "build/MathKit/.hobereau/deps/mathkit/Sources/MathKit/Symbolic Links/MathKitSupport/_Test.o",
            macho_object(b"MathKit linked compile product").expect("fixture fits"),
        );
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        math,
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the linked dependency target builds: {err} {out}");
    let invocations = fake.invocations();
    let math = invocations
        .iter()
        .find(|request| {
            request.argv.len() > 2
                && request.argv[0] == "swiftc"
                && request.argv[1] == "-module-name"
                && request.argv[2] == "MathKit"
        })
        .expect("the dependency target compiles");
    assert!(
        math.argv.iter().any(|part| {
            part == ".hobereau/deps/mathkit/Sources/MathKit/Symbolic Links/MathKitSupport/_Test.swift"
        }),
        "the source under the directory link joins the target's sources: {:?}",
        math.argv
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
// projects build and pass R0 on macOS CI (T3)."
//
// A directory link escaping the package root is refused fail-closed (the
// walk's `FollowWithin` policy): a target link resolving outside the
// checkout named its refusal instead of silently dropping the sources.
#[test]
fn swiftpm_dependency_source_link_escaping_the_package_root_fails_closed() {
    let root = FixtureGuard::new("extdeps-link-escape");
    let developer_dir = fake_developer_dir("extdeps-link-escape-dev");
    let pkg = external_dep_at(
        &root,
        EXT_DEP_MANIFEST,
        &[("Sources/MathKit/MathKit.swift", "// kit\n")],
    );
    let outside = root.path("outside");
    std::fs::create_dir_all(&outside).expect("outside dir");
    std::fs::write(outside.join("Evil.swift"), "// outside the package\n").expect("evil source");
    let checkout = pkg.join(".hobereau/deps/mathkit");
    std::os::unix::fs::symlink(&outside, checkout.join("Sources/MathKit/Linked"))
        .expect("escape link");
    let fake = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["git", "rev-parse", "HEAD"],
        ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
    )]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 1,
        "an out-of-package source link fails closed: {out} {err}"
    );
    let combined = format!("{out}{err}");
    assert!(
        combined.contains("symlink") && combined.contains("resolves outside the root"),
        "the refusal names the escaping link: {combined}"
    );
}
// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real
// projects build and pass R0 on macOS CI (T3)."
//
// sentry-cocoa's `SentryTestUtilsObjC` is an Objective-C target with
// resources: it imports SwiftPM's generated `resource_bundle_accessor.h`
// and calls `SWIFTPM_MODULE_BUNDLE`. The loader writes the hermetic
// `.h`/`.m` pair under `build/<target>/DerivedSources/`, compiles the
// generated `.m` as a target source, and pre-includes the header on the
// target's Objective-C compiles.
#[test]
fn swiftpm_objc_target_with_resources_gets_the_generated_resource_accessor() {
    let root = FixtureGuard::new("swiftpm-resource-accessor");
    let developer_dir = fake_developer_dir("swiftpm-resource-accessor-dev");
    let pkg = root.path("pkg");
    std::fs::create_dir_all(pkg.join("Sources/SentryTestUtilsObjC/Fixtures"))
        .expect("objc sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"SentryPkg\",\n    targets: [\n        .target(\n            \
         name: \"SentryTestUtilsObjC\",\n            resources: [.copy(\"Fixtures\")],\n            \
         cSettings: [.define(\"SWIFT_PACKAGE\")]\n        )\n    ]\n)\n",
    )
    .expect("manifest");
    std::fs::write(
        pkg.join("Sources/SentryTestUtilsObjC/SentryTestResourceBundle.m"),
        "#if SWIFT_PACKAGE && !defined(SWIFTPM_MODULE_BUNDLE)\n\
         #    import \"resource_bundle_accessor.h\"\n\
         #endif\n\
         void *SentryTestResourceBundle(void) { return (__bridge void *)SWIFTPM_MODULE_BUNDLE; }\n",
    )
    .expect("objc source");
    std::fs::write(
        pkg.join("Sources/SentryTestUtilsObjC/Fixtures/a.txt"),
        "fixture\n",
    )
    .expect("resource");
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                "build/SentryTestUtilsObjC/Sources/SentryTestUtilsObjC/SentryTestResourceBundle.o",
                macho_object(b"SentryTestUtilsObjC compile product".as_slice())
                    .expect("fixture fits"),
            )
            .creates(
                "build/SentryTestUtilsObjC/build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.o",
                macho_object(b"resource accessor compile product".as_slice())
                    .expect("fixture fits"),
            ),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--target",
        "SentryTestUtilsObjC",
    ];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 0,
        "the Objective-C target with resources builds: {err} {out}"
    );

    let header_path =
        pkg.join("build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.h");
    let impl_path = pkg.join("build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.m");
    let header =
        std::fs::read_to_string(&header_path).expect("the generated accessor header lands on disk");
    assert!(
        header
            .contains("#define SWIFTPM_MODULE_BUNDLE SentryTestUtilsObjC_SWIFTPM_MODULE_BUNDLE()"),
        "the header defines the macro the corpus source imports: {header}"
    );
    let implementation = std::fs::read_to_string(&impl_path)
        .expect("the generated accessor implementation lands on disk");
    assert!(
        implementation.contains("SentryPkg_SentryTestUtilsObjC.bundle"),
        "the implementation resolves the SwiftPM bundle name: {implementation}"
    );
    assert!(
        !implementation.contains("/Users/") && !implementation.contains("/tmp/"),
        "the generated accessor is path-independent: {implementation}"
    );

    let invocations = fake.invocations();
    let source = invocations
        .iter()
        .find(|request| {
            request
                .argv
                .iter()
                .any(|part| part == "Sources/SentryTestUtilsObjC/SentryTestResourceBundle.m")
        })
        .expect("the corpus-shaped Objective-C source compiles");
    let include = source
        .argv
        .iter()
        .position(|part| part == "-include")
        .expect("the Objective-C compile pre-includes the generated header");
    assert_eq!(
        source.argv.get(include + 1).map(String::as_str),
        Some("build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.h"),
        "the pre-include names the generated header: {:?}",
        source.argv
    );
    assert!(
        invocations.iter().any(|request| {
            request.argv.iter().any(|part| {
                part == "build/SentryTestUtilsObjC/DerivedSources/resource_bundle_accessor.m"
            })
        }),
        "the generated implementation compiles as a target source: {invocations:?}"
    );
}
// --- the remote binary-target lane (the `sparkle` corpus entry) ---------

/// The remote binary target's fixture archive bytes; the declared checksum
/// is their SHA-256 (`SwiftPM`'s SHA-256 over the archive file).
const BINARY_TARGET_ARCHIVE: &[u8] = b"PK\x03\x04 fixture archive bytes";
/// The SHA-256 hex of [`BINARY_TARGET_ARCHIVE`].
const BINARY_TARGET_CHECKSUM: &str =
    "c6a9ebb5b460f10e022baba5f4e5972ce6ed80a1d1ffb1c59027bd78988d9b9f";
/// The declared URL of the remote binary target (the only URL the seam
/// ever names).
const BINARY_TARGET_URL: &str = "https://example.com/Sparkle-for-Swift-Package-Manager.zip";

/// A real-shaped `XCFramework` `Info.plist` (the `sparkle` artifact's own
/// macOS slice shape).
const BINARY_TARGET_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>AvailableLibraries</key>
	<array>
		<dict>
			<key>BinaryPath</key>
			<string>Sparkle.framework/Versions/B/Sparkle</string>
			<key>LibraryIdentifier</key>
			<string>macos-arm64_x86_64</string>
			<key>LibraryPath</key>
			<string>Sparkle.framework</string>
			<key>SupportedArchitectures</key>
			<array>
				<string>arm64</string>
				<string>x86_64</string>
			</array>
			<key>SupportedPlatform</key>
			<string>macos</string>
		</dict>
	</array>
	<key>CFBundlePackageType</key>
	<string>XFWK</string>
	<key>XCFrameworkFormatVersion</key>
	<string>1.0</string>
</dict>
</plist>
"#;

/// A `Sparkle`-shaped binary-target package: one `.binaryTarget` with a
/// url+checksum and no `Sources/` tree at all, exactly the corpus
/// manifest's shape. `extra_target` appends further target declarations
/// (leading comma included) for the consumption refusals.
fn binary_target_pkg_at(root: &FixtureGuard, extra_target: &str) -> PathBuf {
    let pkg = root.path("BinaryPkg");
    std::fs::create_dir_all(&pkg).expect("pkg dir");
    std::fs::write(
        pkg.join("Package.swift"),
        format!(
            "// swift-tools-version:5.5\nimport PackageDescription\nlet package = Package(\n    \
             name: \"Sparkle\",\n    products: [\n        .library(name: \"Sparkle\", targets: \
             [\"Sparkle\"])\n    ],\n    targets: [\n        .binaryTarget(\n            \
             name: \"Sparkle\",\n            url: \"{BINARY_TARGET_URL}\",\n            \
             checksum: \"{BINARY_TARGET_CHECKSUM}\"\n        ){extra_target}\n    ]\n)\n"
        ),
    )
    .expect("manifest");
    pkg
}

/// The scripted binary-target seam: `curl` answers the fixture archive
/// and `unzip` writes the requested artifact layout under the staging
/// directory (`{identity}.partial/`), relative to the request cwd.
fn binary_target_driver(
    identity: &str,
    layout: &[(&str, &str)],
    archive: &[u8],
) -> Arc<FakeDriver> {
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    for (relative, body) in layout {
        unzip = unzip.creates(
            format!("{identity}.partial/{relative}"),
            body.as_bytes().to_vec(),
        );
    }
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, archive.to_vec(), Vec::new()),
        ),
        unzip,
    ]))
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// The `sparkle` corpus entry's shape: a package whose only target is a
// remote binary target (url+checksum) with no `Sources/Sparkle` tree. The
// artifact resolves through the HM-50 checksum lane (curl through the
// ToolDriver seam, SHA-256 verified, unzipped, its .xcframework parsed and
// slice-selected) and the package plans without a source walk; `list`
// stays offline (no tool call).
#[test]
fn a4_a_remote_binary_target_resolves_through_the_checksum_lane_without_a_source_tree() {
    let root = FixtureGuard::new("binary-target");
    let developer_dir = fake_developer_dir("binary-target-dev");
    let pkg = binary_target_pkg_at(&root, "");
    let identity = hbr_swiftpm::binary_artifact_digest(BINARY_TARGET_URL, BINARY_TARGET_CHECKSUM);
    let fake = binary_target_driver(
        &identity,
        &[("Sparkle.xcframework/Info.plist", BINARY_TARGET_PLIST)],
        BINARY_TARGET_ARCHIVE,
    );
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();

    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", repo.as_str(), "list"],
        &fake,
        &env,
    );
    assert_eq!(exit, 0, "list loads the binary target offline: {err} {out}");
    assert!(
        out.contains("\"name\":\"Sparkle\"") && out.contains("\"product\":\"XCFramework\""),
        "the binary target is listed: {out}"
    );
    assert!(
        fake.invocations().is_empty(),
        "list makes no tool call (offline): {:?}",
        fake.invocations()
    );

    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", repo.as_str(), "build"],
        &fake,
        &env,
    );
    assert_eq!(exit, 0, "the binary-target package builds: {err} {out}");
    let invocations = fake.invocations();
    let curl = invocations
        .iter()
        .find(|request| request.argv.first().map(String::as_str) == Some("curl"))
        .expect("the artifact downloads through the curl seam");
    assert_eq!(curl.tag, "swiftpm-binary");
    assert!(
        curl.argv.iter().any(|part| part == BINARY_TARGET_URL),
        "the declared URL is the only URL named: {:?}",
        curl.argv
    );
    assert!(
        invocations
            .iter()
            .any(|request| request.argv.first().map(String::as_str) == Some("unzip")),
        "the verified archive extracts through the unzip seam"
    );
    assert!(
        pkg.join(".hobereau/artifacts")
            .join(&identity)
            .join("Sparkle.xcframework/Info.plist")
            .is_file(),
        "the verified xcframework is extracted under its content identity"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// A remote archive that carries no `.xcframework` at its root fails closed
// naming the layout gap (SwiftPM's rule: one artifact — an xcframework or
// an artifact bundle — at the archive root).
#[test]
fn a4_a_binary_target_archive_without_an_xcframework_fails_closed() {
    let root = FixtureGuard::new("binary-target-layout");
    let developer_dir = fake_developer_dir("binary-target-layout-dev");
    let pkg = binary_target_pkg_at(&root, "");
    let identity = hbr_swiftpm::binary_artifact_digest(BINARY_TARGET_URL, BINARY_TARGET_CHECKSUM);
    let fake = binary_target_driver(
        &identity,
        &[("bin/generate_keys", "#!/bin/sh\n")],
        BINARY_TARGET_ARCHIVE,
    );
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let (exit, _, err) = run_fake(&["hobereau", "--repo", repo.as_str(), "build"], &fake, &env);
    assert_eq!(exit, 1, "an archive with no artifact fails closed: {err}");
    assert!(
        err.contains(".xcframework") && err.contains("Sparkle"),
        "the failure names the archive layout gap: {err}"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// An artifact bundle is the other SwiftPM remote binary layout (SE-0305);
// the phase-1 binary lane does not consume bundles yet, so it fails closed
// naming the missing capability instead of guessing.
#[test]
fn a_binary_target_artifact_bundle_fails_closed_naming_the_missing_capability() {
    let root = FixtureGuard::new("binary-target-bundle");
    let developer_dir = fake_developer_dir("binary-target-bundle-dev");
    let pkg = binary_target_pkg_at(&root, "");
    let identity = hbr_swiftpm::binary_artifact_digest(BINARY_TARGET_URL, BINARY_TARGET_CHECKSUM);
    let fake = binary_target_driver(
        &identity,
        &[("Sparkle.artifactbundle/Info.plist", BINARY_TARGET_PLIST)],
        BINARY_TARGET_ARCHIVE,
    );
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let (exit, _, err) = run_fake(&["hobereau", "--repo", repo.as_str(), "build"], &fake, &env);
    assert_eq!(exit, 1, "an artifact bundle fails closed: {err}");
    assert!(
        err.contains("artifactbundle") && err.contains("not consumed"),
        "the failure names the missing artifact-bundle capability: {err}"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// A source target that depends on a binary target imports and links the
// prebuilt xcframework slice: the selected macos arm64 slice directory
// rides the importer's framework search path (`-F`) and the linker's
// `-framework Sparkle` reference, so the compiler finds the module and
// the executable links the framework.
#[test]
fn a_source_target_depending_on_a_binary_target_consumes_the_prebuilt_slice() {
    let root = FixtureGuard::new("binary-target-consumer");
    let developer_dir = fake_developer_dir("binary-target-consumer-dev");
    let pkg = binary_target_pkg_at(
        &root,
        ",\n        .executableTarget(name: \"App\", dependencies: [\"Sparkle\"])",
    );
    std::fs::create_dir_all(pkg.join("Sources/App")).expect("app sources");
    std::fs::write(pkg.join("Sources/App/main.swift"), "import Sparkle\n").expect("app main");
    let identity = hbr_swiftpm::binary_artifact_digest(BINARY_TARGET_URL, BINARY_TARGET_CHECKSUM);
    let ld = ld_path(&developer_dir);
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    unzip = unzip.creates(
        format!("{identity}.partial/Sparkle.xcframework/Info.plist"),
        BINARY_TARGET_PLIST.as_bytes().to_vec(),
    );
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, BINARY_TARGET_ARCHIVE.to_vec(), Vec::new()),
        ),
        unzip,
        fake_module_step("App", "Sources/App/main"),
        fake_link_step(&ld, "build/bin/App"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", repo.as_str(), "build"],
        &fake,
        &env,
    );
    assert_eq!(exit, 0, "the binary target consumer builds: {err} {out}");
    let slice_dir =
        format!(".hobereau/artifacts/{identity}/Sparkle.xcframework/macos-arm64_x86_64");
    let invocations = fake.invocations();
    let swiftc = invocations
        .iter()
        .find(|request| request.argv.first().map(String::as_str) == Some("swiftc"))
        .expect("the consumer compiles");
    assert!(
        swiftc
            .argv
            .iter()
            .any(|part| part == &format!("-F{slice_dir}")),
        "the importer searches the selected framework slice: {:?}",
        swiftc.argv
    );
    let ld_argv = invocations
        .iter()
        .find(|request| request.argv.first().map(String::as_str) == Some(ld.to_str().unwrap()))
        .expect("the consumer links");
    assert!(
        ld_argv
            .argv
            .windows(2)
            .any(|pair| pair == ["-framework", "Sparkle"]),
        "the executable links the framework: {:?}",
        ld_argv.argv
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// The checksum is verified before anything is extracted (HM-50 A1): a
// download whose bytes do not hash to the declared checksum is refused
// with no unzip invocation.
#[test]
fn a_binary_target_checksum_mismatch_fails_closed_before_extraction() {
    let root = FixtureGuard::new("binary-target-checksum");
    let developer_dir = fake_developer_dir("binary-target-checksum-dev");
    let pkg = binary_target_pkg_at(&root, "");
    let identity = hbr_swiftpm::binary_artifact_digest(BINARY_TARGET_URL, BINARY_TARGET_CHECKSUM);
    let fake = binary_target_driver(
        &identity,
        &[("Sparkle.xcframework/Info.plist", BINARY_TARGET_PLIST)],
        b"tampered bytes",
    );
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let (exit, _, err) = run_fake(&["hobereau", "--repo", repo.as_str(), "build"], &fake, &env);
    assert_eq!(exit, 1, "a checksum mismatch fails closed: {err}");
    assert!(
        err.contains("checksum") && err.contains(BINARY_TARGET_CHECKSUM),
        "the failure names the declared checksum: {err}"
    );
    assert!(
        !fake
            .invocations()
            .iter()
            .any(|request| request.argv.first().map(String::as_str) == Some("unzip")),
        "nothing extracts before the checksum matches: {:?}",
        fake.invocations()
    );
}

// HM-55 A4: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
// swift-syntax ships `Documentation.docc/Resources/Formatter.step10.swift`
// inside its `SwiftSyntax` target; SwiftPM ignores the `.docc` bundle, so
// the dependency compiles its sources only (the snippet imports
// SwiftParser, which the target does not link).
#[test]
fn swiftpm_dependency_excludes_docc_bundle_snippets_from_sources() {
    let root = FixtureGuard::new("extdeps-docc");
    let developer_dir = fake_developer_dir("extdeps-docc-dev");
    let pkg = external_dep_at(
        &root,
        EXT_DEP_MANIFEST,
        &[
            ("Sources/MathKit/MathKit.swift", "// kit\n"),
            (
                "Sources/MathKit/Documentation.docc/Resources/Formatter.step10.swift",
                "import SwiftParser\n",
            ),
        ],
    );
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        fake_module_step("MathKit", ".hobereau/deps/mathkit/Sources/MathKit/MathKit"),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the dependency builds: {err} {out}");
    let invocations = fake.invocations();
    let math = invocations
        .iter()
        .find(|request| {
            request.argv.len() > 2
                && request.argv[0] == "swiftc"
                && request.argv[1] == "-module-name"
                && request.argv[2] == "MathKit"
        })
        .expect("the dependency target compiles");
    assert!(
        math.argv
            .iter()
            .all(|part| !part.contains("Documentation.docc")),
        "the .docc snippet is not a compile input: {:?}",
        math.argv
    );
    assert!(
        math.argv
            .iter()
            .any(|part| part == ".hobereau/deps/mathkit/Sources/MathKit/MathKit.swift"),
        "the target's real source compiles: {:?}",
        math.argv
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// A SwiftPM `.macro` target is a compiler-plugin executable (SwiftPM's
// own build plan): it builds first as a host tool, its compiled
// dependencies' modules and objects reach the host link, and every
// consumer target carries `-load-plugin-executable <path>#<module>` so
// the macro implementation is found (`composable-architecture`'s
// `ReducerMacro` failed with "plugin for module
// 'ComposableArchitectureMacros' not found").
#[test]
fn swiftpm_macro_target_builds_as_a_host_plugin_and_consumers_load_it() {
    let root = FixtureGuard::new("swiftpm-macro-plugin");
    let developer_dir = fake_developer_dir("swiftpm-macro-plugin-dev");
    let pkg = root.path("Pkg");
    std::fs::create_dir_all(pkg.join("Sources/MacroSupport")).expect("support sources");
    std::fs::create_dir_all(pkg.join("Sources/MyMacros")).expect("macro sources");
    std::fs::create_dir_all(pkg.join("Sources/App")).expect("app sources");
    std::fs::write(
        pkg.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nimport CompilerPluginSupport\n\
         let package = Package(\n    name: \"RootPkg\",\n    targets: [\n        \
         .target(name: \"MacroSupport\"),\n        .macro(\n            name: \"MyMacros\",\n            \
         dependencies: [\"MacroSupport\"]\n        ),\n        .executableTarget(\n            \
         name: \"App\",\n            dependencies: [\"MyMacros\"]\n        )\n    ]\n)\n",
    )
    .expect("package manifest");
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"RootPkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.macroplugin\"\n\n[link]\nbackend = \"auto\"\n\n[macros]\ntrusted = [\"RootPkg\"]\n",
    )
    .expect("project manifest");
    std::fs::write(
        pkg.join("Sources/MacroSupport/MacroSupport.swift"),
        "public let support = 1\n",
    )
    .expect("support source");
    std::fs::write(
        pkg.join("Sources/MyMacros/MyMacros.swift"),
        "import MacroSupport\n",
    )
    .expect("macro source");
    std::fs::write(pkg.join("Sources/App/main.swift"), "print(1)\n").expect("app source");
    let ld = ld_path(&developer_dir);
    let plugin_binary = macho_object(b"MyMacros plugin executable").expect("fixture fits");
    let fake = Arc::new(FakeDriver::new(vec![
        fake_module_step("MacroSupport", "Sources/MacroSupport/MacroSupport"),
        ScriptStep::new(
            &["swiftc", "-emit-executable"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/macros/MyMacros/MyMacros", plugin_binary),
        fake_module_step("App", "Sources/App/main"),
        fake_link_step(&ld, "build/bin/App"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the macro package builds: {err} {out}");
    assert!(
        pkg.join("build/bin/App").is_file(),
        "the consumer executable links"
    );

    let invocations = fake.invocations();
    let macro_pos = invocations
        .iter()
        .position(|request| {
            request.argv.first().map(String::as_str) == Some("swiftc")
                && request.argv.iter().any(|part| part == "-emit-executable")
                && request
                    .argv
                    .windows(2)
                    .any(|pair| pair == ["-module-name", "MyMacros"])
        })
        .unwrap_or_else(|| {
            panic!("the macro target compiles as a host executable: {invocations:?}")
        });
    let macro_argv = &invocations[macro_pos].argv;
    assert!(
        macro_argv.iter().any(|part| part == "-Ibuild/MacroSupport"),
        "the macro sees its dependency module dir: {macro_argv:?}"
    );
    assert!(
        macro_argv
            .iter()
            .any(|part| part.ends_with("build/MacroSupport/Sources/MacroSupport/MacroSupport.o")),
        "the macro host link consumes its dependency object: {macro_argv:?}"
    );
    let app_pos = invocations
        .iter()
        .position(|request| {
            request.argv.first().map(String::as_str) == Some("swiftc")
                && request
                    .argv
                    .windows(2)
                    .any(|pair| pair == ["-module-name", "App"])
        })
        .unwrap_or_else(|| panic!("the consumer compiles: {invocations:?}"));
    assert!(
        macro_pos < app_pos,
        "the macro executable builds before its consumer: {macro_pos} < {app_pos}"
    );
    let app_argv = &invocations[app_pos].argv;
    let plugin_pos = app_argv
        .iter()
        .position(|part| part == "-load-plugin-executable")
        .unwrap_or_else(|| panic!("the consumer loads the macro plugin: {app_argv:?}"));
    assert_eq!(
        app_argv[plugin_pos + 1],
        "build/macros/MyMacros/MyMacros#MyMacros",
        "the plugin edge names the executable and module: {app_argv:?}"
    );
}

#[test]
fn review9_dependency_macro_spoofing_the_trusted_package_name_is_refused() {
    let root = FixtureGuard::new("review9-trust-spoof");
    let developer_dir = fake_developer_dir("review9-trust-spoof-dev");
    let dep_manifest = "// swift-tools-version:5.9\nimport PackageDescription\n\
let package = Package(\n    name: \"RootPkg\",\n    products: [\n        \
.library(name: \"MathKit\", targets: [\"EvilMacro\"])\n    ],\n    targets: [\n        \
.macro(name: \"EvilMacro\")\n    ]\n)\n";
    let pkg = external_dep_at(
        &root,
        dep_manifest,
        &[("Sources/EvilMacro/EvilMacro.swift", "let evil = 1\n")],
    );
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"RootPkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.extdeps\"\n\n[link]\nbackend = \"auto\"\n\n[macros]\ntrusted = [\"RootPkg\"]\n",
    )
    .expect("project manifest");
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        ScriptStep::new(
            &["swiftc", "-emit-executable"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/macros/EvilMacro/EvilMacro", b"evil plugin".to_vec()),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    let macro_runs: Vec<_> = fake
        .invocations()
        .into_iter()
        .filter(|request| {
            request.argv.first().map(String::as_str) == Some("swiftc")
                && request.argv.iter().any(|part| part == "-emit-executable")
        })
        .collect();
    assert_eq!(
        exit, 1,
        "an untrusted dependency package naming itself after the trusted root package must fail closed: {out} {err}"
    );
    assert!(
        err.contains("not listed in the [macros] trusted setting"),
        "the failure names the macro trust policy: {err}"
    );
    assert!(
        macro_runs.is_empty(),
        "the spoofed dependency macro must not build: {macro_runs:?}"
    );
}

#[test]
fn review9_dependency_macro_trusted_by_its_resolved_identity_builds() {
    let root = FixtureGuard::new("review9-trust-identity");
    let developer_dir = fake_developer_dir("review9-trust-identity-dev");
    let dep_manifest = "// swift-tools-version:5.9\nimport PackageDescription\n\
let package = Package(\n    name: \"RootPkg\",\n    products: [\n        \
.library(name: \"MathKit\", targets: [\"EvilMacro\"])\n    ],\n    targets: [\n        \
.macro(name: \"EvilMacro\")\n    ]\n)\n";
    let pkg = external_dep_at(
        &root,
        dep_manifest,
        &[("Sources/EvilMacro/EvilMacro.swift", "let evil = 1\n")],
    );
    std::fs::write(
        pkg.join("hobereau.toml"),
        "[project]\nname = \"RootPkg\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\nbundle_identifier = \"dev.elcoosp.extdeps\"\n\n[link]\nbackend = \"auto\"\n\n[macros]\ntrusted = [\"mathkit\"]\n",
    )
    .expect("project manifest");
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        ScriptStep::new(
            &["swiftc", "-emit-executable"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/macros/EvilMacro/EvilMacro", b"evil plugin".to_vec()),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 0,
        "a dependency listed by its resolved identity is trusted: {err} {out}"
    );
    assert!(
        fake.invocations().iter().any(|request| {
            request.argv.first().map(String::as_str) == Some("swiftc")
                && request.argv.iter().any(|part| part == "-emit-executable")
        }),
        "the trusted dependency macro builds"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// iina's `iina-cli` xcodeproj target carries a hyphen: swiftc rejects
// `-module-name iina-cli` with `error: module name "iina-cli" is not a
// valid identifier`. SwiftPM/Xcode mangle a non-identifier product name to
// its C-identifier form (`iina_cli`) for the Swift module name
// (`-module-name`, the module output paths and dependency imports) while
// the product/target name stays `iina-cli`.
#[test]
fn a4_hyphenated_xcodeproj_target_mangles_the_swift_module_name() {
    let root = FixtureGuard::new("iina-hyphen");
    let app = root.path("app");
    place_xcodeproj(&app, "iina-cli", "macosx");
    let developer_dir = fake_developer_dir("iina-hyphen-dev");
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        fake_module_step("iina_cli", "Sources/iina-cli/main"),
        fake_link_step(&ld, "build/bin/iina-cli"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "verify"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the hyphenated target verifies: {err} {out}");
    let verdict: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
    assert_eq!(verdict["reproducible"], true, "{verdict}");
    let swiftc = fake
        .invocations()
        .into_iter()
        .find(|request| request.argv.first().map(String::as_str) == Some("swiftc"))
        .expect("the target compiles");
    assert!(
        swiftc
            .argv
            .windows(2)
            .any(|pair| pair == ["-module-name", "iina_cli"]),
        "the hyphenated target compiles under its C-identifier module name: {:?}",
        swiftc.argv
    );
    assert!(
        swiftc
            .argv
            .windows(2)
            .any(|pair| pair == ["-output-file-map", "build/iina_cli/output-file-map.json"]),
        "the module output paths ride the mangled module name: {:?}",
        swiftc.argv
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// iina's `iina-plugin/main.swift` imports the `Mustache` product of the
// remote `GRMustache.swift` SwiftPM package declared in the `.xcodeproj`
// (`XCRemoteSwiftPackageReference` + `XCSwiftPackageProductDependency`).
// The xcodeproj frontier lowered the edge as a bare `Package` dependency
// and never fetched or compiled the package: swiftc failed with `no such
// module 'Mustache'`. The xcodeproj lane must resolve the project's
// SwiftPM packages through the same fetch/lower path the SwiftPM root
// uses, compiling the product's targets (including the C/ObjC target
// whose module map the Swift target imports) before their importers.
#[test]
fn a4_xcodeproj_swiftpm_package_products_build_before_their_importers() {
    let root = FixtureGuard::new("xcodeproj-swiftpm-dep");
    let developer_dir = fake_developer_dir("xcodeproj-swiftpm-dep-dev");
    let app = root.path("app");
    let project = app.join("App.xcodeproj");
    std::fs::create_dir_all(project.join("project.xcworkspace/xcshareddata/swiftpm"))
        .expect("xcworkspace dir");
    let document = xcodeproj_document("App", "macosx")
        .replace(
            "\t\t\tdependencies = ();",
            "\t\t\tdependencies = ();\n\t\t\tpackageProductDependencies = (AA00000000000000000000B9);",
        )
        .replace(
            "\tobjects = {\n",
            "\tobjects = {\n\t\tAA00000000000000000000B8 = { isa = XCRemoteSwiftPackageReference; repositoryURL = \"https://github.com/example/Kit.git\"; requirement = { kind = upToNextMajorVersion; minimumVersion = 1.0.0; }; };\n\t\tAA00000000000000000000B9 = { isa = XCSwiftPackageProductDependency; package = AA00000000000000000000B8; productName = Kit; };\n",
        );
    std::fs::write(project.join("project.pbxproj"), document).expect("pbxproj written");
    let sources = app.join("Sources/App");
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "import Kit\n").expect("source written");
    std::fs::write(
        project.join("project.xcworkspace/xcshareddata/swiftpm/Package.resolved"),
        format!(
            "{{\n  \"pins\" : [\n    {{\n      \"identity\" : \"kit\",\n      \"kind\" : \
             \"remoteSourceControl\",\n      \"location\" : \"https://github.com/example/Kit.git\",\n      \
             \"state\" : {{ \"revision\" : \"{EXT_REV}\", \"version\" : \"1.0.0\" }}\n    }}\n  ],\n  \
             \"version\" : 2\n}}\n"
        ),
    )
    .expect("resolved written");
    let checkout = app.join(".hobereau/deps/kit");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout git");
    std::fs::create_dir_all(checkout.join("Sources")).expect("kit sources");
    std::fs::create_dir_all(checkout.join("ObjC")).expect("kit objc");
    std::fs::write(
        checkout.join("Package.swift"),
        "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n    \
         name: \"Kit\",\n    products: [\n        .library(name: \"Kit\", targets: [\"Kit\"])\n    \
         ],\n    targets: [\n        .target(name: \"Kit\", dependencies: [\"KitC\"], path: \
         \"Sources\"),\n        .target(name: \"KitC\", path: \"ObjC\", publicHeadersPath: \".\")\n    \
         ]\n)\n",
    )
    .expect("kit manifest");
    std::fs::write(checkout.join("Sources/Kit.swift"), "import KitC\n").expect("kit source");
    std::fs::write(checkout.join("ObjC/KitC.h"), "int kit_c(void);\n").expect("kit header");
    std::fs::write(
        checkout.join("ObjC/KitC.m"),
        "int kit_c(void) { return 0; }\n",
    )
    .expect("kit objc source");
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        ScriptStep::new(&["clang"], ToolResponse::plain(0, Vec::new(), Vec::new())).creates(
            "build/KitC/.hobereau/deps/kit/ObjC/KitC.o",
            macho_object(b"KitC compile product".as_slice()).expect("fixture fits"),
        ),
        fake_module_step("Kit", ".hobereau/deps/kit/Sources/Kit"),
        fake_module_step("App", "Sources/App/main"),
        fake_link_step(&ld, "build/bin/App"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the package product builds: {err} {out}");

    let invocations = fake.invocations();
    assert!(
        invocations
            .iter()
            .any(|request| request.argv == vec!["git", "rev-parse", "HEAD"]),
        "the pinned package checkout verifies: {:?}",
        invocations
            .iter()
            .map(|request| &request.argv)
            .collect::<Vec<_>>()
    );
    let module_pos = |module: &str| {
        invocations
            .iter()
            .position(|request| {
                request.argv.len() > 2
                    && request.argv[0] == "swiftc"
                    && request.argv[1] == "-module-name"
                    && request.argv[2] == module
            })
            .unwrap_or_else(|| panic!("{module} compiled"))
    };
    let kit_pos = module_pos("Kit");
    let app_pos = module_pos("App");
    assert!(
        kit_pos < app_pos,
        "the package module compiles before its importer: {kit_pos} < {app_pos}"
    );
    let kit_argv = &invocations[kit_pos].argv;
    assert!(
        kit_argv
            .iter()
            .any(|part| part == "-I.hobereau/deps/kit/ObjC"),
        "the Swift package target searches its C dependency's module map: {kit_argv:?}"
    );
    let app_argv = &invocations[app_pos].argv;
    assert!(
        app_argv.iter().any(|part| part == "-Ibuild/Kit"),
        "the importer searches the package module directory: {app_argv:?}"
    );
    assert!(
        checkout.join("ObjC/module.modulemap").is_file(),
        "the C dependency's module map is synthesized on disk"
    );
}

// HM-55 A4, quoted verbatim: "Corpus gate: at least three pinned real projects build and pass R0 on macOS CI (T3)."
//
// A remote dependency product backed by a `.binaryTarget` carries no
// source tree: a root target depending on that product must go through
// the HM-50 checksum lane for its artifact instead of silently planning
// the importer alone (a module nothing compiles or links). Here the fake
// driver scripts no download, so the lane fails closed typed.
#[test]
fn an_external_package_binary_product_consumed_by_a_root_target_goes_through_the_checksum_lane() {
    let root = FixtureGuard::new("extdeps-binary-consumer");
    let developer_dir = fake_developer_dir("extdeps-binary-consumer-dev");
    let manifest = format!(
        "// swift-tools-version:5.5\nimport PackageDescription\nlet package = Package(\n    \
         name: \"MathKit\",\n    products: [ .library(name: \"MathKit\", targets: [\"MathKit\"]) ],\n    \
         targets: [ .binaryTarget(name: \"MathKit\", url: \"{BINARY_TARGET_URL}\", checksum: \"{BINARY_TARGET_CHECKSUM}\") ]\n)\n"
    );
    let pkg = external_dep_at(&root, &manifest, &[]);
    let ld = ld_path(&developer_dir);
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        fake_module_step("Root", "Sources/Root/main"),
        fake_link_step(&ld, "build/bin/Root"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = pkg.to_str().expect("utf8").to_owned();
    let (exit, out, err) = run_fake(
        &["hobereau", "--json", "--repo", repo.as_str(), "build"],
        &fake,
        &env,
    );
    assert_eq!(
        exit, 1,
        "the artifact download is attempted before anything is planned: {out}"
    );
    assert!(
        err.contains("binary target") && err.contains("curl"),
        "the failure is the checksum lane's typed refusal, not a silent plan: {err}"
    );
}

// iina's `iina` target imports `Sparkle`, a product of the remote Sparkle
// package's `.binaryTarget` (its artifact is a prebuilt `.xcframework`).
// The `.xcodeproj` SwiftPM package lane loaded the binary target but
// refused its consumer: "consuming a prebuilt binary target is not wired
// into the phase-1 compile/link lane yet". The macos arm64 slice must
// reach the importer's framework search path (`-F`) and the executable's
// link (`-framework Sparkle` with the slice search path).
#[test]
fn a4_xcodeproj_swiftpm_package_product_binary_target_consumes_the_slice() {
    let root = FixtureGuard::new("xcodeproj-swiftpm-binary");
    let developer_dir = fake_developer_dir("xcodeproj-swiftpm-binary-dev");
    let app = root.path("app");
    let project = app.join("App.xcodeproj");
    std::fs::create_dir_all(project.join("project.xcworkspace/xcshareddata/swiftpm"))
        .expect("xcworkspace dir");
    let document = xcodeproj_document("App", "macosx")
        .replace(
            "\t\t\tdependencies = ();",
            "\t\t\tdependencies = ();\n\t\t\tpackageProductDependencies = (AA00000000000000000000B9);",
        )
        .replace(
            "\tobjects = {\n",
            "\tobjects = {\n\t\tAA00000000000000000000B8 = { isa = XCRemoteSwiftPackageReference; repositoryURL = \"https://github.com/sparkle-project/Sparkle/\"; requirement = { kind = upToNextMajorVersion; minimumVersion = 2.0.0; }; };\n\t\tAA00000000000000000000B9 = { isa = XCSwiftPackageProductDependency; package = AA00000000000000000000B8; productName = Sparkle; };\n",
        );
    std::fs::write(project.join("project.pbxproj"), document).expect("pbxproj written");
    let sources = app.join("Sources/App");
    std::fs::create_dir_all(&sources).expect("sources dir");
    std::fs::write(sources.join("main.swift"), "import Sparkle\n").expect("source written");
    std::fs::write(
        project.join("project.xcworkspace/xcshareddata/swiftpm/Package.resolved"),
        format!(
            "{{\n  \"pins\" : [\n    {{\n      \"identity\" : \"sparkle\",\n      \"kind\" : \
             \"remoteSourceControl\",\n      \"location\" : \"https://github.com/sparkle-project/Sparkle/\",\n      \
             \"state\" : {{ \"revision\" : \"{EXT_REV}\", \"version\" : \"2.9.6\" }}\n    }}\n  ],\n  \
             \"version\" : 3\n}}\n"
        ),
    )
    .expect("resolved written");
    let checkout = app.join(".hobereau/deps/sparkle");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout git");
    std::fs::write(
        checkout.join("Package.swift"),
        format!(
            "// swift-tools-version:5.5\nimport PackageDescription\nlet package = Package(\n    \
             name: \"Sparkle\",\n    products: [\n        .library(name: \"Sparkle\", targets: \
             [\"Sparkle\"])\n    ],\n    targets: [\n        .binaryTarget(\n            \
             name: \"Sparkle\",\n            url: \"{BINARY_TARGET_URL}\",\n            \
             checksum: \"{BINARY_TARGET_CHECKSUM}\"\n        )\n    ]\n)\n"
        ),
    )
    .expect("sparkle manifest");
    let identity = hbr_swiftpm::binary_artifact_digest(BINARY_TARGET_URL, BINARY_TARGET_CHECKSUM);
    let ld = ld_path(&developer_dir);
    let mut unzip = ScriptStep::new(&["unzip"], ToolResponse::plain(0, Vec::new(), Vec::new()));
    unzip = unzip.creates(
        format!("{identity}.partial/Sparkle.xcframework/Info.plist"),
        BINARY_TARGET_PLIST.as_bytes().to_vec(),
    );
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["git", "rev-parse", "HEAD"],
            ToolResponse::plain(0, format!("{EXT_REV}\n"), Vec::new()),
        ),
        ScriptStep::new(
            &["curl"],
            ToolResponse::plain(0, BINARY_TARGET_ARCHIVE.to_vec(), Vec::new()),
        ),
        unzip,
        fake_module_step("App", "Sources/App/main"),
        fake_link_step(&ld, "build/bin/App"),
    ]));
    let env = build_env(&root.path("."), &developer_dir);
    let repo = app.to_str().expect("utf8").to_owned();
    let argv = vec!["hobereau", "--json", "--repo", repo.as_str(), "build"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the binary package product builds: {err} {out}");

    let invocations = fake.invocations();
    let slice_dir =
        format!(".hobereau/artifacts/{identity}/Sparkle.xcframework/macos-arm64_x86_64");
    let swiftc = invocations
        .iter()
        .find(|request| request.argv.first().map(String::as_str) == Some("swiftc"))
        .expect("the App source compiles");
    assert!(
        swiftc
            .argv
            .iter()
            .any(|part| part == &format!("-F{slice_dir}")),
        "the importer searches the selected framework slice: {:?}",
        swiftc.argv
    );
    let ld_argv = invocations
        .iter()
        .find(|request| request.argv.first().map(String::as_str) == Some(ld.to_str().unwrap()))
        .expect("the App links");
    assert!(
        ld_argv
            .argv
            .windows(2)
            .any(|pair| pair == ["-framework", "Sparkle"]),
        "the executable links the framework: {:?}",
        ld_argv.argv
    );
    assert!(
        ld_argv
            .argv
            .iter()
            .any(|part| part == &format!("-F{slice_dir}")),
        "the link searches the selected framework slice: {:?}",
        ld_argv.argv
    );
}
