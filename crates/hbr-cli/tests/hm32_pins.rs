//! HM-32 — Release engineering (hbr-cli slice): the A2 version-report pin
//! (`milestones/HM-32.md`). The pin is quoted verbatim in the comment above
//! the test that encodes it (ROADMAP section C.1 step 4).

use hbr_cli::run_argv_with_output;
use hbr_exec::{RealDriver, ToolDriver, ToolRequest};

/// HM-32 A2, quoted verbatim:
/// "hobereau --version --json reports version, git sha and schema versions."
const PIN_A2: &str = "hobereau --version --json reports version, git sha \
and schema versions.";

/// The repository root (the tests run from the crate; the workspace root is
/// two levels up from the manifest's parent).
fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// Captures one argv slice's stdout/stderr through the injectable seam.
fn capture(argv: &[&str]) -> (i32, Vec<u8>, Vec<u8>) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_argv_with_output(argv, None, None, &mut out, &mut err).expect("argv parses");
    (code, out, err)
}

/// The baked git sha is either the 40-hex commit the build resolved or the
/// literal `unknown` (a build without a `.git` directory, e.g. a release
/// tarball). The tests assert the shape, never the value — the value is
/// environment-dependent by design.
fn is_git_sha_or_unknown(value: &str) -> bool {
    value == "unknown" || (value.len() == 40 && value.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A2 — the `--version --json` interaction emits the one-final-JSON object
/// with the release metadata: crate version, baked git sha and the schema
/// versions of the append-only contracts (`JOURNAL_SCHEMA`,
/// `CONFIG_SCHEMA_VERSION`).
#[test]
fn a2_version_json_reports_version_git_sha_and_schema_versions() {
    println!("pin: {PIN_A2}");
    let (code, out, err) = capture(&["hobereau", "--version", "--json"]);
    assert_eq!(code, 0, "version reports exit 0");
    assert!(err.is_empty(), "nothing leaks to stderr");

    let report: serde_json::Value =
        serde_json::from_slice(&out).expect("--version --json prints one JSON object");
    assert_eq!(
        report["version"],
        env!("CARGO_PKG_VERSION"),
        "the report carries the crate version"
    );
    let git_sha = report["git_sha"]
        .as_str()
        .expect("the report carries the git sha");
    assert!(
        is_git_sha_or_unknown(git_sha),
        "git sha is the baked commit sha or `unknown`: {git_sha}"
    );
    let schemas = report["schemas"]
        .as_object()
        .expect("the report carries the schema versions");
    assert_eq!(
        schemas["journal"],
        hbr_events::JOURNAL_SCHEMA,
        "the journal schema version is the append-only contract's"
    );
    assert_eq!(
        schemas["config"],
        hbr_model::CONFIG_SCHEMA_VERSION,
        "the config (manifest) schema version is the append-only contract's"
    );
}

/// A2 over the REAL binary: the metadata an installed artifact carries is
/// exercised through `CARGO_BIN_EXE_hobereau` spawned via the `hbr-exec`
/// [`RealDriver`] (HM-07 A1 spawn-seam-clean — no `Command::new` outside
/// the sanctioned seam).
#[test]
fn a2_version_json_over_the_real_binary_matches_the_seam() {
    let bin = std::env::var("CARGO_BIN_EXE_hobereau").expect("the binary target is built");
    let request = ToolRequest::new(
        &[bin.as_str(), "--version", "--json"],
        repo_root(),
        "hm32-version-json",
    );
    let driver = RealDriver::new();
    let response = driver.run(&request).expect("the real binary spawns");
    assert_eq!(response.exit, 0, "version reports exit 0");
    let report: serde_json::Value = serde_json::from_slice(&response.stdout)
        .expect("--version --json prints one JSON object on stdout");
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    let git_sha = report["git_sha"].as_str().expect("git sha");
    assert!(
        is_git_sha_or_unknown(git_sha),
        "the real binary's git sha is the baked commit sha or `unknown`"
    );
    assert_eq!(
        report["schemas"]["journal"],
        hbr_events::JOURNAL_SCHEMA,
        "the journal schema version is the append-only contract's"
    );
    assert_eq!(
        report["schemas"]["config"],
        hbr_model::CONFIG_SCHEMA_VERSION,
        "the config (manifest) schema version is the append-only contract's"
    );
}
