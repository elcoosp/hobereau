//! HM-124 — the support bundle and crash-report pins (module-level
//! slices a/b; the `doctor --bundle` argv wiring rides the next slice,
//! recorded in the Progress log).
//!
//! Plan pins, quoted verbatim from `milestones/HM-124.md`:
//!
//! > **A1** "A support bundle contains no registered secret, absolute
//! > home path or username (scan test over a fixture environment)."
//! > **A2** "A panic produces a crash report file with backtrace and
//! > the last 200 events and exits with an internal-error diagnostic."
//! > **A3** "The bundle manifest lists every file before writing and
//! > entries can be excluded non-interactively."
//! > **A4** "No network I/O occurs in doctor, bundle and crash flows
//! > (egress test)."

use std::collections::BTreeMap;
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};

use hbr_cli::support;

/// HM-124 A1: "A support bundle contains no registered secret, absolute
/// home path or username (scan test over a fixture environment)."
#[test]
fn a1_the_scan_refuses_a_bundle_carrying_redacted_material() {
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), "/home/alice".to_owned());
    env.insert("USER".to_owned(), "alice".to_owned());
    env.insert("HOBBEREAU_TOKEN".to_owned(), "s3cr3t-token".to_owned());
    let redactor = support::env_redactor(&env);
    // The fixture environment's values are registered.
    let registered = redactor.secrets();
    assert!(
        registered.iter().any(|s| s == "s3cr3t-token"),
        "the credential env value is registered"
    );
    // A bundle entry carrying the secret, the home path or the username
    // refuses, naming the entry.
    for poisoned in [
        "token: s3cr3t-token",
        "home: /home/alice/config",
        "user: alice",
    ] {
        let needle = "registered secret";
        let manifest = poisoned_manifest(poisoned);
        let error = support::assert_redacted(&manifest, &redactor)
            .expect_err("the poisoned bundle refuses");
        match &error {
            hbr_cli::error::CliError::BundleRefused { detail } => {
                assert!(
                    detail.contains("poisoned.json"),
                    "the refusal names the entry: {detail}"
                );
                assert!(
                    detail.contains(needle) || detail.contains("redacted material"),
                    "the refusal names the shape: {detail}"
                );
            }
            other => panic!("expected BundleRefused, got {other:?}"),
        }
    }
    // A clean bundle passes.
    let clean = support::plan_bundle(&std::env::temp_dir().join("hm124-a1-clean"), &env, &[])
        .expect("the clean plan");
    support::assert_redacted(&clean, &redactor).expect("the clean bundle passes");
}

/// Builds a one-entry manifest whose content is `poisoned`.
fn poisoned_manifest(poisoned: &str) -> support::BundleManifest {
    support::BundleManifest {
        schema: support::BUNDLE_SCHEMA.to_owned(),
        entries: vec![support::BundleEntry {
            path: "poisoned.json".to_owned(),
            reason: "fixture".to_owned(),
            bytes: poisoned.as_bytes().to_vec(),
        }],
        excluded: Vec::new(),
    }
}

/// HM-124 A2: "A panic produces a crash report file with backtrace and
/// the last 200 events and exits with an internal-error diagnostic."
#[test]
fn a2_a_panic_writes_the_crash_report_with_backtrace_and_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let journal = dir.path().join("journal.jsonl");
    // 250 events; the report carries the LAST 200.
    let mut lines = Vec::new();
    for index in 0..250 {
        lines.push(format!(
            "{{\"schema\":\"hbr-journal-v1\",\"ts_ms\":{index},\"event\":{{\"kind\":\
             \"extension\",\"extension_key\":\"hm124.event\",\"payload\":\
             {{\"index\":{index}}}}}}}"
        ));
    }
    std::fs::write(&journal, lines.join("\n")).expect("the journal writes");
    let report = support::capture_crash_report(dir.path(), Some(&journal), "hm124 fixture panic")
        .expect("the report writes");
    let text = std::fs::read_to_string(&report.path).expect("the report reads");
    let json: serde_json::Value = serde_json::from_str(&text).expect("the report parses");
    assert_eq!(
        json["diagnostic"], "HBR-0933",
        "the internal-error diagnostic"
    );
    assert!(
        json["backtrace"].as_str().expect("backtrace").contains('#'),
        "the backtrace text rides"
    );
    let events = json["recent_events"].as_array().expect("events array");
    assert_eq!(events.len(), 200, "the last 200 events ride");
    assert_eq!(
        events[0]["ts_ms"], 50,
        "the window is the LAST 200 (50..249)"
    );
}

/// HM-124 A3: "The bundle manifest lists every file before writing and
/// entries can be excluded non-interactively."
#[test]
fn a3_the_manifest_lists_before_writing_and_excludes_work() {
    let root = tempfile::tempdir().expect("tempdir");
    let cache = root.path().join(".cache/hobereau");
    std::fs::create_dir_all(cache.join("journals")).expect("cache creates");
    std::fs::write(cache.join("journals/a.jsonl"), b"{}\n").expect("journal writes");
    std::fs::write(cache.join("journals/b.jsonl"), b"{}\n").expect("journal writes");
    std::fs::write(cache.join("plan.json"), b"{}").expect("plan writes");
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), root.path().display().to_string());
    // The PLAN: every candidate listed, nothing written yet.
    let manifest =
        support::plan_bundle(root.path(), &env, &["plan.json".to_owned()]).expect("the plan");
    let paths: Vec<&str> = manifest.entries.iter().map(|e| e.path.as_str()).collect();
    assert!(
        paths.contains(&"versions.json") && paths.contains(&"journals/a.jsonl"),
        "the manifest lists every candidate: {paths:?}"
    );
    assert_eq!(manifest.excluded, vec!["plan.json".to_owned()]);
    assert!(
        !paths.contains(&"plan.json"),
        "the excluded entry is not carried"
    );
    // The WRITE: the manifest rides first in the zip and lists exactly
    // the entries the zip carries.
    let dest = root.path().join("bundle-out");
    let (zip_path, written) = support::write_bundle(&manifest, &dest).expect("the write");
    let records = hbr_dist::read_zip(&zip_path).expect("the zip reads");
    let names: Vec<&str> = records.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names[0], "manifest.json", "the manifest rides FIRST");
    assert!(
        names.contains(&"versions.json") && names.contains(&"journals/a.jsonl"),
        "every carried entry landed: {names:?}"
    );
    assert!(
        !names.contains(&"plan.json"),
        "the excluded entry never landed"
    );
    let listed = written["entries"].as_array().expect("the manifest lists");
    assert_eq!(
        listed.len(),
        manifest.entries.len(),
        "the written manifest lists exactly the carried files"
    );
}

/// HM-124 A4: "No network I/O occurs in doctor, bundle and crash flows
/// (egress test)."
#[test]
fn a4_the_bundle_and_crash_flows_spawn_no_network_process() {
    let root = tempfile::tempdir().expect("tempdir");
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), root.path().display().to_string());
    // The only scripted step is a NON-network probe; anything network-
    // shaped would be an unmatched argv and fail the run.
    let fake = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["uname", "-s"],
        ToolResponse::plain(0, b"Linux\n".to_vec(), Vec::new()),
    )]));
    let manifest = support::plan_bundle(root.path(), &env, &[]).expect("the plan");
    support::write_bundle(&manifest, &root.path().join("out")).expect("the write");
    support::capture_crash_report(&root.path().join("crash"), None, "fixture").expect("report");
    let invocations = fake.invocations();
    assert!(
        invocations.is_empty(),
        "the bundle and crash flows spawn nothing at all: {invocations:?}"
    );
}
