//! HM-30 acceptance pins (`milestones/HM-30.md`), quoted verbatim in the
//! comments above each test (A.12: every pin quoted above its test). The
//! pin lines name `FakeDriver` — the quotes are verbatim, the backticks
//! around the identifier are not part of the pinned text.
//!
//! Plan pins:
//! - A1: "hobereau build completes the fixture hello app on Linux via
//!   `FakeDriver` with zero real tool invocations."
//! - A2: "A no-change rebuild performs zero tool invocations (journal
//!   proves it)."
//! - A3: "Exit codes are 0/1/2 and every command supports --json emitting
//!   exactly one final JSON object."

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cli::pipeline::Pipeline;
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

/// Parses an NDJSON journal into its event objects, in file order.
fn journal_events(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("journal {} is readable: {error}", path.display()))
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("journal line is JSON"))
        .collect()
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

/// HM-30 A1: "hobereau build completes the fixture hello app on Linux via
/// `FakeDriver` with zero real tool invocations."
#[test]
fn a1_build_completes_the_fixture_hello_app_on_linux_via_fakedriver() {
    let root = scratch("hm30-a1");
    let developer_dir = fake_developer_dir("hm30-a1-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let summary = hbr_cli::pipeline::build(&pipeline).expect("the hello app builds");
    assert_eq!(summary["command"], "build");
    assert_eq!(summary["targets"].as_array().map(Vec::len), Some(1));

    // The linked binary and the assembled .app exist on disk (the full
    // `Contents/{MacOS,Resources,Info.plist,PkgInfo}` layout).
    let binary = root.join("build/bin/HelloApp");
    let bundle = root.join("build/HelloApp.app");
    assert!(
        binary.is_file(),
        "the linked binary exists: {}",
        binary.display()
    );
    assert!(bundle.join("Contents/Info.plist").is_file());
    assert!(bundle.join("Contents/PkgInfo").is_file());
    assert!(bundle.join("Contents/MacOS/HelloApp").is_file());
    assert_eq!(binary_digest(&summary, "HelloApp").len(), 64);

    // Every invocation rode the fake tools: bare `swiftc` for compiles and
    // the fake developer dir's `ld` for the link — zero real tools.
    for invocation in fake.invocations() {
        let argv0 = &invocation.argv[0];
        assert!(
            *argv0 == "swiftc" || *argv0 == ld_path(&developer_dir).display().to_string(),
            "unexpected tool: {argv0}"
        );
    }
}

/// HM-30 A2: "A no-change rebuild performs zero tool invocations (journal
/// proves it)."
#[test]
fn a2_no_change_rebuild_performs_zero_tool_invocations_journal_proves_it() {
    let root = scratch("hm30-a2");
    let developer_dir = fake_developer_dir("hm30-a2-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let first = hbr_cli::pipeline::build(&pipeline).expect("first build");
    let after_first = fake.invocations().len();
    assert!(after_first > 0, "the first build compiles and links");

    let second = hbr_cli::pipeline::build(&pipeline).expect("no-change rebuild");
    assert_eq!(
        fake.invocations().len(),
        after_first,
        "the rebuild invokes zero tools (A2)"
    );
    assert_eq!(
        binary_digest(&first, "HelloApp"),
        binary_digest(&second, "HelloApp"),
        "the rebuilt binary is byte-identical"
    );

    // The journal proves it: the FIRST build records every tool invocation
    // through the driver seam (`tool_exec` events), the rebuild records
    // NONE.
    let first_events = journal_events(Path::new(first["journal"].as_str().expect("path")));
    let second_events = journal_events(Path::new(second["journal"].as_str().expect("path")));
    let first_tools = first_events
        .iter()
        .filter(|event| event["kind"] == "tool_exec")
        .count();
    let second_tools = second_events
        .iter()
        .filter(|event| event["kind"] == "tool_exec")
        .count();
    assert!(
        first_tools >= after_first,
        "the first build journals every tool invocation: {first_tools} tool_exec events"
    );
    assert_eq!(
        second_tools, 0,
        "the no-change rebuild journals zero tool invocations: {second_events:?}"
    );
}

/// HM-30 A3: "Exit codes are 0/1/2 and every command supports --json
/// emitting exactly one final JSON object."
#[test]
fn a3_exit_codes_are_0_1_2_and_every_command_supports_json() {
    let root = scratch("hm30-a3");
    let developer_dir = fake_developer_dir("hm30-a3-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let repo = root.display().to_string();
    let env = dev_env(&developer_dir, &root.join("cache"));
    let driver = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    // Every §7 command with --json: exit 0 and exactly one final JSON
    // object on stdout.
    let command_sets: Vec<Vec<&str>> = vec![
        vec!["doctor"],
        vec!["plan"],
        vec!["build"],
        vec!["clean"],
        vec!["cache", "stats"],
        vec!["cache", "gc"],
        vec!["cache", "verify"],
    ];
    for command in &command_sets {
        let mut argv = vec!["hobereau"];
        argv.extend(command.iter().copied());
        argv.extend(["--repo", repo.as_str(), "--json"]);
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = hbr_cli::run_argv_with_output(
            &argv,
            Some(Arc::clone(&driver)),
            Some(&env),
            &mut out,
            &mut err,
        )
        .expect("run completes");
        assert_eq!(code, 0, "{command:?} exits 0");
        let stdout = String::from_utf8(out).expect("stdout is utf-8");
        let objects: Vec<serde_json::Value> = stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str(line)
                    .unwrap_or_else(|error| panic!("{command:?} line is one JSON object: {error}"))
            })
            .collect();
        assert_eq!(
            objects.len(),
            1,
            "{command:?} emits exactly one final JSON object: {stdout:?}"
        );
        assert_eq!(
            objects[0]["command"], command[0],
            "the object names its command"
        );
    }

    // Exit 2: usage errors (unknown subcommand, unknown flag value).
    assert_eq!(
        hbr_cli::run_argv(&["hobereau", "frobnicate"], None, None).expect("run completes"),
        2,
        "unknown subcommands are usage errors"
    );
    assert_eq!(
        hbr_cli::run_argv(
            &["hobereau", "build", "--linker", "warp"],
            Some(Arc::clone(&driver)),
            None
        )
        .expect("run completes"),
        2,
        "an unknown --linker value is a usage error"
    );

    // Exit 1: a failure — no Package.swift and no manifest at all.
    let empty = scratch("hm30-a3-empty");
    assert_eq!(
        hbr_cli::run_argv(
            &[
                "hobereau",
                "build",
                "--repo",
                empty.display().to_string().as_str()
            ],
            Some(Arc::clone(&driver)),
            Some(&env)
        )
        .expect("run completes"),
        1,
        "a failed build exits 1"
    );

    // The real binary (the actual `hobereau` executable, not the
    // in-process surface) parses argv and maps exit codes the same way.
    // The spawn rides the §5.4 seam itself (HM-07 A1: no direct spawns
    // outside hbr-exec) — a `RealDriver` runs the binary.
    let bin = std::env::var("CARGO_BIN_EXE_hobereau").expect("the binary target is built");
    let driver = hbr_exec::RealDriver::new();
    let cwd = root.clone();
    let version = driver
        .run(&hbr_exec::ToolRequest {
            argv: vec![bin.clone(), "--version".to_owned()],
            cwd: cwd.clone(),
            ..hbr_exec::ToolRequest::default()
        })
        .expect("the binary runs");
    assert_eq!(version.exit, 0, "--version exits 0");
    let usage = driver
        .run(&hbr_exec::ToolRequest {
            argv: vec![bin, "frobnicate".to_owned()],
            cwd,
            ..hbr_exec::ToolRequest::default()
        })
        .expect("the binary runs");
    assert_eq!(usage.exit, 2, "usage errors exit 2");
}
