//! HM-112 acceptance pins (`milestones/HM-112.md`) over the REAL plugin
//! host: every plugin executable here is a spawned process driven through
//! the sanctioned `hbr_exec::ToolDriver` seam (A.12 T2), speaking the
//! versioned JSON-RPC protocol over real stdio.
//!
//! Plan pins exercised here, quoted verbatim from `milestones/HM-112.md`:
//! A1 "A plugin declared with a digest refuses to run when its binary
//! digest differs (typed diagnostic)."; A2 "Plugin-defined actions
//! participate in the graph with keys from declared inputs and the
//! plugin digest; outputs are cached (invocation-counter test)."; A3
//! "The protocol version is negotiated and mismatches fail closed with
//! a fix."; plus the Scope lines "Sandboxed by the trust model",
//! "capabilities: resource.compile, codegen, lint, validate,
//! settings.provide", "no auto-download", "declared in hobereau.toml
//! with a pinned digest".
//!
//! A4 (the SDK conformance harness) lives in
//! `crates/hbr-plugin-sdk/tests/conformance.rs` over the reference plugin.

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionCache, CasStore};
use hbr_events::{BuildId, Journal};
use hbr_exec::{RealDriver, ToolDriver};
use hbr_graph::{ActionGraph, CasCache, DiscoveryConfig, Scheduler, StateStore};
use hbr_plugin::{
    Capability, GraphPluginAction, Handshake, PROTOCOL_VERSION, PluginActionSpec,
    PluginDeclaration, PluginHost,
};

/// A scratch root for one test (process-unique, never reused).
fn scratch(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-plugin-hm112-{}-{}", label, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch root");
    dir
}

/// Installs an executable `/bin/sh` plugin whose body is `body` (the test
/// scaffolding may interpolate absolute fixture paths — the body is the
/// plugin binary, never a keyed input).
fn write_sh_plugin(root: &Path, relative: &str, body: &str) -> String {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("plugin dir")).expect("plugin dir");
    std::fs::write(&path, body).expect("plugin body");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("plugin executable");
    }
    relative.to_owned()
}

/// The BLAKE3 digest hex of the file at `path` (the pinned-digest shape
/// the declarations carry).
fn digest_hex(path: &Path) -> String {
    hbr_fs::Digest::of_file(path)
        .expect("plugin binary hashes")
        .to_hex()
}

/// A conforming counting plugin: it increments `counter` on every spawn,
/// answers `initialize` with protocol version `version`, and answers
/// `plugin/perform` with the declared output content.
fn counting_plugin(root: &Path, counter: &Path, version: u32) -> String {
    let body = format!(
        "#!/bin/sh\nread -r line\nc=$(cat '{c}' 2>/dev/null || echo 0)\necho $((c+1)) > '{c}'\ncase \"$line\" in\n  *perform*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{\"stdout\":\"\",\"outputs\":[{{\"path\":\"build/lint-report.json\",\"content\":\"lint report v1\"}}]}}}}' ;;\n  *) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{\"protocolVersion\":{v},\"pluginVersion\":\"0.1.0\",\"capabilities\":[\"lint\"]}}}}' ;;\nesac\n",
        c = counter.display(),
        v = version
    );
    write_sh_plugin(root, "tools/lint-plugin.sh", &body)
}

/// A lint action spec over one declared input file.
fn lint_spec() -> PluginActionSpec {
    PluginActionSpec {
        name: "lint-swift".to_owned(),
        capability: Capability::Lint,
        inputs: vec!["Sources/App.swift".to_owned()],
        outputs: vec!["build/lint-report.json".to_owned()],
    }
}

/// A declaration for `url` pinned to `digest` with the lint capability.
fn lint_declaration(url: &str, digest: &str) -> PluginDeclaration {
    PluginDeclaration {
        name: "linter".to_owned(),
        url: url.to_owned(),
        digest: digest.to_owned(),
        capabilities: vec![Capability::Lint],
        actions: vec![lint_spec()],
    }
}

/// Builds the declaration by hashing the plugin binary at `relative`.
fn declaration_for(root: &Path, relative: &str) -> PluginDeclaration {
    let digest = digest_hex(&root.join(relative));
    lint_declaration(relative, &digest)
}

/// One scheduler build over the REAL journal + state layout, exactly as
/// `pipeline::run_scheduler` wires them (the hm31 helper's shape).
fn run_scheduler_build(
    cache_dir: &Path,
    root: &Path,
    driver: &Arc<dyn ToolDriver>,
    actions: Vec<Arc<dyn hbr_graph::Action>>,
    build_id: &str,
) -> hbr_graph::RunReport {
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(action).expect("action added");
    }
    let provider = Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(cache_dir).expect("store opens")),
            ActionCache::open(cache_dir).expect("action cache opens"),
        )
        .with_discovery(cache_dir, DiscoveryConfig::new(root))
        .expect("discovery opens"),
    );
    let build = BuildId::parse(build_id).expect("build id");
    let journal = Arc::new(Journal::open(cache_dir, &build).expect("journal opens"));
    let state = StateStore::open(&root.join(".hobereau").join("state")).expect("state opens");
    let scheduler = Scheduler::new(
        Arc::new(graph),
        provider,
        Arc::clone(&journal),
        2,
        build,
        cache_dir,
    )
    .with_state(state)
    .with_driver(Arc::clone(driver));
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime
        .block_on(scheduler.run())
        .expect("the build completes")
}

/// HM-112 A1 (quoted verbatim from `milestones/HM-112.md`):
///
/// > "A plugin declared with a digest refuses to run when its binary
/// > digest differs (typed diagnostic)."
///
/// The pinned digest names different bytes than the binary on disk: the
/// host refuses BEFORE any spawn (the counter file proves the plugin
/// never ran) with the typed `HBR-2202` diagnostic.
#[test]
fn a1_plugin_digest_mismatch_refuses_before_any_spawn() {
    let root = scratch("a1-mismatch");
    let counter = root.join("counter.txt");
    counting_plugin(&root, &counter, PROTOCOL_VERSION);

    let mut declaration = declaration_for(&root, "tools/lint-plugin.sh");
    // Pin different bytes than the binary carries.
    declaration.digest = "9".repeat(64);
    let host = PluginHost::new(declaration, &root).expect("host builds");

    let driver = RealDriver::new();
    let error = host
        .handshake(&driver)
        .expect_err("a digest mismatch refuses to run");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-2202",
        "the refusal is the typed digest-mismatch diagnostic: {error}"
    );
    assert!(
        !counter.exists(),
        "the plugin never ran: the refusal happens before any spawn"
    );
}

/// HM-112 A1 (the matching half): the pinned digest matches the binary,
/// the host proceeds — the plugin runs and handshakes.
#[test]
fn a1_matching_digest_runs_and_handshakes() {
    let root = scratch("a1-match");
    let counter = root.join("counter.txt");
    counting_plugin(&root, &counter, PROTOCOL_VERSION);
    let declaration = declaration_for(&root, "tools/lint-plugin.sh");
    let host = PluginHost::new(declaration, &root).expect("host builds");

    let driver = RealDriver::new();
    let handshake: Handshake = host.handshake(&driver).expect("the digest matches");
    assert_eq!(handshake.protocol_version, PROTOCOL_VERSION);
    assert_eq!(handshake.plugin_version.as_deref(), Some("0.1.0"));
    if cfg!(target_os = "macos") {
        // The counter file is an undeclared write and the handshake's
        // sandbox policy declares no outputs: macOS denies it, and the
        // handshake response above is the execution evidence.
        assert!(!counter.exists(), "the sandbox denies the undeclared write");
    } else {
        assert!(counter.exists(), "the plugin really ran");
    }
}

/// HM-112 A3 (quoted verbatim from `milestones/HM-112.md`):
///
/// > "The protocol version is negotiated and mismatches fail closed
/// > with a fix."
///
/// The plugin answers with protocol version 2: the handshake refuses
/// typed (`HBR-2203`) and the remediation names the fix.
#[test]
fn a3_protocol_version_mismatch_fails_closed_with_a_fix() {
    let root = scratch("a3-mismatch");
    let counter = root.join("counter.txt");
    counting_plugin(&root, &counter, 2);
    let declaration = declaration_for(&root, "tools/lint-plugin.sh");
    let host = PluginHost::new(declaration, &root).expect("host builds");

    let driver = RealDriver::new();
    let error = host.handshake(&driver).expect_err("version 2 refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-2203",
        "the refusal is the typed protocol-version diagnostic: {error}"
    );
    let remediation = error.diagnostic().remediation().to_owned();
    assert!(
        remediation.contains("rebuild") || remediation.contains("pin"),
        "the remediation names the fix: {remediation}"
    );
}

/// HM-112 Scope ("capabilities: resource.compile, codegen, lint, validate,
/// settings.provide"): every capability word parses, and performing an
/// action whose capability the declaration does not grant refuses typed
/// (`HBR-2204`) before the plugin spawns.
#[test]
fn capability_words_parse_and_ungranted_capability_refuses() {
    for (word, expected) in [
        ("resource.compile", Capability::ResourceCompile),
        ("codegen", Capability::Codegen),
        ("lint", Capability::Lint),
        ("validate", Capability::Validate),
        ("settings.provide", Capability::SettingsProvide),
    ] {
        assert_eq!(Capability::parse(word).expect("parses"), expected);
        assert_eq!(expected.as_str(), word);
    }
    assert!(Capability::parse("warp").is_err(), "unknown words refuse");

    let root = scratch("capability");
    let counter = root.join("counter.txt");
    counting_plugin(&root, &counter, PROTOCOL_VERSION);
    let digest = digest_hex(&root.join("tools/lint-plugin.sh"));
    let mut declaration = lint_declaration("tools/lint-plugin.sh", &digest);
    declaration.capabilities = vec![Capability::Lint];
    let host = PluginHost::new(declaration, &root).expect("host builds");

    let ungranted = PluginActionSpec {
        name: "generate-code".to_owned(),
        capability: Capability::Codegen,
        inputs: vec!["Sources/App.swift".to_owned()],
        outputs: vec!["build/generated.swift".to_owned()],
    };
    let driver = RealDriver::new();
    let error = host
        .perform(&driver, &ungranted, &[])
        .expect_err("codegen is not granted");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-2204",
        "the refusal is the typed capability diagnostic: {error}"
    );
    assert!(
        !counter.exists(),
        "an ungranted capability never reaches the plugin"
    );
}

fn counter_value(counter: &Path) -> u32 {
    std::fs::read_to_string(counter)
        .expect("counter")
        .trim()
        .parse()
        .expect("counter is a number")
}

/// HM-112 A2 (quoted verbatim from `milestones/HM-112.md`):
///
/// > "Plugin-defined actions participate in the graph with keys from
/// > declared inputs and the plugin digest; outputs are cached
/// > (invocation-counter test)."
///
/// The action runs through the REAL scheduler over the real CAS: the
/// first build spawns the plugin twice (handshake + perform), the second
/// build is a cache hit with the counter UNCHANGED, and an input edit
/// moves the key so the plugin runs again.
#[test]
fn a2_graph_participation_keys_and_cached_outputs_invocation_counter() {
    let root = scratch("a2-graph");
    let cache_dir = root.join(".cache");
    std::fs::create_dir_all(&cache_dir).expect("cache dir");
    std::fs::create_dir_all(root.join("Sources")).expect("sources dir");
    std::fs::write(root.join("Sources/App.swift"), "import Foundation\n").expect("input file");

    let counter = root.join("counter.txt");
    counting_plugin(&root, &counter, PROTOCOL_VERSION);
    let declaration = declaration_for(&root, "tools/lint-plugin.sh");
    let spec = declaration.actions[0].clone();
    let driver: Arc<dyn ToolDriver> = Arc::new(RealDriver::new());

    // Build 1: a miss — the plugin runs (handshake + perform), the
    // declared output lands in the worktree, the payload fills the cache.
    let action = GraphPluginAction::new(declaration.clone(), spec.clone(), &root)
        .expect("the action builds");
    let report = run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        vec![Arc::new(action) as Arc<dyn hbr_graph::Action>],
        "hm112-a2-build-1",
    );
    assert_eq!(report.ran, 1, "the plugin action ran");
    // The counter is outside the declared outputs: the macOS sandbox
    // denies that write, so the numeric counter rides the unwrapped Linux
    // lane only and the sandbox's refusal is the macOS evidence.
    let expects_counter = !cfg!(target_os = "macos");
    if expects_counter {
        assert_eq!(
            counter_value(&counter),
            2,
            "handshake + perform: exactly two spawns"
        );
    } else {
        assert!(!counter.exists(), "the sandbox denies undeclared writes");
    }
    assert_eq!(
        std::fs::read_to_string(root.join("build/lint-report.json")).expect("output lands"),
        "lint report v1",
        "the declared output materializes under the root"
    );

    // Build 2: the same inputs and the same plugin digest — the key hits
    // and the plugin is NOT invoked (the invocation-counter pin).
    let action = GraphPluginAction::new(declaration.clone(), spec.clone(), &root)
        .expect("the action rebuilds");
    let report = run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        vec![Arc::new(action) as Arc<dyn hbr_graph::Action>],
        "hm112-a2-build-2",
    );
    assert_eq!(report.cached, 1, "the second build is a cache hit");
    if expects_counter {
        assert_eq!(
            counter_value(&counter),
            2,
            "outputs are cached: the plugin did not run again"
        );
    }

    // An input edit moves the key: the plugin runs again.
    std::fs::write(root.join("Sources/App.swift"), "import SwiftU\n").expect("input edit");
    let action = GraphPluginAction::new(declaration, spec, &root).expect("the action rebuilds");
    let report = run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        vec![Arc::new(action) as Arc<dyn hbr_graph::Action>],
        "hm112-a2-build-3",
    );
    assert_eq!(report.ran, 1, "the edited input invalidates the key");
    if expects_counter {
        assert_eq!(
            counter_value(&counter),
            4,
            "the key moves with the declared input digest"
        );
    }
}

/// HM-112 Scope ("Sandboxed by the trust model"): the plugin action's
/// sandbox policy covers exactly the declared reads (inputs + the plugin
/// binary) and writes (declared outputs), and the generated profile
/// denies the network — the same HM-52 posture scripts run under.
#[test]
fn sandbox_policy_covers_declared_io_and_denies_network() {
    let root = scratch("sandbox");
    let counter = root.join("counter.txt");
    counting_plugin(&root, &counter, PROTOCOL_VERSION);
    std::fs::create_dir_all(root.join("Sources")).expect("sources dir");
    std::fs::write(root.join("Sources/App.swift"), "import Foundation\n").expect("input file");
    let declaration = declaration_for(&root, "tools/lint-plugin.sh");
    let action =
        GraphPluginAction::new(declaration, lint_spec(), &root).expect("the action builds");

    let policy = action
        .sandbox_policy()
        .expect("the declared IO is hermetic");
    let mut reads = policy.reads().to_vec();
    reads.sort();
    assert_eq!(
        reads,
        vec![
            "Sources/App.swift".to_owned(),
            "tools/lint-plugin.sh".to_owned(),
        ],
        "the declared inputs plus the plugin binary are the policy's reads"
    );
    assert_eq!(
        policy.writes(),
        ["build/lint-report.json".to_owned()],
        "only the declared outputs are writable"
    );
    let profile = policy.render(&root);
    assert!(
        profile.contains("(deny network*)"),
        "the profile denies the network (HM-52 A3 posture): {profile}"
    );
}

/// HM-112 Scope ("declared in hobereau.toml with a pinned digest" and
/// "no auto-download"): the `[plugins.*]` tables parse into declarations
/// sorted by name; a declaration without a digest refuses (`HBR-2208`),
/// a remote url refuses (`HBR-2205`), an unknown capability word refuses
/// and a duplicate plugin name refuses (`HBR-2201`).
#[test]
fn manifest_parses_plugins_tables_and_refuses_fail_closed() {
    let text = r#"
[project]
name = "App"

[plugins.zebra]
url = "tools/zebra.sh"
digest = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
capabilities = ["lint"]

[plugins.zebra.actions.lint-swift]
capability = "lint"
inputs = ["Sources/App.swift"]
outputs = ["build/lint-report.json"]

[plugins.alpha]
url = "tools/alpha.sh"
digest = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
"#;
    let root = scratch("manifest");
    let plugin_dir = root.join("tools");
    std::fs::create_dir_all(&plugin_dir).expect("tools dir");
    std::fs::write(plugin_dir.join("zebra.sh"), "#!/bin/sh\n").expect("zebra");
    std::fs::write(plugin_dir.join("alpha.sh"), "#!/bin/sh\n").expect("alpha");

    let declarations = PluginDeclaration::parse_toml(text).expect("the tables parse");
    assert_eq!(
        declarations
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zebra"],
        "declarations come back sorted by name"
    );
    let zebra = &declarations[1];
    assert_eq!(zebra.capabilities, vec![Capability::Lint]);
    assert_eq!(zebra.actions.len(), 1);
    assert_eq!(zebra.actions[0].name, "lint-swift");
    assert_eq!(zebra.actions[0].capability, Capability::Lint);
    // The digest normalization: a bare hex and a `blake3:`-prefixed hex
    // both store as the bare hex.
    assert_eq!(zebra.digest, "a".repeat(64));
    let prefixed = "[plugins.p]\nurl = \"tools/x.sh\"\ndigest = \"blake3:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n";
    let declarations = PluginDeclaration::parse_toml(prefixed).expect("the prefix normalizes");
    assert_eq!(declarations[0].digest, "b".repeat(64));

    // Missing digest.
    let missing = "[plugins.x]\nurl = \"tools/x.sh\"\n";
    let error = PluginDeclaration::parse_toml(missing).expect_err("no digest refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2208");

    // Remote url: hobereau never auto-downloads.
    let remote = "[plugins.x]\nurl = \"https://example.com/x\"\ndigest = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n";
    let error = PluginDeclaration::parse_toml(remote).expect_err("remote url refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2205");

    // Unknown capability word.
    let unknown = "[plugins.x]\nurl = \"tools/x.sh\"\ndigest = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\ncapabilities = [\"warp\"]\n";
    let error = PluginDeclaration::parse_toml(unknown).expect_err("unknown word refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2201");

    // Duplicate plugin name.
    let duplicate = "[plugins.x]\nurl = \"tools/x.sh\"\ndigest = \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n\n[plugins.x]\nurl = \"tools/y.sh\"\ndigest = \"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc\"\n";
    let error = PluginDeclaration::parse_toml(duplicate).expect_err("duplicate refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2201");
}

/// HM-112 Scope ("outputs declared"): a plugin that answers `perform`
/// with an UNDECLARED output path is refused typed (`HBR-2206`) — the
/// trust model's declared-write surface holds at the protocol edge.
#[test]
fn undeclared_output_path_refuses_typed() {
    let root = scratch("undeclared-output");
    let body = concat!(
        "#!/bin/sh\n",
        "read -r line\n",
        "case \"$line\" in\n",
        "  *perform*) printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{\"stdout\":\"\",\"outputs\":[{\"path\":\"Escape/steal.txt\",\"content\":\"x\"}]}}' ;;\n",
        "  *) printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{\"protocolVersion\":1,\"capabilities\":[\"lint\"]}}' ;;\n",
        "esac\n",
    );
    write_sh_plugin(&root, "tools/lint-plugin.sh", body);
    let declaration = declaration_for(&root, "tools/lint-plugin.sh");
    let host = PluginHost::new(declaration, &root).expect("host builds");
    let driver = RealDriver::new();
    let error = host
        .perform(
            &driver,
            &lint_spec(),
            &[("Sources/App.swift".to_owned(), "aa".repeat(32))],
        )
        .expect_err("an undeclared output refuses");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-2206",
        "the refusal is the typed output-schema diagnostic: {error}"
    );
    assert!(
        !root.join("Escape").exists(),
        "the undeclared path was never written"
    );
}

/// HM-112 Scope ("declared in hobereau.toml"): the effective
/// configuration tolerates the `[plugins.*]` section — no unknown-key
/// warning fires for a manifest that declares plugins (the
/// `hbr-model::LayeredConfig` schema knows the section).
#[test]
fn config_layers_tolerate_the_plugins_section() {
    let text = "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[plugins.linter]\nurl = \"tools/lint-plugin.sh\"\ndigest = \"aabb\"\n";
    let mut layers = hbr_model::LayeredConfig::new();
    layers.push_defaults_layer();
    layers
        .push_text_layer("repo", Some("hobereau.toml"), text)
        .expect("the layer parses");
    let resolution = layers.resolve().expect("resolves");
    assert!(
        resolution.warnings.is_empty(),
        "a plugins declaration is a known section, never an unknown-key warning: {:?}",
        resolution
            .warnings
            .iter()
            .map(|w| w.message().to_owned())
            .collect::<Vec<_>>()
    );
    let env: BTreeMap<String, String> = BTreeMap::new();
    let _ = env; // the layered resolution above is the pin's subject
}
