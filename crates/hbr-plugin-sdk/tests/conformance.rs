//! HM-112 A4 (`milestones/HM-112.md`) over the REAL reference plugins:
//! the Rust `ref_echo` binary (a spawned process through the sanctioned
//! seam) passes every conformance check through the SDK harness; a
//! non-conforming binary fails the report with the honest bytes.
//!
//! The Swift reference source (`examples/swift/ref_plugin.swift`) rides
//! the macOS lane — the Linux session sandbox has no swiftc, so its
//! conformance run is NOT-RUN here by design (never a faked T2 result).

#![deny(missing_docs)]

use std::path::PathBuf;

use hbr_exec::RealDriver;
use hbr_plugin::Capability;
use hbr_plugin_sdk::harness::conformance;
use hbr_plugin_sdk::{HarnessSpec, PluginActionSpec};

/// HM-112 A4 (quoted verbatim from `milestones/HM-112.md`):
///
/// > "Reference plugins pass conformance tests through the SDK harness."
///
/// The Rust reference plugin passes every check: the binary hashes, the
/// `initialize` exchange answers, the protocol version matches, the
/// capability words parse and cover the claims, and the perform
/// round-trip returns exactly the declared outputs.
#[test]
fn a4_reference_plugins_pass_conformance_through_the_sdk_harness() {
    let root = scratch("a4-ref-echo");
    std::fs::create_dir_all(root.join("Sources")).expect("sources dir");
    std::fs::write(root.join("Sources/App.swift"), "import Foundation\n").expect("input");

    let spec = HarnessSpec {
        plugin: "ref-echo".to_owned(),
        binary: PathBuf::from(env!("CARGO_BIN_EXE_ref_echo")),
        capabilities: vec![Capability::Lint],
        actions: vec![PluginActionSpec {
            name: "lint-swift".to_owned(),
            capability: Capability::Lint,
            inputs: vec!["Sources/App.swift".to_owned()],
            outputs: vec!["build/lint-report.json".to_owned()],
        }],
    };

    let driver = RealDriver::new();
    let report = conformance(&spec, &driver, &root);
    assert!(
        report.passed,
        "the reference plugin conforms: {}",
        report.render()
    );
    let names = report
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "binary-present",
            "hello-ok",
            "protocol-version-match",
            "capabilities-declared",
            "perform-roundtrip-lint-swift",
        ],
        "every protocol exchange is one named check"
    );
}

/// The negative half: a binary that does not speak the protocol fails
/// the harness (the report carries the observed bytes, never a pass).
#[test]
fn a4_non_conforming_binary_fails_the_harness() {
    let root = scratch("a4-shell");
    // A plugin that prints garbage instead of the JSON-RPC response.
    let binary = root.join("garbage-plugin.sh");
    std::fs::write(&binary, "#!/bin/sh\necho 'not json at all'\n").expect("binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }

    let spec = HarnessSpec {
        plugin: "garbage".to_owned(),
        binary,
        capabilities: vec![Capability::Lint],
        actions: Vec::new(),
    };
    let driver = RealDriver::new();
    let report = conformance(&spec, &driver, &root);
    assert!(!report.passed, "garbage never conforms");
    let hello = report
        .checks
        .iter()
        .find(|check| check.name == "hello-ok")
        .expect("the hello check runs");
    assert!(
        !hello.passed,
        "the initialize exchange refuses: {}",
        report.render()
    );
}

/// A scratch root for one test (process-unique, never reused).
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hbr-plugin-sdk-a4-{}-{}",
        label,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch root");
    dir
}
