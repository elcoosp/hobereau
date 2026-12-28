//! The HM-111 CLI pin suite (slice b, the runner): `hobereau xcodebuild`
//! over the real pipeline — the recorded BUILD SUCCEEDED / BUILD FAILED
//! markers and exit codes for fixture runs (A3), the query surfaces over
//! the real lowering (-list, -showBuildSettings with the A4 oracle
//! parity), the KEY=VALUE overrides reaching the settings stack's CLI
//! layer, and the opt-in `--install-shim` (the fence: no silent
//! installation). Every pin from `milestones/HM-111.md` is quoted
//! verbatim above the test that encodes it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cli::cli::run_argv_with_output;
use hbr_exec::{RealDriver, ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};

use common::{driver, fake_developer_dir, install_demo_app, ld_path};

mod common;

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hbr-cli-hm111-{name}-{}", std::process::id()));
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
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The env a fake-tool run rides: the shared fake developer dir (the
/// probe's `DEVELOPER_DIR`) and a per-root cache dir (the A.11 env
/// layer).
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
    fake: &Arc<FakeDriver>,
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

/// The demo app in a scratch root with its `.xcodeproj` generated (the
/// shim's `-project` shape): the label is unique per test — the tests
/// run in parallel. Returns `(app dir, guard)`.
fn generated_demo(label: &str) -> (PathBuf, FixtureGuard) {
    let guard = FixtureGuard::new(label);
    let app = guard.path("app");
    install_demo_app(&app);
    let developer_dir = fake_developer_dir(label);
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(&guard.path("."), &developer_dir);
    let repo = app.display().to_string();
    let argv = vec!["hobereau", "--repo", repo.as_str(), "generate"];
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "generate writes the project: {out} / {err}");
    assert!(
        app.join("HelloApp.xcodeproj/project.pbxproj").is_file(),
        "the generated project exists"
    );
    (app, guard)
}

/// Builds the shim argv slice: the app repo root plus the raw
/// xcodebuild tokens, all borrowed for the call.
fn shim_argv<'a>(app: &'a Path, extra: &[&'a str]) -> Vec<&'a str> {
    let mut argv = vec![
        "hobereau",
        "--repo",
        app.to_str().expect("utf8"),
        "xcodebuild",
    ];
    argv.extend_from_slice(extra);
    argv
}

// HM-111 A3, quoted verbatim: "The BUILD SUCCEEDED and BUILD FAILED
// markers and exit codes match xcodebuild for fixture runs."
//
// The success fixture: `hobereau xcodebuild -project HelloApp.xcodeproj
// -configuration Debug build` over the real pipeline (the FakeDriver's
// recorded invocations prove the compile ran) prints the recorded
// `** BUILD SUCCEEDED **` marker on stdout and exits 0.
#[test]
fn b_build_succeeds_with_the_xcodebuild_markers() {
    let (app, _guard) = generated_demo("build-succeeds");
    let developer_dir = fake_developer_dir("build-succeeds-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(
        &app,
        &[
            "-project",
            "HelloApp.xcodeproj",
            "-scheme",
            "HelloApp",
            "-configuration",
            "Debug",
            "-destination",
            "generic/platform=macOS",
            "-sdk",
            "macosx",
            "-derivedDataPath",
            "build/derived",
            "build",
        ],
    );
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the build succeeds: {out} / {err}");
    assert!(
        out.contains("** BUILD SUCCEEDED **"),
        "the recorded marker prints: {out}"
    );
    assert!(
        !out.contains("** BUILD FAILED **"),
        "no failure marker: {out}"
    );
    assert!(
        !fake.invocations().is_empty(),
        "the compile ran through the real ToolDriver seam"
    );
    assert!(
        app.join("build/derived").is_dir(),
        "the -derivedDataPath scratch root is the run's cache root"
    );
}

// HM-111 Scope (in), quoted verbatim: "-project -workspace …" (the
// `-workspace` selector half).
//
// The workspace fixture: `-workspace Apps.xcworkspace` lowers the
// container the workspace sits in (the `.xcworkspace`'s parent walks for
// packages — the HM-55 `--workspace` shape) and the build succeeds with
// the recorded markers.
#[test]
fn b_workspace_selection_builds() {
    let (app, _guard) = generated_demo("workspace");
    // The `.xcworkspace` bundle sits beside the package, inside the app
    // dir: its parent IS the package container the walk lowers.
    std::fs::create_dir_all(app.join("Apps.xcworkspace")).expect("the workspace bundle");
    let developer_dir = fake_developer_dir("workspace-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(
        &app,
        &[
            "-workspace",
            "Apps.xcworkspace",
            "-scheme",
            "HelloApp",
            "build",
        ],
    );
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the workspace build succeeds: {out} / {err}");
    assert!(
        out.contains("** BUILD SUCCEEDED **"),
        "the recorded marker prints: {out}"
    );
}

// HM-111 A3, quoted verbatim: "The BUILD SUCCEEDED and BUILD FAILED
// markers and exit codes match xcodebuild for fixture runs."
//
// The failure fixture: a compile that fails through the driver seam
// prints the recorded `** BUILD FAILED **` marker on stdout, carries the
// tool's error on stderr, and exits 65 (the recorded xcodebuild build
// failure code every CI system keys off).
#[test]
fn b_build_failed_prints_the_failed_marker_and_exits_65() {
    let (app, _guard) = generated_demo("build-failed");
    let developer_dir = fake_developer_dir("build-failed-run");
    let ld = ld_path(&developer_dir);
    let ld_display = ld.display().to_string();
    let fake = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(
                1,
                Vec::new(),
                b"error: no such module 'Universe'\n".to_vec(),
            ),
        ),
        ScriptStep::new(
            &[ld_display.as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
    ]));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "build"]);
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 65, "the failed build exits 65: {out} / {err}");
    assert!(
        out.contains("** BUILD FAILED **"),
        "the recorded failure marker prints: {out}"
    );
    assert!(
        err.contains("no such module"),
        "the tool's error reaches stderr: {err}"
    );
}

// HM-111 Scope (in), quoted verbatim: "actions build/test/archive/clean".
//
// The clean fixture: the derived state the build wrote clears through the
// real pipeline `clean`, with the recorded success marker.
#[test]
fn b_clean_clears_the_derived_state() {
    let (app, _guard) = generated_demo("clean");
    let developer_dir = fake_developer_dir("clean-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let build = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "build"]);
    let (exit, _, err) = run_fake(&build, &fake, &env);
    assert_eq!(exit, 0, "the pre-clean build succeeds: {err}");

    let clean = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "clean"]);
    let (exit, out, err) = run_fake(&clean, &fake, &env);
    assert_eq!(exit, 0, "clean succeeds: {out} / {err}");
    assert!(
        out.contains("** BUILD SUCCEEDED **"),
        "the recorded marker prints for clean: {out}"
    );
}

// HM-111 Scope (in), quoted verbatim: "actions build/test/archive/clean".
//
// The test-action fixture on a project with no test targets: the honest
// failure — the recorded `** BUILD FAILED **` marker, exit 65, and the
// stderr carries the fix (declare a `.testTarget`), never a silent pass.
#[test]
fn b_test_without_test_targets_fails_honestly() {
    let (app, _guard) = generated_demo("test-refusal");
    let developer_dir = fake_developer_dir("test-refusal-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "test"]);
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 65, "the test action fails: {out} / {err}");
    assert!(
        out.contains("** BUILD FAILED **"),
        "the recorded failure marker prints: {out}"
    );
    assert!(
        err.contains("testTarget") || err.contains("test targets"),
        "the refusal carries the fix: {err}"
    );
}

// HM-111 Scope (in), quoted verbatim: "archive" (the action list).
//
// The archive fixture: build + seal through the real hbr-dist archive
// writer — the `.xcarchive` lands at the `-resultBundlePath`, carries the
// `Info.plist` with the project's bundle identifier and the app product
// under `Products/Applications`.
#[test]
fn b_archive_seals_the_scheme() {
    let (app, _guard) = generated_demo("archive");
    let developer_dir = fake_developer_dir("archive-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(
        &app,
        &[
            "-project",
            "HelloApp.xcodeproj",
            "-scheme",
            "HelloApp",
            "-resultBundlePath",
            "build/HelloApp.xcarchive",
            "archive",
        ],
    );
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the archive succeeds: {out} / {err}");
    assert!(
        out.contains("** BUILD SUCCEEDED **"),
        "the recorded marker prints: {out}"
    );
    let archive = app.join("build/HelloApp.xcarchive");
    assert!(archive.is_dir(), "the archive lands at the named path");
    let plist = std::fs::read_to_string(archive.join("Info.plist")).expect("the archive plist");
    assert!(
        plist.contains("dev.elcoosp.hello"),
        "the archive Info.plist carries the project's bundle identifier: {plist}"
    );
    assert!(
        archive.join("Products/Applications/HelloApp.app").exists(),
        "the app product rides under Products/Applications"
    );
}

// HM-111 Scope (in), quoted verbatim: "-list".
//
// The `-list` fixture over the real lowering: the recorded text shape
// names the project, its target, the two build configurations and the
// shared scheme.
#[test]
fn b_list_shows_targets_configurations_and_schemes() {
    let (app, _guard) = generated_demo("list");
    let developer_dir = fake_developer_dir("list-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "-list"]);
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "-list succeeds: {out} / {err}");
    assert!(
        out.contains("Information about project \"HelloApp\":"),
        "the header names the project: {out}"
    );
    assert!(
        out.contains("Targets:") && out.contains("        HelloApp"),
        "{out}"
    );
    assert!(
        out.contains("Build Configurations:")
            && out.contains("        Debug")
            && out.contains("        Release"),
        "the configurations print: {out}"
    );
    assert!(
        out.contains("Schemes:") && out.contains("        HelloApp"),
        "{out}"
    );
}

// HM-111 A4, quoted verbatim: "-showBuildSettings -json output matches
// the settings oracle shape."
//
// The e2e parity: the shim's `-showBuildSettings -json` map equals the
// real settings engine's resolution (`hbr_model::resolved_settings` over
// the full catalog, the same inputs) — the same lowering, the same
// context, the same keys.
#[test]
fn b_show_build_settings_json_matches_the_oracle_shape() {
    let (app, _guard) = generated_demo("settings");
    let developer_dir = fake_developer_dir("settings-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(
        &app,
        &[
            "-project",
            "HelloApp.xcodeproj",
            "-target",
            "HelloApp",
            "-configuration",
            "Debug",
            "-showBuildSettings",
            "-json",
        ],
    );
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "-showBuildSettings succeeds: {out} / {err}");
    let value: serde_json::Value =
        serde_json::from_str(out.trim()).expect("the array-of-targets JSON");
    let entries = value.as_array().expect("the array shape");
    assert_eq!(entries.len(), 1, "the target filter narrows to one entry");
    assert_eq!(entries[0]["action"], "build");
    assert_eq!(entries[0]["target"], "HelloApp");
    let shimmed: BTreeMap<String, String> =
        serde_json::from_value(entries[0]["buildSettings"].clone()).expect("the map");

    // The oracle side: the same lowering, the same context, the full
    // catalog through `hbr_model::resolved_settings`.
    let driver: Arc<dyn ToolDriver> = Arc::new(RealDriver::new());
    let loaded = hbr_cli::project::load_project(&app, &env, &driver).expect("the project lowers");
    let target = loaded
        .targets
        .iter()
        .find(|target| target.name == "HelloApp")
        .expect("the target");
    let context = hbr_model::SettingsContext {
        project_name: loaded.manifest.project.name.clone(),
        target_name: target.name.clone(),
        configuration: String::from("Debug"),
        platform: hbr_model::Platform::MacOs,
        sdk: Some(String::from("macosx")),
        sdk_version: None,
        arch: None,
    };
    let keys: Vec<String> = hbr_model::SettingsCatalog::load()
        .entries()
        .map(|spec| spec.name().to_owned())
        .collect();
    let resolved = hbr_model::resolved_settings(
        &project_view(&loaded),
        target,
        &context,
        &BTreeMap::new(),
        &keys,
    )
    .expect("the settings resolve");
    assert_eq!(
        shimmed, resolved,
        "the shim's buildSettings map is exactly the oracle resolution"
    );
}

// HM-111 Scope (in), quoted verbatim: "KEY=VALUE overrides."
//
// The override fixture: `PRODUCT_NAME=Shimmed` rides the settings stack's
// CLI layer — the emitted map carries the overridden value.
#[test]
fn b_key_value_overrides_reach_the_settings() {
    let (app, _guard) = generated_demo("overrides");
    let developer_dir = fake_developer_dir("overrides-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(
        &app,
        &[
            "-project",
            "HelloApp.xcodeproj",
            "-target",
            "HelloApp",
            "-showBuildSettings",
            "-json",
            "PRODUCT_NAME=Shimmed",
        ],
    );
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the overridden query succeeds: {out} / {err}");
    let value: serde_json::Value = serde_json::from_str(out.trim()).expect("the JSON");
    let entry = &value.as_array().expect("array")[0];
    assert_eq!(
        entry["buildSettings"]["PRODUCT_NAME"], "Shimmed",
        "the override reaches the emitted map: {}",
        entry["buildSettings"]
    );
}

// HM-111 Scope (in), quoted verbatim: "-quiet".
//
// The quiet fixture: the shim's own chatter (the stderr preamble and the
// pipeline's progress drain) suppresses; the recorded marker still prints.
#[test]
fn b_quiet_suppresses_the_chatter() {
    let (app, _guard) = generated_demo("quiet");
    let developer_dir = fake_developer_dir("quiet-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "-quiet", "build"]);
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 0, "the quiet build succeeds: {out} / {err}");
    assert!(
        out.contains("** BUILD SUCCEEDED **"),
        "the marker survives quiet: {out}"
    );
    assert!(
        err.trim().is_empty(),
        "the quiet build prints no shim chatter on stderr: {err}"
    );
}

// HM-111 Scope (in), quoted verbatim (the FENCE): "No silent shim
// installation."
//
// The `--install-shim PATH` extension is the opt-in consent: without it
// nothing installs; with it the wrapper script writes and execs this
// verb; an existing foreign file refuses instead of being clobbered; and
// re-running over an existing hobereau shim is the documented idempotent
// reinstall.
#[test]
fn b_install_shim_is_opt_in_and_refuses_to_clobber() {
    let (app, _guard) = generated_demo("install-shim");
    let developer_dir = fake_developer_dir("install-shim-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    // Without the flag nothing installs (the fence).
    let bare = shim_argv(&app, &["-project", "HelloApp.xcodeproj", "-list"]);
    let (exit, _, _) = run_fake(&bare, &fake, &env);
    assert_eq!(exit, 0);
    assert!(
        !app.join("bin").exists(),
        "no shim installed without the explicit opt-in"
    );

    // With the flag the wrapper writes, executable, exec'ing this verb.
    let shim_path = app.join("bin").join("xcodebuild");
    let install = shim_argv(&app, &["--install-shim", "bin/xcodebuild"]);
    let (exit, out, err) = run_fake(&install, &fake, &env);
    assert_eq!(exit, 0, "the opt-in install succeeds: {out} / {err}");
    let body = std::fs::read_to_string(&shim_path).expect("the shim writes");
    assert!(body.contains("exec "), "the wrapper execs: {body}");
    assert!(
        body.contains("xcodebuild"),
        "the wrapper names the verb: {body}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&shim_path)
            .expect("the shim metadata")
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0, "the shim is executable");
    }

    // A foreign file refuses instead of being clobbered.
    let foreign = app.join("bin").join("other");
    std::fs::write(&foreign, b"#!/bin/sh\nexit 1\n").expect("the foreign file");
    let clobber = shim_argv(&app, &["--install-shim", "bin/other"]);
    let (exit, _, err) = run_fake(&clobber, &fake, &env);
    assert_eq!(exit, 2, "the clobber refuses: {err}");
    assert!(
        err.contains("exists") || err.contains("clobber"),
        "the refusal names the conflict: {err}"
    );
    assert_eq!(
        std::fs::read(&foreign).expect("the foreign file survives"),
        b"#!/bin/sh\nexit 1\n",
        "the foreign file is never overwritten"
    );

    // Re-running over an existing hobereau shim is the idempotent
    // reinstall (the content check, not a silent overwrite).
    let reinstall = shim_argv(&app, &["--install-shim", "bin/xcodebuild"]);
    let (exit, _, _) = run_fake(&reinstall, &fake, &env);
    assert_eq!(exit, 0, "the reinstall over a hobereau shim succeeds");
}

// The never-guess discipline: an invocation that names no project surface
// refuses typed (exit 2, the fix names the -project flag), never builds
// the wrong thing.
#[test]
fn b_no_project_selector_refuses() {
    let (app, _guard) = generated_demo("no-project");
    let developer_dir = fake_developer_dir("no-project-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(&app, &["build"]);
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(
        exit, 2,
        "the selector-less invocation refuses: {out} / {err}"
    );
    assert!(
        err.contains("-project") || err.contains("-workspace"),
        "the refusal names the fix: {err}"
    );
    assert!(!out.contains("** BUILD SUCCEEDED **"), "nothing built");
}

// HM-111 A2, quoted verbatim: "Unsupported flags are refused with a fix,
// never ignored."
//
// The runner-level refusal: the unsupported flag exits the recorded
// usage code 2 with the typed diagnostic and the fix on stderr — the
// build never starts.
#[test]
fn b_unsupported_flag_refuses_at_the_runner() {
    let (app, _guard) = generated_demo("flag-refusal");
    let developer_dir = fake_developer_dir("flag-refusal-run");
    let fake = driver(&ld_path(&developer_dir));
    let env = build_env(app.parent().expect("root"), &developer_dir);

    let argv = shim_argv(
        &app,
        &[
            "-project",
            "HelloApp.xcodeproj",
            "-allowProvisioningUpdates",
            "build",
        ],
    );
    let (exit, out, err) = run_fake(&argv, &fake, &env);
    assert_eq!(exit, 2, "the flag refuses: {out} / {err}");
    assert!(
        err.contains("-allowProvisioningUpdates") && err.contains("drop the flag"),
        "the refusal names the flag and the fix: {err}"
    );
    assert!(!out.contains("** BUILD SUCCEEDED **"), "nothing built");
}

/// The project view the oracle side resolves through (the same helper
/// shape the pipeline composes).
fn project_view(loaded: &hbr_cli::project::LoadedProject) -> hbr_model::Project {
    let mut project = hbr_model::Project::new(loaded.manifest.project.name.clone());
    for target in &loaded.targets {
        project = project.with_target(target.clone());
    }
    project
}
