//! HM-123 slices a/b/c — the `cargo xtask security-check` pins (A1 the
//! threat-model matrix, A3 the supply-chain vet coverage, A4 the
//! release-artifact supply wiring).
//!
//! Plan pins, quoted verbatim from `milestones/HM-123.md`:
//!
//! > **A1** "Every untrusted-input entry point in the threat model maps
//! > to a test or fuzz target (matrix check)."
//! > **A3** "cargo-vet audits cover all dependencies or exceptions are
//! > listed with reasons; CI enforces."
//! > **A4** "SECURITY.md defines disclosure and advisory process;
//! > release artifacts carry SBOM and provenance verified in CI."

use std::fs;
use std::path::PathBuf;

use xtask::security;

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// HM-123 A1: "Every untrusted-input entry point in the threat model
/// maps to a test or fuzz target (matrix check)." — the real repository
/// inventory resolves: every entry point carries at least one coverage
/// mapping, every mapped test file exists on disk, every mapped fuzz
/// target exists in `fuzz/manifest.toml`, all five threat-model surfaces
/// from the scope (repo contents, remote cache entries, downloaded
/// binaries, network APIs, env) are covered, and every STRIDE category
/// is from the fixed model.
#[test]
fn a1_matrix_maps_every_entry_point_to_a_test_or_fuzz_target() {
    let root = repo_root();
    let report = security::check(&root).expect("the real inventory passes the matrix check");
    assert!(
        report.entries_checked >= 15,
        "the inventory names the repo's parser, cache, download, network \
         and env entry points: {}",
        report.entries_checked
    );
    for surface in [
        security::Surface::RepoContents,
        security::Surface::RemoteCache,
        security::Surface::DownloadedBinaries,
        security::Surface::NetworkApis,
        security::Surface::Environment,
    ] {
        assert!(
            report.surface_entries(surface) > 0,
            "the scope surface {surface:?} carries at least one entry point"
        );
    }
    assert_eq!(
        report.unresolved_coverage,
        Vec::<String>::new(),
        "every mapping resolves to a real test file or fuzz target"
    );
    assert!(
        report.fuzz_covered > 0 && report.test_covered > 0,
        "the matrix covers both lanes: {} fuzz, {} test",
        report.fuzz_covered,
        report.test_covered
    );
    // HM-123 A3: "cargo-vet audits cover all dependencies or exceptions
    // are listed with reasons; CI enforces." — the full check walks the
    // vet store, so a green report means every lock dependency is
    // audited or exempt-listed with a reason.
    assert!(
        report.vet_exempted + report.vet_audited >= 300,
        "the vet store covers the third-party graph: {} exempted + {} audited",
        report.vet_exempted,
        report.vet_audited
    );
    // HM-123 A4: "SECURITY.md defines disclosure and advisory process;
    // release artifacts carry SBOM and provenance verified in CI." —
    // the full check verified all five release wiring points.
    assert_eq!(report.release_checks, 5, "the release supply wiring holds");
}

/// HM-123 A1 (schema half): an inventory that is not the versioned schema
/// refuses typed — the check cannot silently read a foreign document.
#[test]
fn a1_a_foreign_schema_refuses_typed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let security_dir = dir.path().join("security");
    fs::create_dir_all(&security_dir).expect("security dir");
    fs::write(
        security_dir.join("threat-model.toml"),
        "schema = \"hbr-threat-model-v9\"\n",
    )
    .expect("inventory writes");
    let error = security::check(dir.path()).expect_err("a foreign schema is a refusal");
    match &error {
        xtask::error::XtaskError::Security { check, .. } => {
            assert_eq!(check, "threat-model-schema");
        }
        other => panic!("expected Security, got {other:?}"),
    }
}

/// HM-123 A1 (matrix half): an entry point whose only coverage names a
/// test file that does not exist fails the matrix — the pin's "maps to"
/// is existence-checked, not declared.
#[test]
fn a1_an_entry_point_without_a_real_test_or_fuzz_target_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let security_dir = dir.path().join("security");
    fs::create_dir_all(&security_dir).expect("security dir");
    let fuzz_dir = dir.path().join("fuzz");
    fs::create_dir_all(fuzz_dir.join("corpora/pbxproj")).expect("fuzz dir");
    fs::write(fuzz_dir.join("corpora/pbxproj/seed"), b"seed").expect("seed writes");
    fs::write(
        fuzz_dir.join("manifest.toml"),
        "schema = \"hbr-fuzz-manifest-v1\"\n\n[[target]]\nname = \"pbxproj\"\n\
         crates = [\"hbr-pbxproj\"]\nentries = [\"hbr_pbxproj::parse\"]\n\
         limits_test = \"crates/hbr-pbxproj/tests/hm118_limits.rs\"\n\
         corpora = \"corpora/pbxproj\"\n",
    )
    .expect("manifest writes");
    fs::write(
        security_dir.join("threat-model.toml"),
        r#"schema = "hbr-threat-model-v1"

[[entry]]
name = "imaginary-parser"
surface = "repo_contents"
stride = ["I"]
entry_point = "hbr_imaginary::parse"
coverage = [{ test = "crates/hbr-imaginary/tests/nope.rs" }]

[[entry]]
name = "imaginary-cache"
surface = "remote_cache"
stride = ["T"]
entry_point = "hbr_imaginary::cache"
coverage = [{ test = "crates/hbr-imaginary/tests/nope.rs" }]

[[entry]]
name = "imaginary-download"
surface = "downloaded_binaries"
stride = ["T"]
entry_point = "hbr_imaginary::download"
coverage = [{ test = "crates/hbr-imaginary/tests/nope.rs" }]

[[entry]]
name = "imaginary-api"
surface = "network_apis"
stride = ["T"]
entry_point = "hbr_imaginary::api"
coverage = [{ test = "crates/hbr-imaginary/tests/nope.rs" }]

[[entry]]
name = "imaginary-env"
surface = "environment"
stride = ["I"]
entry_point = "hbr_imaginary::env"
coverage = [{ test = "crates/hbr-imaginary/tests/nope.rs" }]
"#,
    )
    .expect("inventory writes");
    let error = security::check(dir.path()).expect_err("unresolvable coverage fails");
    match &error {
        xtask::error::XtaskError::Security { check, detail } => {
            assert_eq!(check, "matrix");
            assert!(
                detail.contains("hbr-imaginary"),
                "the refusal names the unresolvable mapping: {detail}"
            );
        }
        other => panic!("expected Security, got {other:?}"),
    }
}

/// HM-123 A1 (surface half): a threat model that loses a whole scope
/// surface (here: the env surface) fails — the STRIDE walk must cover
/// every surface the milestone scope names, every session.
#[test]
fn a1_a_missing_scope_surface_fails_the_matrix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let security_dir = dir.path().join("security");
    let fuzz_dir = dir.path().join("fuzz");
    let fuzz_corpora = fuzz_dir.join("corpora");
    fs::create_dir_all(&security_dir).expect("security dir");
    fs::create_dir_all(&fuzz_corpora).expect("corpora dir");
    fs::write(
        security_dir.join("threat-model.toml"),
        INVENTORY_MISSING_ENV_SURFACE,
    )
    .expect("writes");
    // A minimal fuzz manifest so the one fuzz mapping resolves.
    fs::write(
        fuzz_dir.join("manifest.toml"),
        "schema = \"hbr-fuzz-manifest-v1\"\n\n[[target]]\nname = \"pbxproj\"\n\
         crates = [\"hbr-pbxproj\"]\nentries = [\"hbr_pbxproj::parse\"]\n\
         limits_test = \"crates/hbr-pbxproj/tests/hm118_limits.rs\"\n\
         corpora = \"corpora/pbxproj\"\n",
    )
    .expect("manifest writes");
    fs::write(fuzz_corpora.join("pbxproj"), b"seed").expect("seed writes");
    let error = security::check(dir.path()).expect_err("a lost surface fails");
    match &error {
        xtask::error::XtaskError::Security { check, detail } => {
            assert_eq!(check, "surfaces");
            assert!(
                detail.contains("environment"),
                "the refusal names the uncovered surface: {detail}"
            );
        }
        other => panic!("expected Security, got {other:?}"),
    }
}

const INVENTORY_MISSING_ENV_SURFACE: &str = r#"schema = "hbr-threat-model-v1"

[[entry]]
name = "project-pbxproj"
surface = "repo_contents"
stride = ["I"]
entry_point = "hbr_pbxproj::parse"
coverage = [{ test = "crates/hbr-pbxproj/tests/hm118_limits.rs" }]

[[entry]]
name = "cache-pack"
surface = "remote_cache"
stride = ["T"]
entry_point = "hbr_cas::PackStore::open"
coverage = [{ test = "crates/hbr-cas/tests/hm118_limits.rs" }]

[[entry]]
name = "archive-import"
surface = "downloaded_binaries"
stride = ["T"]
entry_point = "hbr_sdk::import_archive"
coverage = [{ test = "crates/hbr-sdk/tests/import.rs" }]

[[entry]]
name = "notary-api"
surface = "network_apis"
stride = ["T"]
entry_point = "hbr_dist::notary::NotaryClient"
coverage = [{ test = "crates/hbr-dist/tests/hm85_pins.rs" }]
"#;

/// HM-123 A3 (reason half): an exemption without a `notes` reason
/// refuses — exceptions are listed WITH reasons.
#[test]
fn a3_an_exemption_without_a_reason_refuses() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("manifest writes");
    fs::write(
        dir.path().join("Cargo.lock"),
        "[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"leftpad-toml\"\nversion = \"1.0.0\"\n",
    )
    .expect("lock writes");
    let vet = dir.path().join("supply-chain");
    fs::create_dir_all(&vet).expect("supply-chain dir");
    fs::write(
        vet.join("config.toml"),
        "[cargo-vet]\nversion = \"0.10\"\n\n\
         [[exemptions.leftpad-toml]]\nversion = \"1.0.0\"\n\
         criteria = \"safe-to-deploy\"\n",
    )
    .expect("vet writes");
    let error = security::vet_coverage(dir.path()).expect_err("the reason-less exempt refuses");
    match &error {
        xtask::error::XtaskError::Security { check, detail } => {
            assert_eq!(check, "vet");
            assert!(
                detail.contains("no `notes` reason"),
                "the refusal names the missing reason: {detail}"
            );
        }
        other => panic!("expected Security, got {other:?}"),
    }
}

/// HM-123 A3 (coverage half): a dependency covered by neither an audit
/// nor an exemption refuses, naming it.
#[test]
fn a3_an_uncovered_dependency_refuses() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("manifest writes");
    fs::write(
        dir.path().join("Cargo.lock"),
        "[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"mystery-box\"\nversion = \"2.0.0\"\n",
    )
    .expect("lock writes");
    let vet = dir.path().join("supply-chain");
    fs::create_dir_all(&vet).expect("supply-chain dir");
    fs::write(vet.join("config.toml"), "").expect("vet writes");
    let error = security::vet_coverage(dir.path()).expect_err("the uncovered dep refuses");
    match &error {
        xtask::error::XtaskError::Security { check, detail } => {
            assert_eq!(check, "vet");
            assert!(
                detail.contains("mystery-box"),
                "the refusal names the uncovered dependency: {detail}"
            );
        }
        other => panic!("expected Security, got {other:?}"),
    }
}

/// HM-123 A3 (positive half): a reasoned exemption covers the
/// dependency, and a first-party audit in audits.toml covers too.
#[test]
fn a3_reasoned_exemptions_and_audits_cover_the_graph() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .expect("manifest writes");
    fs::write(
        dir.path().join("Cargo.lock"),
        "[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"leftpad-toml\"\nversion = \"1.0.0\"\n\n\
         [[package]]\nname = \"audited-crate\"\nversion = \"3.0.0\"\n",
    )
    .expect("lock writes");
    let vet = dir.path().join("supply-chain");
    fs::create_dir_all(&vet).expect("supply-chain dir");
    fs::write(
        vet.join("config.toml"),
        "[cargo-vet]\nversion = \"0.10\"\n\n\
         [[exemptions.leftpad-toml]]\nversion = \"1.0.0\"\n\
         criteria = \"safe-to-deploy\"\n\
         notes = \"reviewed at the crate level; the audit backlog tracks the promotion\"\n",
    )
    .expect("vet writes");
    fs::write(
        vet.join("audits.toml"),
        "[audits]\n\n[[audits.audited-crate]]\nversion = \"3.0.0\"\n\
         criteria = \"safe-to-deploy\"\n",
    )
    .expect("audits write");
    let (exempted, audited) = security::vet_coverage(dir.path()).expect("the store covers");
    assert_eq!(exempted, 1, "the reasoned exemption counts");
    assert_eq!(audited, 1, "the audit counts");
}

/// HM-123 A4 (wiring half): the real release workflow verifies all five
/// points, and a workflow that loses the SBOM step refuses.
#[test]
fn a4_release_supply_wiring_verifies_and_refuses_when_unwired() {
    let root = repo_root();
    let verified = security::release_supply_check(&root).expect("the release wiring holds");
    assert_eq!(
        verified, 5,
        "checksums + sbom + provenance + permission + SECURITY.md"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let workflows = dir.path().join(".github/workflows");
    fs::create_dir_all(&workflows).expect("workflows dir");
    fs::write(
        workflows.join("release.yml"),
        "name: release\non: push\ntags: [v*]\njobs:\n  build:\n    steps: []\n",
    )
    .expect("workflow writes");
    let error =
        security::release_supply_check(dir.path()).expect_err("the unwired release refuses");
    match &error {
        xtask::error::XtaskError::Security { check, detail } => {
            assert_eq!(check, "release");
            assert!(
                detail.contains("SHA256SUMS") || detail.contains("SBOM"),
                "the refusal names the missing wiring: {detail}"
            );
        }
        other => panic!("expected Security, got {other:?}"),
    }
}

/// HM-123 A4 (disclosure half): SECURITY.md defines the disclosure
/// process — the document exists and carries the process sections.
#[test]
fn a4_security_md_defines_the_disclosure_process() {
    let root = repo_root();
    let text = fs::read_to_string(root.join("SECURITY.md")).expect("SECURITY.md reads");
    for section in ["Reporting a vulnerability", "Disclosure", "Supply chain"] {
        assert!(
            text.contains(section),
            "SECURITY.md carries the {section} section"
        );
    }
}
