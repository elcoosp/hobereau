//! HM-12 CLI contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pins:
//! - A1: "hobereau build completes the fixture hello app on Linux via
//!   `FakeDriver` with zero real tool invocations."
//! - A2: "A no-change rebuild performs zero tool invocations (journal
//!   proves it)."
//! - A3: "hobereau verify proves cross-root byte identity of the final
//!   binary (R0)."
//! - A4: "Exit codes are 0/1/2 and every command supports --json with one
//!   final JSON object."

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cli::pipeline::Pipeline;
use hbr_cli::{pipeline, run_argv};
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

/// The binary digest JSON for one target out of a build/link summary.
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

/// HM-12 A1: "hobereau build completes the fixture hello app on Linux via
/// `FakeDriver` with zero real tool invocations."
#[test]
fn a1_build_completes_the_fixture_hello_app_via_faketools() {
    let root = scratch("a1");
    let developer_dir = fake_developer_dir("a1-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let summary = pipeline::build(&pipeline).expect("the hello app builds");
    assert_eq!(summary["command"], "build");
    assert_eq!(summary["targets"].as_array().map(Vec::len), Some(1));

    // The final binary and the assembled bundle exist on disk.
    let binary = root.join("build/bin/HelloApp");
    let bundle = root.join("build/HelloApp.app/Contents/Info.plist");
    assert!(
        binary.is_file(),
        "the linked binary exists: {}",
        binary.display()
    );
    assert!(bundle.is_file(), "the bundle Info.plist exists");
    assert!(
        binary_digest(&summary, "HelloApp").len() == 64,
        "the summary carries the binary digest"
    );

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

/// HM-12 A2: "A no-change rebuild performs zero tool invocations (journal
/// proves it)."
#[test]
fn a2_no_change_rebuild_performs_zero_tool_invocations() {
    let root = scratch("a2");
    let developer_dir = fake_developer_dir("a2-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let first = pipeline::build(&pipeline).expect("first build");
    let after_first = fake.invocations().len();
    assert!(after_first > 0, "the first build compiles and links");

    let second = pipeline::build(&pipeline).expect("no-change rebuild");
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

    // The journal proves it: the rebuild's compile/link events are cache
    // hits; no tool-domain action started.
    let journal = second["journal"].as_str().expect("journal path");
    let events: Vec<serde_json::Value> = std::fs::read_to_string(journal)
        .expect("journal read")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("journal line is JSON"))
        .collect();
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "cache_hit" && event["tier"] == "local"),
        "compile actions short-circuit from the CAS: {events:?}"
    );
    assert!(
        events.iter().any(|event| event["kind"] == "cache_hit"
            && event["action_id"]
                .as_str()
                .unwrap_or_default()
                .starts_with("link:")),
        "the link stage short-circuits from the CAS"
    );
    assert!(
        !events.iter().any(|event| event["kind"] == "action_start"
            && matches!(
                event["domain"].as_str(),
                Some("swiftc" | "clang" | "scan" | "link")
            )),
        "no tool-domain action started on the rebuild: {events:?}"
    );
}

/// HM-12 A3: "hobereau verify proves cross-root byte identity of the final
/// binary (R0)." The test is named `r0_*` per the G5 gate (§11).
#[test]
fn r0_verify_proves_cross_root_byte_identity() {
    let developer_dir = fake_developer_dir("r0-dev");
    let fake = driver(&ld_path(&developer_dir));

    // Two independent checkout roots, each with its own cache: identical
    // builds must produce identical final binaries (§6.4).
    let root_a = scratch("r0-root-a");
    let root_b = scratch("r0-root-b");
    install_demo_app(&root_a);
    install_demo_app(&root_b);
    let pipeline_a = pipeline_for(&root_a, &developer_dir, &fake);
    let pipeline_b = pipeline_for(&root_b, &developer_dir, &fake);
    let built_a = pipeline::build(&pipeline_a).expect("root a builds");
    let built_b = pipeline::build(&pipeline_b).expect("root b builds");
    assert_eq!(
        binary_digest(&built_a, "HelloApp"),
        binary_digest(&built_b, "HelloApp"),
        "the same fixture app from two roots yields an identical binary digest (R0)"
    );

    // `hobereau verify` re-runs the build into a scratch root and diffs.
    let report = pipeline::verify(&pipeline_a).expect("verify runs");
    assert_eq!(report["command"], "verify");
    assert_eq!(
        report["reproducible"], true,
        "cross-root identity holds (A3)"
    );
    assert_eq!(
        report["differing"].as_array().map(Vec::len),
        Some(0),
        "no differing targets"
    );
}

/// HM-12 A4: "Exit codes are 0/1/2 and every command supports --json with
/// one final JSON object."
#[test]
fn a4_exit_codes_and_json_per_command() {
    let root = scratch("a4");
    let developer_dir = fake_developer_dir("a4-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    // Exit 0: a successful build through the argv surface, with the §7
    // env contract injected (HBR_DEVELOPER_DIR / HBR_CACHE_DIR).
    let repo = root.display().to_string();
    let env = dev_env(&developer_dir, &root.join("cache"));
    assert_eq!(
        run_argv(
            &["hobereau", "build", "--repo", repo.as_str(), "--json"],
            Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
            Some(&env),
        )
        .expect("run completes"),
        0,
        "a green build exits 0 (A4)"
    );

    // Exit 2: a usage error (unknown subcommand).
    assert_eq!(
        run_argv(&["hobereau", "frobnicate"], None, None).expect("run completes"),
        2,
        "unknown subcommands are usage errors (A4)"
    );
    // Exit 2: an unknown flag value.
    assert_eq!(
        run_argv(
            &[
                "hobereau",
                "build",
                "--repo",
                repo.as_str(),
                "--linker",
                "warp"
            ],
            Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
            None,
        )
        .expect("run completes"),
        2,
        "an unknown --linker value is a usage error (A4)"
    );

    // Exit 1: a failure — no Package.swift and no manifest at all.
    let empty = scratch("a4-empty");
    assert_eq!(
        run_argv(
            &[
                "hobereau",
                "build",
                "--repo",
                empty.display().to_string().as_str()
            ],
            Some(Arc::clone(&fake) as Arc<dyn ToolDriver>),
            None,
        )
        .expect("run completes"),
        1,
        "an unbuilt project exits 1 (A4)"
    );

    // Every command returns ONE final JSON object.
    for value in [
        pipeline::doctor(&pipeline).expect("doctor"),
        pipeline::plan(&pipeline).expect("plan"),
        pipeline::build(&pipeline).expect("build"),
        pipeline::link_cmd(&pipeline).expect("link"),
        pipeline::verify(&pipeline).expect("verify"),
        pipeline::clean(&pipeline).expect("clean"),
    ] {
        assert!(value.is_object(), "one final JSON object per command");
    }
}

/// The doctor is healthy against the fake layout (HM-17 A1 contract at the
/// CLI level): nine named checks, none failing — the warn paths (CLT-only
/// xcode/license, unknown disk space, absent peregrine, host reflink) do
/// not fail the report.
#[test]
fn doctor_reports_per_check_and_exits_zero_when_healthy() {
    let root = scratch("doctor");
    let developer_dir = fake_developer_dir("doctor-dev");
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let report = pipeline::doctor(&pipeline).expect("doctor");
    assert_eq!(report["command"], "doctor");
    let checks = report["checks"].as_array().expect("checks");
    assert_eq!(checks.len(), 9, "the HM-17 nine-check list");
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
            "peregrine"
        ]
    );
    assert!(
        checks.iter().all(|check| check["status"] != "fail"),
        "warn does not fail the report: {checks:?}"
    );
    assert_eq!(report["healthy"], true, "the fake layout is healthy");
}

/// `plan --dry-run` emits deterministic sorted JSON, stable across runs
/// (§5.3, HM-04 A3 at the CLI level).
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
}

/// `clean` removes the per-repo build outputs and `.hobereau` state
/// (§7), never the global cache.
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

/// The resource path the demo app carries (the mutation target of the
/// HM-13 wire-up test).
fn demo_resource(root: &Path) -> std::path::PathBuf {
    root.join("Sources/HelloApp/Assets/carrot.txt")
}

/// HM-13 (docs/ARCHITECTURE.md §13, docs/HM-13-SIGN.md §4): the build
/// pipeline re-seals every assembled bundle — the summary carries the
/// code-signature evidence, and a resource-only mutation re-seals to a
/// different blob while the link digest stays unchanged (no re-link for
/// a resource edit, the HM-11 A3 shape).
#[test]
fn hm13_a_resource_only_mutation_re_seals_the_bundle() {
    let root = scratch("hm13-sign");
    let developer_dir = fake_developer_dir("hm13-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let pipeline = pipeline_for(&root, &developer_dir, &fake);

    let first = pipeline::build(&pipeline).expect("first build");
    let signature = first["targets"][0]["code_signature"]
        .as_object()
        .expect("the build carries re-seal evidence");
    let first_blob = signature["blob_sha256"].as_str().expect("blob digest");
    assert_eq!(signature["mechanism"], "appended");
    assert_eq!(first_blob.len(), 64);
    let first_resources = signature["code_resources_sha256"]
        .as_str()
        .expect("CodeResources digest");
    let invocations_before = fake.invocations().len();

    // The bundle mutation: one resource byte changes, no re-link.
    std::fs::write(demo_resource(&root), b"mutated carrot for HM-13\n").expect("resource mutated");
    let second = pipeline::build(&pipeline).expect("second build");
    let second_signature = second["targets"][0]["code_signature"]
        .as_object()
        .expect("re-seal evidence");
    assert_ne!(
        first_blob,
        second_signature["blob_sha256"]
            .as_str()
            .expect("blob digest"),
        "the mutated bundle re-seals to a different blob (the HM-13 pin)"
    );
    assert_ne!(
        first_resources,
        second_signature["code_resources_sha256"]
            .as_str()
            .expect("CodeResources digest"),
        "CodeResources tracks the mutated resource"
    );
    assert_eq!(
        binary_digest(&first, "HelloApp"),
        binary_digest(&second, "HelloApp"),
        "a resource-only edit re-links nothing (HM-11 A3 at the CLI level)"
    );
    assert_eq!(
        fake.invocations().len(),
        invocations_before,
        "the re-seal is pure Rust: zero tool invocations"
    );

    // The journal carries the sign-domain events (§5.2 domain set).
    let journal = second["journal"].as_str().expect("journal path");
    let events: Vec<serde_json::Value> = std::fs::read_to_string(journal)
        .expect("journal read")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("journal line is JSON"))
        .collect();
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "action_start" && event["domain"] == "sign"),
        "the sign stage journals action_start: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "action_end" && event["domain"] == "sign"),
        "the sign stage journals action_end"
    );
}
