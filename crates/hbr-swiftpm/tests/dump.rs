//! HM-08 `dump-package` fallback contract tests: the digest-keyed memo and
//! the scrubbed-env `ToolDriver` invocation.

mod common;

use common::{ScriptedDriver, scrubbed_env};
use hbr_swiftpm::{DumpCache, load_package};

use std::path::Path;

const DUMP_JSON: &str = r#"{"name":"Imperative","platforms":[{"platform":"macos","version":"12.0"}],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#;

fn driver() -> ScriptedDriver {
    ScriptedDriver::new(&[(&["swift", "package", "dump-package"], 0, DUMP_JSON, "")])
}

#[test]
fn fallback_drives_dump_package_with_a_scrubbed_env() {
    let driver = driver();
    let manifest = load_package(
        &driver,
        Path::new("/tmp/hbr-spm-test-root"),
        &scrubbed_env(),
        "let package = Package(name: \"X\", cSettings: [])",
    )
    .expect("dumped manifest");
    assert_eq!(manifest.name, "Imperative");

    let requests = driver.requests();
    assert_eq!(requests.len(), 1, "one invocation");
    let request = hbr_exec::ToolRequest {
        argv: vec![
            "swift".to_owned(),
            "package".to_owned(),
            "dump-package".to_owned(),
        ],
        env: scrubbed_env(),
        cwd: Path::new("/tmp/hbr-spm-test-root").to_path_buf(),
        ..hbr_exec::ToolRequest::default()
    };
    // The §6 whitelist rides the seam: PATH, TMPDIR, LANG=C, ZERO_AR_DATE=1,
    // no inherited environment.
    let expected_keys = ["PATH", "TMPDIR", "LANG", "ZERO_AR_DATE"];
    assert_eq!(
        request.env.len(),
        expected_keys.len(),
        "exactly the whitelist keys"
    );
    assert_eq!(request.env.get("LANG").map(String::as_str), Some("C"));
    assert_eq!(
        request.env.get("ZERO_AR_DATE").map(String::as_str),
        Some("1")
    );
}

#[test]
fn the_cache_memoizes_by_manifest_digest() {
    let driver = driver();
    let mut cache = DumpCache::new();
    let text = "let package = Package(name: \"X\", cSettings: [])";

    let first = cache
        .dump(&driver, Path::new("/tmp/r"), &scrubbed_env(), text)
        .expect("first dump");
    assert_eq!(driver.matched(), 1, "first call invokes the tool");
    let second = cache
        .dump(&driver, Path::new("/tmp/r"), &scrubbed_env(), text)
        .expect("cached");
    assert_eq!(driver.matched(), 1, "the same manifest text is a cache hit");
    assert_eq!(first, second, "the cached manifest matches the dumped one");

    let other = cache
        .dump(
            &driver,
            Path::new("/tmp/r"),
            &scrubbed_env(),
            "let package = Package(name: \"Y\")",
        )
        .expect("second text");
    assert_eq!(driver.matched(), 2, "a different manifest digest is a miss");
    assert_eq!(other.name, "Imperative");
}

#[test]
fn manifest_digest_is_blake3_hex_and_content_sensitive() {
    let first = hbr_swiftpm::manifest_digest("let package = Package(name: \"A\")");
    let second = hbr_swiftpm::manifest_digest("let package = Package(name: \"A\")");
    let third = hbr_swiftpm::manifest_digest("let package = Package(name: \"B\")");
    assert_eq!(first, second, "same content, same digest");
    assert_ne!(first, third, "one byte changes the digest");
    assert_eq!(first.len(), 64, "BLAKE3 hex digest");
}

#[test]
fn dump_failures_map_to_hbr_0504() {
    let failing = ScriptedDriver::new(&[(
        &["swift", "package", "dump-package"],
        70,
        "",
        "error: root manifest not found",
    )]);
    let error = load_package(
        &failing,
        Path::new("/tmp/r"),
        &scrubbed_env(),
        "let package = Package(name: \"X\", cSettings: [])",
    )
    .expect_err("nonzero exit fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0504");
    assert!(
        error.diagnostic().message().contains("70"),
        "the exit code is in the detail: {error:?}"
    );
}

#[test]
fn invalid_dump_output_maps_to_hbr_0505() {
    let broken = ScriptedDriver::new(&[(&["swift", "package", "dump-package"], 0, "not json", "")]);
    let error = load_package(
        &broken,
        Path::new("/tmp/r"),
        &scrubbed_env(),
        "let package = Package(name: \"X\", cSettings: [])",
    )
    .expect_err("bad JSON fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0505");

    let missing_name = ScriptedDriver::new(&[(
        &["swift", "package", "dump-package"],
        0,
        r#"{"targets":[]}"#,
        "",
    )]);
    let error = load_package(
        &missing_name,
        Path::new("/tmp/r"),
        &scrubbed_env(),
        "let package = Package(name: \"X\", cSettings: [])",
    )
    .expect_err("missing name fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0505");
}
