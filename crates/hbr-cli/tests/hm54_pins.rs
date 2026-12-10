//! HM-54 pins for the `hbr-cli` surface: A1 (init), quoted verbatim, plus
//! the end-to-end runs of `hobereau init` and `hobereau import-report`
//! over the real argv (A.11 contract: exit codes, human on stderr, one
//! final JSON object on stdout with `--json`).

use std::path::{Path, PathBuf};

use hbr_cli::cli::run_argv_with_output;
use hbr_fixtures::FixtureTree;
use hbr_model::Manifest;

/// A per-test fixture root: a unique temp directory, removed when the
/// guard drops (no wall-clock, no absolute paths in anything keyed).
struct FixtureGuard {
    root: PathBuf,
}

impl FixtureGuard {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("hbr-cli-hm54-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("fixture root");
        FixtureGuard { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// HM-54 A1, quoted verbatim: "init writes a manifest that validates
/// against the schema and never overwrites an existing manifest without
/// --force."
///
/// `hobereau init <pkg>` over a fixture package writes `hobereau.toml`
/// that parses back through the phase-1 schema loader, and the
/// `.gitignore` entries land.
#[test]
fn a1_init_writes_a_schema_valid_manifest_and_the_gitignore_entries() {
    let root = FixtureGuard::new("hm54-init-schema");
    let pkg = root.path("demo");
    FixtureTree::swiftpm_package("DemoPkg")
        .place(&pkg)
        .expect("fixture tree");

    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec!["hobereau", "--json", "init", pkg.to_str().expect("utf8")];
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 0, "init succeeds on a detectable package");

    // The written manifest validates against the phase-1 schema.
    let manifest_path = pkg.join("hobereau.toml");
    let manifest = Manifest::from_path(&manifest_path).expect("schema-valid manifest");
    assert_eq!(manifest.project.name, "DemoPkg");
    assert_eq!(manifest.project.platforms.len(), 1);
    assert_eq!(manifest.project.platforms[0].as_str(), "macos");
    assert_eq!(manifest.project.min_os, "13.0");

    // The .gitignore entries land.
    let gitignore = std::fs::read_to_string(pkg.join(".gitignore")).expect("gitignore written");
    assert!(gitignore.lines().any(|line| line.trim() == "/build"));
    assert!(gitignore.lines().any(|line| line.trim() == "/.hobereau"));

    // The A.11 machine contract: exactly one JSON object on stdout.
    let stdout = String::from_utf8(out).expect("stdout utf8");
    assert_eq!(stdout.lines().count(), 1, "exactly one final JSON object");
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json object");
    assert_eq!(value["schema"], "init-report-v1");
    assert_eq!(value["manifest"], "written");
    assert_eq!(value["detected"][0]["kind"], "swiftpm");
    assert_eq!(value["project_name"], "DemoPkg");
}

/// A1's second half: a pre-existing manifest is never overwritten without
/// `--force` — the command fails (exit 1) and the file is untouched;
/// with `--force` it is overwritten by the generated minimal manifest.
#[test]
fn a1_init_never_overwrites_an_existing_manifest_without_force() {
    let root = FixtureGuard::new("hm54-init-force");
    let pkg = root.path("demo");
    FixtureTree::swiftpm_package("DemoPkg")
        .place(&pkg)
        .expect("fixture tree");

    let manifest_path = pkg.join("hobereau.toml");
    std::fs::write(
        &manifest_path,
        "[project]\nname = \"Authored\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
    )
    .expect("pre-existing manifest");

    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec!["hobereau", "init", pkg.to_str().expect("utf8")];
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 1, "the refusal is a failure, not a usage error");
    let stderr = String::from_utf8(err).expect("stderr utf8");
    assert!(
        stderr.contains("pass --force to overwrite it"),
        "the refusal names the flag: {stderr}"
    );
    // The authored manifest is untouched byte-for-byte.
    let kept = std::fs::read_to_string(&manifest_path).expect("manifest kept");
    assert!(
        kept.contains("Authored"),
        "the authored content survives: {kept}"
    );

    // `--force` overwrites with the generated minimal manifest.
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec!["hobereau", "init", "--force", pkg.to_str().expect("utf8")];
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 0);
    let manifest = Manifest::from_path(&manifest_path).expect("forced manifest is valid");
    assert_eq!(manifest.project.name, "DemoPkg");
}

/// `hobereau init` over an empty directory fails with the no-project
/// diagnostic (`HBR-2905` rides through as the failure message).
#[test]
fn init_over_an_empty_directory_fails_with_the_no_project_diagnostic() {
    let root = FixtureGuard::new("hm54-init-empty");
    let empty = root.path("empty");
    std::fs::create_dir_all(&empty).expect("empty dir");

    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec!["hobereau", "init", empty.to_str().expect("utf8")];
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 1);
    let stderr = String::from_utf8(err).expect("stderr utf8");
    assert!(
        stderr.contains("no SwiftPM package, Xcode project or workspace"),
        "the no-project diagnostic names the input kinds: {stderr}"
    );
}

/// `hobereau import-report` over the checked-in known-unsupported
/// fixture set: exit 0, human output on stderr (without `--json`), the
/// one final JSON object on stdout (with `--json`) carrying the
/// schema-labeled report and the readiness score (A2/A3 end-to-end).
#[test]
fn import_report_runs_end_to_end_over_the_checked_in_fixtures() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/import-report/xcodeproj-signing")
        .canonicalize()
        .expect("fixture exists");

    // Human mode: the rendering rides stderr, nothing on stdout.
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec!["hobereau", "import-report", fixture.to_str().expect("utf8")];
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 0);
    assert!(out.is_empty(), "human mode prints nothing on stdout");
    let stderr = String::from_utf8(err).expect("stderr utf8");
    assert!(
        stderr.contains("import report:"),
        "the human rendering: {stderr}"
    );
    assert!(stderr.contains("HBR-2904"), "the signing finding: {stderr}");
    assert!(
        stderr.contains("readiness: "),
        "the readiness line: {stderr}"
    );

    // Machine mode: exactly one JSON object on stdout.
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = vec![
        "hobereau",
        "--json",
        "import-report",
        fixture.to_str().expect("utf8"),
    ];
    let exit = run_argv_with_output(&argv, None, None, &mut out, &mut err).expect("argv runs");
    assert_eq!(exit, 0);
    let stdout = String::from_utf8(out).expect("stdout utf8");
    assert_eq!(stdout.lines().count(), 1, "exactly one final JSON object");
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json object");
    assert_eq!(value["schema"], "import-report-v1");
    assert_eq!(value["readiness"]["verdict"], "blocked");
    let findings = value["findings"].as_array().expect("findings array");
    assert_eq!(
        findings.len(),
        6,
        "every finding of the fixture is enumerated"
    );
}
