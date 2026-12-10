//! HM-51 CLI pin tests (`milestones/HM-51.md` scope: "hobereau resolve
//! [--update pkg]; builds never resolve implicitly unless
//! --allow-resolve"), quoted verbatim above the tests that encode them.
//! `resolve` is the command that owns the solve; the offline mode makes
//! the CLI lane fully runnable in T2 (zero network: the `FakeDriver`
//! carries no steps at all).

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cli::cli::run_argv_with_output;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};

/// A fresh scratch worktree rooted at `std::env::temp_dir()` (the
/// shared-test convention).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cli-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The scratch package root: one remote dependency declared `from`,
/// with a recorded pin.
fn install_offline_package(root: &Path, pinned_version: &str, pinned_sha: &str) {
    std::fs::write(
        root.join("Package.swift"),
        "// swift-tools-version:5.9\nlet package = Package(\n    name: \"Cli\",\n    \
         dependencies: [\n        .package(url: \
         \"https://github.com/apple/swift-atomics.git\", from: \"1.0.0\"),\n    ],\n    \
         targets: [.target(name: \"Lib\")]\n)\n",
    )
    .expect("write Package.swift");
    let resolved = format!(
        r#"{{"pins": [{{"identity": "swift-atomics", "kind": "remoteSourceControl",
            "location": "https://github.com/apple/swift-atomics.git",
            "state": {{"revision": "{pinned_sha}", "version": "{pinned_version}"}}}}],
            "version": 3}}"#
    );
    std::fs::write(root.join("Package.resolved"), resolved).expect("write Package.resolved");
}

/// The scrubbed env the CLI tests inject (`HOME` for the `~`-expanded
/// config keys).
fn env() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("HOME".to_owned(), "/home/z".to_owned()),
    ])
}

/// Runs one argv slice capturing both streams.
fn run(argv: &[&str], driver: Option<Arc<dyn ToolDriver>>) -> (i32, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let owned: Vec<&str> = argv.to_vec();
    let code = run_argv_with_output(&owned, driver, Some(&env()), &mut out, &mut err)
        .expect("the command parses");
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

/// HM-51 scope: "hobereau resolve [--update pkg]; builds never resolve
/// implicitly unless --allow-resolve." The offline resolve consumes the
/// recorded pins with zero network I/O (no scripted steps: any git
/// invocation fails the test), writes `Package.resolved` v3 and prints
/// the one final JSON object (A.11).
#[test]
fn offline_resolve_consumes_the_pins_and_writes_the_resolved_file() {
    let root = scratch("hm51-offline");
    install_offline_package(&root, "1.1.0", "f000000000000000000000000000000001001000");
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(Vec::new()));
    let root_arg = root.display().to_string();
    let argv = [
        "hobereau",
        "resolve",
        "--offline",
        "--repo",
        &root_arg,
        "--json",
    ];
    let (code, out, err) = run(&argv, Some(driver));
    assert_eq!(code, 0, "offline resolve succeeds: {err}");
    assert!(
        out.contains("\"swift-atomics\"") && out.contains("1.1.0"),
        "the final JSON names the resolved selection: {out}"
    );
    let written =
        std::fs::read_to_string(root.join("Package.resolved")).expect("resolved readable");
    let parsed = hbr_swiftpm::PackageResolved::from_json(&written).expect("re-parses");
    assert_eq!(
        parsed
            .pin_for("swift-atomics")
            .expect("pin")
            .version
            .as_deref(),
        Some("1.1.0"),
        "the written file carries the pinned version"
    );
}

/// `resolve` keeps a valid pin (`SwiftPM` resolve semantics): the same
/// offline run twice is stable, and `--update swift-atomics` re-solves
/// the named identity from the listing (online mode rides the real git
/// seam shapes).
#[test]
fn resolve_keeps_valid_pins_and_update_re_solves() {
    let root = scratch("hm51-update");
    install_offline_package(&root, "1.0.0", "f000000000000000000000000000000001000000");
    // The updated identity re-solves: tags 1.0.0/1.1.0 with the atomics
    // manifest (no further deps) ride the real argv shapes.
    let atomics_manifest = "// swift-tools-version:5.9\nlet package = Package(\n    name: \
        \"Atomics\",\n    targets: [.target(name: \"Lib\")]\n)\n";
    let tags_stdout = "f000000000000000000000000000000001000000\trefs/tags/1.0.0\n\
        f000000000000000000000000000000001001000\trefs/tags/1.1.0\n";
    let steps = vec![
        ScriptStep::new(
            &[
                "git",
                "ls-remote",
                "--tags",
                "https://github.com/apple/swift-atomics.git",
            ],
            ToolResponse::plain(0, tags_stdout, ""),
        ),
        ScriptStep::new(
            &[
                "git",
                "show",
                "f000000000000000000000000000000001000000:Package.swift",
            ],
            ToolResponse::plain(0, atomics_manifest, ""),
        ),
        ScriptStep::new(
            &[
                "git",
                "show",
                "f000000000000000000000000000000001001000:Package.swift",
            ],
            ToolResponse::plain(0, atomics_manifest, ""),
        ),
    ];
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(steps));
    let root_arg = root.display().to_string();
    // Without --update: the valid pin rides untouched (the listing step
    // above would still be scripted but never invoked — zero-invocation
    // proof needs no assertion beyond the outcome).
    let argv = ["hobereau", "resolve", "--repo", &root_arg, "--json"];
    let (code, out, err) = run(&argv, Some(Arc::clone(&driver)));
    assert_eq!(code, 0, "online resolve succeeds: {err}");
    assert!(
        out.contains("1.0.0") && !out.contains("1.1.0"),
        "the valid pin is kept: {out}"
    );
    // With --update: the named identity re-solves to the maximal tag.
    let argv = [
        "hobereau",
        "resolve",
        "--update",
        "swift-atomics",
        "--repo",
        &root_arg,
        "--json",
    ];
    let (code, out, err) = run(&argv, Some(driver));
    assert_eq!(code, 0, "updated resolve succeeds: {err}");
    assert!(
        out.contains("1.1.0"),
        "the updated identity re-solves to the maximal tag: {out}"
    );
    let written =
        std::fs::read_to_string(root.join("Package.resolved")).expect("resolved readable");
    let parsed = hbr_swiftpm::PackageResolved::from_json(&written).expect("re-parses");
    assert_eq!(
        parsed
            .pin_for("swift-atomics")
            .expect("pin")
            .version
            .as_deref(),
        Some("1.1.0"),
        "the updated pin landed in Package.resolved"
    );
}
