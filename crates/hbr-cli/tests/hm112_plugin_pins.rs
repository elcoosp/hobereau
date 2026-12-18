//! HM-112 CLI-surface pins (`milestones/HM-112.md`) over the REAL
//! `hobereau` binary (A.12 T2): the `plugin add <url>@<digest>` and
//! `plugin list` verbs drive the real host — the digest gate, the
//! no-auto-download fence and the append-only manifest write.
//!
//! Plan pins exercised here:
//! - Scope: "declared in hobereau.toml with a pinned digest", "no
//!   auto-download; plugin add url@digest" (the CLI half; the A1/A2/A3
//!   protocol pins live in `crates/hbr-plugin/tests/hm112_pins.rs` and
//!   A4 in `crates/hbr-plugin-sdk/tests/conformance.rs`).

#![deny(missing_docs)]

use std::path::PathBuf;

use hbr_cli::cli::run_argv_with_output;
use hbr_fs::Digest;

/// A scratch root for one test (process-unique, never reused).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cli-hm112-{}-{}", label, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch root");
    dir
}

/// Installs the demo plugin binary and returns its digest hex.
fn install_plugin(root: &std::path::Path) -> String {
    let plugin = root.join("tools/lint-plugin.sh");
    std::fs::create_dir_all(plugin.parent().expect("tools dir")).expect("tools dir");
    std::fs::write(&plugin, "#!/bin/sh\nread -r line\n").expect("plugin body");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
    Digest::of_file(&plugin).expect("plugin hashes").to_hex()
}

/// HM-112 Scope ("plugin add url@digest" + "declared in hobereau.toml
/// with a pinned digest"): the add verb verifies the pin, writes the
/// `[plugins.<name>]` table, and the list verb reads it back as the
/// `plugin-list-v1` document.
#[test]
fn plugin_add_pins_the_digest_and_list_reads_it_back() {
    let root = scratch("add-list");
    let digest = install_plugin(&root);
    std::fs::write(
        root.join("hobereau.toml"),
        "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("manifest");

    let argv = [
        "hobereau",
        "--json",
        "--repo",
        root.to_str().expect("root"),
        "plugin",
        "add",
        &format!("tools/lint-plugin.sh@{digest}"),
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(
        exit,
        0,
        "plugin add exits 0; stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value = serde_json::from_slice(&out).expect("one final JSON object");
    assert_eq!(value["schema"], "plugin-add-v1");
    assert_eq!(value["plugin"], "lint-plugin");
    assert_eq!(value["digest"], digest);

    // The declaration landed in hobereau.toml, the existing bytes
    // untouched.
    let manifest = std::fs::read_to_string(root.join("hobereau.toml")).expect("manifest");
    assert!(
        manifest.starts_with("[project]"),
        "the prior table survives"
    );
    assert!(manifest.contains("[plugins.lint-plugin]"), "{manifest}");
    assert!(manifest.contains(&format!("digest = \"{digest}\"")));

    // The list verb reads the declaration back.
    let argv = [
        "hobereau",
        "--json",
        "--repo",
        root.to_str().expect("root"),
        "plugin",
        "list",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(
        exit,
        0,
        "plugin list exits 0; stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value = serde_json::from_slice(&out).expect("one final JSON object");
    assert_eq!(value["schema"], "plugin-list-v1");
    assert_eq!(value["plugins"][0]["name"], "lint-plugin");
    assert_eq!(value["plugins"][0]["digest"], digest);
    assert_eq!(value["plugins"][0]["capabilities"], serde_json::json!([]));
}

/// HM-112 Scope ("no auto-download"): a remote url refuses typed
/// (`HBR-2205`) — the manifest is never written.
#[test]
fn plugin_add_refuses_remote_url() {
    let root = scratch("remote");
    let digest = install_plugin(&root);
    std::fs::write(
        root.join("hobereau.toml"),
        "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("manifest");

    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("root"),
        "plugin",
        "add",
        &format!("https://plugins.example.com/lint@{digest}"),
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 1, "a remote url refuses");
    let message = String::from_utf8_lossy(&err);
    assert!(
        message.contains("never auto-downloads"),
        "the refusal names the fence: {message}"
    );
    let manifest = std::fs::read_to_string(root.join("hobereau.toml")).expect("manifest");
    assert!(
        !manifest.contains("plugins"),
        "the refused declaration never lands: {manifest}"
    );
}

/// HM-112 A1's trust posture at the pin surface: `plugin add` with a
/// digest that does not match the audited bytes refuses typed
/// (`HBR-2202`) — the pin is only ever a digest of the audited binary.
#[test]
fn plugin_add_refuses_a_lying_digest() {
    let root = scratch("lying");
    let _digest = install_plugin(&root);
    std::fs::write(
        root.join("hobereau.toml"),
        "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("manifest");

    let lying = "9".repeat(64);
    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("root"),
        "plugin",
        "add",
        &format!("tools/lint-plugin.sh@{lying}"),
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 1, "a lying digest refuses");
    let message = String::from_utf8_lossy(&err);
    assert!(
        message.contains("differs from the pinned digest"),
        "the refusal is the typed digest mismatch: {message}"
    );
}

/// A re-declared name refuses (`HBR-2201`): the declaration table is
/// append-only, the existing entry is edited by hand instead.
#[test]
fn plugin_add_refuses_a_duplicate_name() {
    let root = scratch("duplicate");
    let digest = install_plugin(&root);
    std::fs::write(
        root.join("hobereau.toml"),
        "[project]\nname = \"App\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("manifest");
    let argv_digest = format!("tools/lint-plugin.sh@{digest}");
    let repo = root.to_str().expect("root").to_owned();
    let argv = [
        "hobereau",
        "--repo",
        repo.as_str(),
        "plugin",
        "add",
        argv_digest.as_str(),
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("first add");
    assert_eq!(exit, 0, "the first add pins");

    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    let exit2 = run_argv_with_output(&argv, None, None, &mut out2, &mut err2).expect("second add");
    assert_eq!(exit2, 1, "the duplicate refuses");
    let message = String::from_utf8_lossy(&err2);
    assert!(
        message.contains("already declared"),
        "the refusal names the existing declaration: {message}"
    );
}
