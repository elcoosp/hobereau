//! HM-21 `dump-package` fallback seam tests: the scrubbed-env
//! `ToolDriver` invocation, the typed `PackageDescription` decode and the
//! (digest, fingerprint)-keyed memo (HM-21 A2).
//!
//! Re-pinned from the v1 HM-08 contract: the cache key now carries the
//! toolchain fingerprint, and the declarative-first dispatch lives in
//! `load_manifest` (`tests/hm21_pins.rs`) — these tests pin the dump seam
//! itself.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_swiftpm::{DumpCache, load_package};

/// Any text outside the declarative subset; `load_package` dumps the text
/// as given (the parse-first dispatch is `load_manifest`'s job).
const IMPERATIVE: &str =
    "// swift-tools-version:5.9\n#if os(macOS)\nlet package = Package(name: \"X\")\n#endif\n";

const DUMP_JSON: &str = r#"{"name":"Imperative","platforms":[{"platform":"macos","version":"12.0"}],"products":[],"dependencies":[],"targets":[{"name":"Imperative","type":"executable","dependencies":[]}]}"#;

fn driver() -> FakeDriver {
    FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(0, DUMP_JSON.as_bytes().to_vec(), Vec::new()),
    )])
}

fn scrubbed_env() -> BTreeMap<String, String> {
    hbr_exec::EnvPolicy::from_env(&BTreeMap::new(), Path::new("/tmp/hbr-spm-test-tmp")).scrub()
}

#[test]
fn fallback_drives_dump_package_with_a_scrubbed_env() {
    let driver = driver();
    let manifest = load_package(
        &driver,
        Path::new("/tmp/hbr-spm-test-root"),
        &scrubbed_env(),
        IMPERATIVE,
    )
    .expect("dumped manifest");
    assert_eq!(manifest.name, "Imperative");

    let requests = driver.invocations();
    assert_eq!(requests.len(), 1, "one invocation");
    // The §A.6 whitelist rides the seam: PATH, TMPDIR, LANG=C,
    // ZERO_AR_DATE=1, no inherited environment.
    let expected_keys = ["PATH", "TMPDIR", "LANG", "ZERO_AR_DATE"];
    assert_eq!(
        requests[0].env.len(),
        expected_keys.len(),
        "exactly the whitelist keys"
    );
    assert_eq!(requests[0].env.get("LANG").map(String::as_str), Some("C"));
    assert_eq!(
        requests[0].env.get("ZERO_AR_DATE").map(String::as_str),
        Some("1")
    );
}

// HM-21 A2: "The dump-package result is cached by (manifest digest,
// toolchain fingerprint) and a second load performs zero subprocess
// calls."
#[test]
fn the_cache_memoizes_by_digest_and_fingerprint() {
    let driver = driver();
    let mut cache = DumpCache::new();
    let text = IMPERATIVE;

    let first = cache
        .dump(&driver, Path::new("/tmp/r"), &scrubbed_env(), text, "fp-a")
        .expect("first dump");
    assert_eq!(driver.invocations().len(), 1, "first call invokes the tool");
    let second = cache
        .dump(&driver, Path::new("/tmp/r"), &scrubbed_env(), text, "fp-a")
        .expect("cached");
    assert_eq!(
        driver.invocations().len(),
        1,
        "the same (digest, fingerprint) is a cache hit"
    );
    assert_eq!(first, second, "the cached manifest matches the dumped one");
    assert!(
        cache.contains(text, "fp-a"),
        "contains() reports the memoized pair"
    );

    let other_toolchain = cache
        .dump(&driver, Path::new("/tmp/r"), &scrubbed_env(), text, "fp-b")
        .expect("a different toolchain fingerprint is a miss");
    assert_eq!(
        driver.invocations().len(),
        2,
        "the toolchain fingerprint is part of the key"
    );
    assert_eq!(other_toolchain, first, "same text, same manifest");

    let other_text = cache
        .dump(
            &driver,
            Path::new("/tmp/r"),
            &scrubbed_env(),
            "let package = Package(name: \"Y\")",
            "fp-a",
        )
        .expect("second text");
    assert_eq!(driver.invocations().len(), 3, "a new digest is a miss");
    assert_eq!(other_text.name, "Imperative");
    assert_eq!(cache.len(), 3, "one entry per (digest, fingerprint) pair");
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
    let failing = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(70, Vec::new(), b"error: root manifest not found".to_vec()),
    )]);
    let error = load_package(&failing, Path::new("/tmp/r"), &scrubbed_env(), IMPERATIVE)
        .expect_err("nonzero exit fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0504");
    assert!(
        error.diagnostic().message().contains("70"),
        "the exit code is in the detail: {error:?}"
    );
}

#[test]
fn invalid_dump_output_maps_to_hbr_0505() {
    let broken = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(0, b"not json".to_vec(), Vec::new()),
    )]);
    let error = load_package(&broken, Path::new("/tmp/r"), &scrubbed_env(), IMPERATIVE)
        .expect_err("bad JSON fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0505");

    let missing_name = FakeDriver::new(vec![ScriptStep::new(
        &["swift", "package", "dump-package"],
        ToolResponse::plain(0, br#"{"targets":[]}"#.to_vec(), Vec::new()),
    )]);
    let error = load_package(
        &missing_name,
        Path::new("/tmp/r"),
        &scrubbed_env(),
        IMPERATIVE,
    )
    .expect_err("missing name fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0505");
}
