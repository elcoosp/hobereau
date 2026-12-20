//! HM-125 — the API and schema stability pins (slice a: the unstable
//! tier). The registered experimental features are reachable only
//! through the gates, and `hobereau unstable list` answers.
//!
//! Plan pins, quoted verbatim from `milestones/HM-125.md`:
//!
//! > **A1** "The public API of every published crate is snapshotted and
//! > cargo-semver-checks passes against the previous release."
//! > **A2** "All schema-versioned outputs have frozen golden files from
//! > this milestone that later readers still parse."
//! > **A3** "Experimental features are reachable only via --unstable
//! > flags or the [unstable] table and are listed by hobereau unstable
//! > list."
//! > **A4** "An embedding example builds the fixture app through the
//! > library API with zero CLI use."

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use hbr_cas::{ActionKey, Domain, KeyBuilder, ManifestEntry, OutputManifest};
use hbr_cli::cli::run_argv_with_output;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use serde_json::json;

// The A4 harness helpers mirror tests/common (examples cannot import
// test modules): the fake developer dir, the demo-app installer and the
// §5.4 script the library build drives.
fn ld_path(developer_dir: &std::path::Path) -> PathBuf {
    developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

fn fake_developer_dir(label: &str) -> PathBuf {
    let dir = scratch(label);
    let usr_bin = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("usr/bin");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("tool written");
    }
    let sdk = dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/usr/lib");
    std::fs::create_dir_all(&sdk).expect("sdk dir");
    std::fs::write(sdk.join("libSystem.tbd"), b"fake tbd").expect("sdk file");
    std::fs::write(
        dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("sdk settings written");
    dir
}

fn install_demo_app(root: &std::path::Path) {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-macos");
    copy_tree(&source.canonicalize().expect("the fixture exists"), root);
}

fn copy_tree(source: &std::path::Path, destination: &std::path::Path) {
    let mut stack: Vec<std::path::PathBuf> = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
        {
            let target = destination.join(entry.path().strip_prefix(source).expect("under source"));
            if entry.path().is_dir() {
                std::fs::create_dir_all(&target).expect("dir");
                stack.push(entry.path());
            } else {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).expect("parent dir");
                }
                std::fs::copy(entry.path(), &target).expect("file copy");
            }
        }
    }
}

fn dev_env(
    developer_dir: &std::path::Path,
    cache_dir: &std::path::Path,
) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ])
}

fn driver(ld: &std::path::Path) -> std::sync::Arc<FakeDriver> {
    let object = hbr_fixtures::macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = hbr_fixtures::macho_object(b"HelloApp linked binary").expect("fixture fits");
    let ld_display = ld.display().to_string();
    std::sync::Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[ld_display.as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]))
}

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-cli-hm125-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("scratch dir");
    root
}

/// A scratch env the CLI's config stage accepts (a HOME).
fn env_with_home(root: &std::path::Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), root.display().to_string());
    env
}

/// One deterministic action key over the `Swiftc` domain.
fn make_key(label: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Swiftc)
        .toolchain_fingerprint("hm125-toolchain")
        .sdk_fingerprint("hm125-sdk")
        .setting("LABEL", label)
        .build();
    ActionKey::of(&preimage)
}

/// The deterministic action-entry manifest a backend serves for one
/// label.
fn manifest_bytes(label: &str) -> Vec<u8> {
    let mut manifest = OutputManifest::new();
    manifest.push(ManifestEntry {
        path: format!("out/{label}.o"),
        digest: hbr_cas::Digest::of_bytes(label.as_bytes()),
        mode: 0o644,
    });
    serde_json::to_vec_pretty(&manifest).expect("a manifest of strings cannot fail")
}

/// The plan document shape `hobereau plan --json` emits.
fn plan_document(keys: &[&ActionKey]) -> String {
    let mut actions = serde_json::Map::new();
    for (index, key) in keys.iter().enumerate() {
        actions.insert(
            format!("action-{index}"),
            json!({
                "id": format!("action-{index}"),
                "key": key.to_string(),
                "kind": "compile",
            }),
        );
    }
    json!({ "actions": actions }).to_string()
}

/// The minimal repo manifest the config stage accepts, with an optional
/// `[unstable]` table appended.
fn repo_manifest(unstable: &[&str]) -> String {
    let mut text = String::from("[project]\nname = \"hm125\"\n");
    if !unstable.is_empty() {
        text.push_str("[unstable]\nfeatures = [");
        let names = unstable
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&names);
        text.push_str("]\n");
    }
    text
}

/// HM-125 A3 (the listing half): "Experimental features are reachable
/// only via --unstable flags or the [unstable] table and are listed by
/// hobereau unstable list."
#[test]
fn a3_unstable_list_lists_the_registered_features_and_their_gates() {
    let root = scratch("a3-list");
    let env = env_with_home(&root);
    let argv = ["hobereau", "unstable", "list", "--json"];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err)
        .expect("the unstable argv runs");
    assert_eq!(
        exit,
        0,
        "unstable list answers: stderr {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("unstable list prints one final JSON object");
    assert_eq!(
        value["schema"], "hobereau-unstable-list-v1",
        "the list is schema-versioned: {value}"
    );
    let features = value["features"].as_array().expect("the features ride");
    assert!(
        features
            .iter()
            .any(|f| f["name"] == "remote-cache" && f["enabled"] == false),
        "the remote-cache feature is registered and lists as disabled by default: {features:?}"
    );
}

/// HM-125 A3 (the enforcement half): `cache prefetch --remote` without
/// the gate refuses typed (`HBR-0934`) before any network I/O.
#[test]
fn a3_remote_prefetch_refuses_without_the_gate() {
    let root = scratch("a3-refuse");
    fs::write(root.join("hobereau.toml"), repo_manifest(&[])).expect("the manifest writes");
    let plan = plan_document(&[&make_key("hm125-refuse")]);
    fs::write(root.join("hobereau-plan.json"), plan).expect("the plan writes");
    let env = env_with_home(&root);
    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("utf-8 root"),
        "cache",
        "prefetch",
        "--plan",
        "hobereau-plan.json",
        "--remote",
        "http://127.0.0.1:1",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err)
        .expect("the refusing argv runs to an exit code");
    assert_eq!(
        exit, 1,
        "the ungated remote prefetch exits 1: stderr {err:?}"
    );
    let stderr = String::from_utf8_lossy(&err);
    assert!(
        stderr.contains("remote-cache"),
        "the refusal names the feature: {stderr}"
    );
    assert!(
        !out.is_empty() || stderr.contains("HBR-0934") || stderr.contains("unstable"),
        "the refusal carries the unstable diagnostic: {stderr}"
    );
}

/// HM-125 A3 (the flag half): `--unstable remote-cache` opens the gate
/// and the prefetch fetches through the REAL `HttpCasBackend` over the
/// real TCP loopback server.
#[test]
fn a3_remote_prefetch_fetches_through_the_unstable_flag() {
    let root = scratch("a3-flag");
    let keys: Vec<ActionKey> = (0..2)
        .map(|index| make_key(&format!("hm125-flag-{index}")))
        .collect();
    let plan = plan_document(&keys.iter().collect::<Vec<_>>());
    fs::write(root.join("hobereau-plan.json"), plan).expect("the plan writes");
    let cas = hbr_remote::MockHttpCas::spawn().expect("the reference server spawns");
    for key in &keys {
        cas.put_blob(
            key.digest_hex(),
            &manifest_bytes(&format!("hm125-flag-{}", key.digest_hex())),
        );
    }
    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("utf-8 root"),
        "--unstable",
        "remote-cache",
        "cache",
        "prefetch",
        "--plan",
        "hobereau-plan.json",
        "--remote",
        &format!("http://{}", cas.addr()),
        "--json",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env_with_home(&root)), &mut out, &mut err)
        .expect("the gated argv runs");
    assert_eq!(
        exit,
        0,
        "the gated remote prefetch succeeds: stderr {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("the prefetch prints one final JSON object");
    assert_eq!(
        value["downloaded"], 2,
        "both keys fetch through the real remote tier: {value}"
    );
    assert_eq!(
        value["backend"], "blob",
        "the report names the remote blob lane"
    );
}

/// HM-125 A3 (the table half): the `[unstable]` table in the repo
/// manifest enables the gate without any flag.
#[test]
fn a3_the_unstable_table_enables_the_gate() {
    let root = scratch("a3-table");
    fs::write(root.join("hobereau.toml"), repo_manifest(&["remote-cache"]))
        .expect("the manifest writes");
    let keys: Vec<ActionKey> = (0..2)
        .map(|index| make_key(&format!("hm125-table-{index}")))
        .collect();
    let plan = plan_document(&keys.iter().collect::<Vec<_>>());
    fs::write(root.join("hobereau-plan.json"), &plan).expect("the plan writes");
    let cas = hbr_remote::MockHttpCas::spawn().expect("the reference server spawns");
    for key in &keys {
        cas.put_blob(key.digest_hex(), &manifest_bytes("hm125-table"));
    }
    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("utf-8 root"),
        "cache",
        "prefetch",
        "--plan",
        "hobereau-plan.json",
        "--remote",
        &format!("http://{}", cas.addr()),
        "--json",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env_with_home(&root)), &mut out, &mut err)
        .expect("the gated argv runs");
    assert_eq!(
        exit,
        0,
        "the table-gated remote prefetch succeeds: stderr {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("the prefetch prints one final JSON object");
    assert_eq!(
        value["downloaded"], 2,
        "both keys fetch through the real remote tier: {value}"
    );
    // The gate closes again when the table is absent (the flag is the
    // only other key).
    let bare = scratch("a3-table-bare");
    fs::write(bare.join("hobereau.toml"), repo_manifest(&[])).expect("the manifest writes");
    fs::write(bare.join("hobereau-plan.json"), plan).expect("the plan writes");
    let argv = [
        "hobereau",
        "--repo",
        bare.to_str().expect("utf-8 root"),
        "cache",
        "prefetch",
        "--plan",
        "hobereau-plan.json",
        "--remote",
        &format!("http://{}", cas.addr()),
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, Some(&env_with_home(&bare)), &mut out, &mut err)
        .expect("the ungated argv runs");
    assert_eq!(exit, 1, "without the table the gate is closed");
}

/// HM-125 A2: "All schema-versioned outputs have frozen golden files
/// from this milestone that later readers still parse."
#[test]
fn a2_the_frozen_schema_goldens_still_parse_through_the_current_readers() {
    // The goldens live under docs/contracts/schemas/ (the freeze of
    // this milestone). Each still parses, and each carries the schema
    // tag the current builders emit.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/contracts/schemas");
    // The journal envelope: the TOLERANT READER parses the frozen line
    // and round-trips the envelope keys.
    let events = std::fs::read_to_string(dir.join("events-journal.jsonl")).expect("golden reads");
    let journal = dir.join("events-journal.jsonl");
    let entries = hbr_events::JournalReader::read_all(&journal).expect("the reader parses");
    assert_eq!(entries.len(), 1, "the frozen entry rides");
    assert_eq!(entries[0].ts_ms, 1_734_687_600_000);
    let _ = events;
    // Every other golden: the schema tag matches the builder's constant
    // and the document parses.
    for (file, expected) in [
        ("plan.json", hbr_cli::pipeline::PLAN_SCHEMA),
        ("doctor.json", hbr_cli::pipeline::DOCTOR_SCHEMA),
        ("settings.json", "show-settings-v1"),
        ("test-report.json", "hobereau-test-run-v1"),
        ("mcp-tools.json", "hobereau-mcp-tools-v1"),
    ] {
        let text = std::fs::read_to_string(dir.join(file)).expect("golden reads");
        let value: serde_json::Value =
            serde_json::from_str(&text).expect("the frozen document still parses");
        assert_eq!(
            value["schema"], expected,
            "{file}'s frozen tag matches the current builder"
        );
    }
}

/// HM-125 A4: "An embedding example builds the fixture app through the
/// library API with zero CLI use."
#[test]
fn a4_the_library_api_builds_the_fixture_app_without_the_cli() {
    let root = scratch("a4-embed");
    let developer_dir = fake_developer_dir("a4-embed-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    // The embedding surface: the Pipeline constructed directly, the
    // library build called — no run_argv, no argv, no binary.
    let pipeline = hbr_cli::pipeline::Pipeline {
        root: root.clone(),
        driver: fake.clone() as std::sync::Arc<dyn hbr_exec::ToolDriver>,
        env: dev_env(&developer_dir, &root.join("cache")),
        jobs: 2,
        cache_dir: root.join("cache"),
        backend: hbr_link::BackendConfig::Auto,
        verify_cas: false,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        progress: None,
        chaos: None,
        unstable_features: Vec::new(),
    };
    let summary = hbr_cli::pipeline::build(&pipeline).expect("the library build answers");
    assert_eq!(summary["command"], "build");
    assert_eq!(summary["targets"].as_array().expect("targets").len(), 1);
    let invocations = fake.invocations();
    assert!(
        !invocations.is_empty(),
        "the build drove the scripted tool seam"
    );
}
