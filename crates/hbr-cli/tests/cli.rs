//! HM-30 CLI contract tests (`milestones/HM-30.md`): the surface, the
//! config layers, the cache commands, the bundle cached-action and the
//! doctor/plan/clean behavior. The acceptance pins live in
//! `tests/hm30_pins.rs`; this file covers the scope details.

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cli::pipeline::Pipeline;
use hbr_cli::{pipeline, run_argv_with_output};
use hbr_exec::ToolDriver;
use hbr_fixtures::FakeDriver;
use hbr_link::BackendConfig;

/// The standard pipeline over a scratch root: fake tools, shared fake
/// developer dir, per-root cache dir.
fn pipeline_for(root: &Path, developer_dir: &Path, driver: &Arc<FakeDriver>) -> Pipeline {
    Pipeline {
        root: root.to_path_buf(),
        driver: Arc::clone(driver) as Arc<dyn ToolDriver>,
        env: dev_env(developer_dir, &root.join("cache")),
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    }
}

/// The §7 env contract: `HBR_DEVELOPER_DIR` (probe) and `HBR_CACHE_DIR`
/// (per-root cache), as the tests inject them.
fn dev_env(developer_dir: &Path, cache_dir: &Path) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ])
}

/// The binary digest JSON for one target out of a build summary.
fn binary_digest(summary: &serde_json::Value, target: &str) -> String {
    summary["targets"]
        .as_array()
        .expect("targets array")
        .iter()
        .find(|entry| entry["name"] == target)
        .expect("target entry")["binary_digest"]
        .as_str()
        .expect("digest")
        .to_owned()
}

/// Parses the NDJSON journal at `path` into its event objects.
fn journal_events(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .expect("journal read")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("journal line is JSON"))
        .collect()
}

/// The resource path the demo app carries (the mutation target of the
/// bundle cached-action test).
fn demo_resource(root: &Path) -> std::path::PathBuf {
    root.join("Sources/HelloApp/Assets/carrot.txt")
}

/// The doctor is healthy against the fake layout (HM-17 contract at the
/// CLI level): the named checks, none failing — the warn paths (CLT-only
/// xcode/license, unknown disk space, absent peregrine, host reflink) do
/// not fail the report; the HM-76 `metal` and HM-79 `secrets` checks
/// ride the scripted steps in the shared driver, and the HM-101
/// `linux_sdk` check warns (the sandbox PATH carries no lane tools —
/// the lane never invents a capability).
#[test]
fn doctor_reports_per_check_and_exits_zero_when_healthy() {
    let root = scratch("doctor");
    let developer_dir = fake_developer_dir("doctor-dev");
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let report = pipeline::doctor(&pipeline, false).expect("doctor");
    assert_eq!(report["command"], "doctor");
    let checks = report["checks"].as_array().expect("checks");
    assert_eq!(
        checks.len(),
        13,
        "the HM-17 list plus HM-76's metal, HM-79's secrets, HM-101's linux_sdk and \
         HM-127's xcode_version checks"
    );
    let names: Vec<&str> = checks
        .iter()
        .map(|check| check["name"].as_str().expect("named"))
        .collect();
    assert_eq!(
        names,
        [
            "xcode",
            "license",
            "first_launch",
            "sdk",
            "clt",
            "disk_space",
            "cache_dir",
            "reflink",
            "peregrine",
            "metal",
            "secrets",
            "linux_sdk",
            "xcode_version"
        ]
    );
    assert!(
        checks.iter().all(|check| check["status"] != "fail"),
        "warn does not fail the report: {checks:?}"
    );
    assert_eq!(report["healthy"], true, "the fake layout is healthy");
}

/// `doctor --settings-coverage` (HM-45 A2 at the CLI level): the flags
/// catalog's per-target coverage rides the doctor JSON; without the flag
/// the section is null (additive surface, C.8).
#[test]
fn doctor_settings_coverage_reports_per_target_classification() {
    let root = scratch("doctor-coverage");
    let developer_dir = fake_developer_dir("doctor-coverage-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let plain = pipeline::doctor(&pipeline, false).expect("doctor");
    assert!(plain["settings_coverage"].is_null(), "no flag, no section");

    let covered = pipeline::doctor(&pipeline, true).expect("doctor with coverage");
    let section = &covered["settings_coverage"];
    let targets = section["targets"].as_array().expect("targets");
    let hello = targets
        .iter()
        .find(|target| target["target"] == "HelloApp")
        .expect("the demo target is covered");
    let mapped = hello["mapped"].as_array().expect("mapped");
    assert!(
        mapped
            .iter()
            .any(|name| name.as_str() == Some("SWIFT_VERSION")),
        "the catalog maps the target's swift version: {hello:?}"
    );
}

/// `plan` emits deterministic sorted JSON, stable across runs, over all
/// three stage shapes (compile actions, link shapes, bundle shapes).
#[test]
fn plan_dump_is_stable_across_runs() {
    let root = scratch("plan");
    let developer_dir = fake_developer_dir("plan-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let first = pipeline::plan(&pipeline).expect("plan");
    let second = pipeline::plan(&pipeline).expect("plan again");
    assert_eq!(first, second, "the plan dump is stable");
    let plan = first["plan"].as_str().expect("plan JSON string");
    assert!(
        plan.contains("swiftc:HelloApp"),
        "the swift target lowers ONE module action (HM-25): {plan}"
    );
    let link = first["link"].as_array().expect("link shapes");
    assert_eq!(link.len(), 1, "one application target");
    assert_eq!(link[0]["target"], "HelloApp");
    assert_eq!(link[0]["output"], "build/bin/HelloApp");
    let bundle = first["bundle"].as_array().expect("bundle shapes");
    assert_eq!(bundle.len(), 1);
    assert_eq!(bundle[0]["app_dir"], "build/HelloApp.app");
    assert_eq!(
        bundle[0]["info_plist_digest"]
            .as_str()
            .expect("plist digest")
            .len(),
        64,
        "the plan pins the merged Info.plist digest"
    );
}

/// The plan reports the config the command will build with (HM-30 config
/// stage): the fixture manifest's `[build].jobs` wins over the defaults
/// layer, the CLI `--jobs` wins over the manifest (A.11 layering).
#[test]
fn plan_reports_the_resolved_config_layers() {
    let root = scratch("config");
    let developer_dir = fake_developer_dir("config-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    // install_demo_app copies hobereau.toml with `[build].jobs = 2`.
    let report = pipeline::plan(&pipeline).expect("plan");
    assert_eq!(report["config"]["jobs"], 2, "the repo manifest layer wins");
    assert_eq!(report["config"]["backend"], "auto");

    // The CLI layer beats the manifest: --jobs 4 through the argv surface.
    let repo = root.display().to_string();
    let env = dev_env(&developer_dir, &root.join("cache"));
    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    let code = run_argv_with_output(
        &[
            "hobereau",
            "plan",
            "--repo",
            repo.as_str(),
            "--json",
            "--jobs",
            "4",
        ],
        Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
        Some(&env),
        &mut out,
        &mut err,
    )
    .expect("plan runs");
    assert_eq!(code, 0);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8(out).expect("utf8").trim()).expect("one JSON");
    assert_eq!(
        report["config"]["jobs"], 4,
        "the CLI layer beats the manifest"
    );

    // The env layer beats the manifest (A.11): HBR_BUILD_JOBS=5.
    let mut env_with_jobs = env.clone();
    env_with_jobs.insert("HBR_BUILD_JOBS".to_owned(), "5".to_owned());
    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    run_argv_with_output(
        &["hobereau", "plan", "--repo", repo.as_str(), "--json"],
        Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
        Some(&env_with_jobs),
        &mut out,
        &mut err,
    )
    .expect("plan runs");
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8(out).expect("utf8").trim()).expect("one JSON");
    assert_eq!(
        report["config"]["jobs"], 5,
        "the env layer beats the manifest"
    );
}

/// `clean` removes the per-repo build outputs and `.hobereau` state,
/// never the global cache.
#[test]
fn clean_removes_build_outputs_and_repo_state() {
    let root = scratch("clean");
    let developer_dir = fake_developer_dir("clean-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    pipeline::build(&pipeline).expect("build");
    std::fs::create_dir_all(root.join(".hobereau")).expect("repo state");

    let report = pipeline::clean(&pipeline).expect("clean");
    assert_eq!(report["command"], "clean");
    assert!(!root.join("build").exists(), "build outputs removed");
    assert!(!root.join(".hobereau").exists(), "repo state removed");
    assert!(root.join("cache").exists(), "the cache dir is untouched");
}

/// The bundle stage runs through the HM-29 cached action: a fresh build
/// assembles and stores (miss), a resource-only mutation changes the
/// bundle digest without re-linking (the link digest stays, zero tool
/// invocations), and an unchanged rebuild replays the stored manifest
/// (hit) to the same digest.
#[test]
fn the_bundle_stage_is_a_cached_action() {
    let root = scratch("bundle-cache");
    let developer_dir = fake_developer_dir("bundle-cache-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let first = pipeline::build(&pipeline).expect("first build");
    assert_eq!(
        first["targets"][0]["bundle_cache"], "miss",
        "first assembly stores"
    );
    let first_bundle = first["targets"][0]["bundle_digest"]
        .as_str()
        .expect("digest");
    let invocations_after_first = fake.invocations().len();

    // Unchanged rebuild: the bundle consult replays the stored manifest.
    let second = pipeline::build(&pipeline).expect("rebuild");
    assert_eq!(
        second["targets"][0]["bundle_cache"], "hit",
        "the replay is a hit"
    );
    assert_eq!(
        first_bundle,
        second["targets"][0]["bundle_digest"]
            .as_str()
            .expect("digest"),
        "the replayed tree digests identically"
    );
    assert_eq!(
        fake.invocations().len(),
        invocations_after_first,
        "zero tools"
    );

    // The mutation: one resource byte changes, no re-link — the compile
    // and link keys stay, the bundle key moves with the resource digest.
    std::fs::write(demo_resource(&root), b"mutated carrot\n").expect("resource mutated");
    let third = pipeline::build(&pipeline).expect("mutated build");
    assert_eq!(
        third["targets"][0]["bundle_cache"], "miss",
        "new key, fresh assembly"
    );
    assert_ne!(
        first_bundle,
        third["targets"][0]["bundle_digest"]
            .as_str()
            .expect("digest"),
        "the mutated bundle digests differently"
    );
    assert_eq!(
        binary_digest(&first, "HelloApp"),
        binary_digest(&third, "HelloApp"),
        "a resource-only edit re-links nothing"
    );
    assert_eq!(
        fake.invocations().len(),
        invocations_after_first,
        "zero tools"
    );

    // The journal carries the bundle-domain events with the state key.
    let events = journal_events(Path::new(third["journal"].as_str().expect("path")));
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "action_start" && event["domain"] == "bundle"),
        "the bundle stage journals action_start: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "action_end" && event["domain"] == "bundle"),
        "the bundle stage journals action_end"
    );
}

/// The cache commands over a built store (HM-10's stats/gc/verify APIs at
/// the CLI level): stats reports the blobs, gc keeps everything the state
/// and manifests reference, verify re-hashes the content blobs.
#[test]
fn cache_commands_report_sweep_and_verify_the_store() {
    let root = scratch("cache-cmds");
    let developer_dir = fake_developer_dir("cache-cmds-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    pipeline::build(&pipeline).expect("build populates the cache");

    let stats = pipeline::cache_stats(&pipeline).expect("stats");
    assert_eq!(stats["command"], "cache");
    assert_eq!(stats["subcommand"], "stats");
    let blobs = stats["blobs"].as_u64().expect("blob count");
    assert!(blobs > 0, "the build populated the store: {stats}");
    assert!(stats["bytes"].as_u64().expect("bytes") > 0);

    let gc = pipeline::cache_gc(&pipeline).expect("gc");
    assert_eq!(gc["subcommand"], "gc");
    assert_eq!(
        gc["removed_blobs"].as_u64().expect("removed"),
        0,
        "everything a fresh build produced is reachable: {gc}"
    );
    assert!(gc["kept_blobs"].as_u64().expect("kept") >= blobs);

    let verify = pipeline::cache_verify(&pipeline).expect("verify");
    assert_eq!(verify["subcommand"], "verify");
    assert!(
        verify["verified"].as_u64().expect("verified") > 0,
        "the referenced content blobs re-hash clean: {verify}"
    );
    assert_eq!(
        verify["quarantined"].as_array().map(Vec::len),
        Some(0),
        "nothing is corrupt"
    );
}

/// `--verbose` echoes the `RecordingDriver`'s deterministic invocation log
/// to stderr (empty on a no-change rebuild), and `NO_COLOR` keeps the
/// progress markers plain.
#[test]
fn verbose_echoes_invocations_and_no_color_is_honored() {
    let root = scratch("verbose");
    let developer_dir = fake_developer_dir("verbose-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let repo = root.display().to_string();
    let mut env = dev_env(&developer_dir, &root.join("cache"));
    env.insert("NO_COLOR".to_owned(), "1".to_owned());

    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    let code = run_argv_with_output(
        &[
            "hobereau",
            "build",
            "--repo",
            repo.as_str(),
            "--json",
            "--verbose",
        ],
        Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
        Some(&env),
        &mut out,
        &mut err,
    )
    .expect("build runs");
    assert_eq!(code, 0);
    let stdout = String::from_utf8(out).expect("utf8");
    let stderr = String::from_utf8(err).expect("utf8");
    let objects: Vec<&str> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(objects.len(), 1, "one final JSON object on stdout");
    serde_json::from_str::<serde_json::Value>(objects[0]).expect("the object parses");
    assert!(
        stderr.contains("\"argv\""),
        "the verbose log echoes invocation records: {stderr}"
    );
    assert!(stderr.contains("swiftc"), "the compile commands are echoed");

    // No-change rebuild with --verbose: the log is empty (zero
    // invocations), the progress markers stay plain under NO_COLOR.
    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    run_argv_with_output(
        &[
            "hobereau",
            "build",
            "--repo",
            repo.as_str(),
            "--json",
            "--verbose",
        ],
        Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
        Some(&env),
        &mut out,
        &mut err,
    )
    .expect("rebuild runs");
    let stderr = String::from_utf8(err).expect("utf8");
    assert!(
        !stderr.contains("\"argv\""),
        "no invocations, no echoed commands: {stderr}"
    );
    assert!(
        stderr.contains("[ok]"),
        "progress lines still guide: {stderr}"
    );
    assert!(
        !stderr.contains('\u{1b}'),
        "NO_COLOR keeps the markers plain"
    );
}

/// `--dry-run` build emits the plan (the A.11 dry-run contract).
#[test]
fn build_dry_run_emits_the_plan() {
    let root = scratch("dry-run");
    let developer_dir = fake_developer_dir("dry-run-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let repo = root.display().to_string();
    let env = dev_env(&developer_dir, &root.join("cache"));
    let mut out: Vec<u8> = Vec::new();
    let mut err: Vec<u8> = Vec::new();
    let code = run_argv_with_output(
        &[
            "hobereau",
            "build",
            "--repo",
            repo.as_str(),
            "--json",
            "--dry-run",
        ],
        Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
        Some(&env),
        &mut out,
        &mut err,
    )
    .expect("dry-run runs");
    assert_eq!(code, 0);
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8(out).expect("utf8").trim()).expect("one JSON");
    assert_eq!(report["command"], "plan", "a dry-run build plans");
    assert!(!root.join("build").exists(), "the dry-run builds nothing");
}

/// A project with no manifest and no package fails with the HBR-0902
/// orchestration diagnostic (exit 1) — the error path of every command.
#[test]
fn a_bare_directory_fails_with_the_orchestration_diagnostic() {
    let root = scratch("bare");
    let developer_dir = fake_developer_dir("bare-dev");
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);
    let error = pipeline::plan(&pipeline).expect_err("no package, no manifest");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0902");
    assert_eq!(error.exit_code(), 1);
}
