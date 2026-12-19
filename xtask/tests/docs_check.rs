//! T2 tests for the docs checker (HM-03 acceptance pins A1 and A4, quoted
//! verbatim per the testing-tiers convention).

use std::fs;
use std::path::{Path, PathBuf};

use xtask::docs_check::check;

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// The blake3 digest of `docs/archive/ARCHITECTURE-v1.md` as adopted verbatim
/// by HM-03. The pin demands the archive stays verbatim, so the digest is
/// part of the test.
const GOLDEN_V1_DIGEST: &str = "f052b84f3117ee3ce8651abd7c5cbe27e22d7850c3ec27df15efd6be7ab38b9e";

/// HM-03 A1: "docs/ARCHITECTURE.md describes Architecture v2 and the v1
/// document is preserved verbatim under docs/archive."
#[test]
fn a1_architecture_v2_is_plan_of_record_and_v1_is_archived_verbatim() {
    let root = repo_root();
    let v2 = fs::read_to_string(root.join("docs/ARCHITECTURE.md")).expect("v2 doc exists");
    assert!(
        v2.contains("Architecture v2"),
        "docs/ARCHITECTURE.md states that it describes Architecture v2"
    );

    let v1_path = root.join("docs/archive/ARCHITECTURE-v1.md");
    let v1 = fs::read_to_string(&v1_path).expect("archived v1 doc exists");
    let digest = blake3::hash(v1.as_bytes()).to_hex().to_string();
    assert_eq!(
        digest, GOLDEN_V1_DIGEST,
        "docs/archive/ARCHITECTURE-v1.md must stay verbatim after adoption"
    );
}

/// HM-03 A4: "xtask docs-check fails when a milestone `depends_on`
/// references a higher ID or a missing file." — the higher-ID half.
#[test]
fn a4_higher_id_dependency_fails_docs_check() {
    let root = synthetic_repo("higher-id");
    write_milestone(&root, "HM-03", "depends_on: [HM-04]");
    write_milestone(&root, "HM-04", "depends_on: []");
    let error = check(&root).expect_err("a higher-ID dependency must fail docs-check");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1002");
}

/// HM-03 A4: "xtask docs-check fails when a milestone `depends_on`
/// references a higher ID or a missing file." — the missing-file half.
#[test]
fn a4_missing_dependency_file_fails_docs_check() {
    let root = synthetic_repo("missing-file");
    write_milestone(&root, "HM-03", "depends_on: [HM-99]");
    let error = check(&root).expect_err("a missing dependency file must fail docs-check");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1002");
}

/// The whole real repository passes docs-check (129 milestones, A1 docs).
#[test]
fn real_repository_passes_docs_check() {
    let report = check(&repo_root()).expect("the shipped plan is self-consistent");
    assert_eq!(report.milestones_checked, 129, "HM-01..HM-129 all checked");
    assert_eq!(report.index_rows_parsed, 129, "B.2 has 129 rows");
    assert!(
        report.architecture_v2_present,
        "Architecture v2 doc present"
    );
    assert!(report.archive_v1_present, "archived v1 doc present");
}

/// A milestone whose front matter is missing a C.10 field fails.
#[test]
fn missing_front_matter_key_fails_docs_check() {
    let root = synthetic_repo("missing-key");
    let path = root.join("milestones/HM-02.md");
    let text = fs::read_to_string(&path).expect("fixture exists");
    let stripped = text.replace("status: done\n", "");
    fs::write(&path, stripped).expect("rewrite fixture");
    let error = check(&root).expect_err("a missing C.10 key must fail docs-check");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1001");
}

/// A milestone whose title drifts from the ROADMAP B.2 index row fails.
#[test]
fn index_mismatch_fails_docs_check() {
    let root = synthetic_repo("index-mismatch");
    let path = root.join("milestones/HM-02.md");
    let text = fs::read_to_string(&path).expect("fixture exists");
    fs::write(&path, text.replace("title: \"t2\"", "title: \"drifted\"")).expect("rewrite fixture");
    let error = check(&root).expect_err("an index mismatch must fail docs-check");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1003");
}

// --- synthetic-repo fixtures -------------------------------------------------

/// Builds a minimal valid repository: two milestones, a matching ROADMAP
/// index, and the A1 docs files. `name` keeps parallel tests isolated.
fn synthetic_repo(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("xtask-docs-check-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("milestones")).expect("milestones dir");
    fs::create_dir_all(root.join("docs/archive")).expect("docs dirs");
    fs::write(
        root.join("docs/ARCHITECTURE.md"),
        "# hobereau — Architecture v2\n",
    )
    .expect("v2 doc");
    fs::write(root.join("docs/archive/ARCHITECTURE-v1.md"), "# v1\n").expect("v1 doc");
    fs::write(
        root.join("Cargo.toml"),
        "[workspace.package]\nrust-version = \"1.90\"\n",
    )
    .expect("manifest");
    fs::write(
        root.join("ROADMAP.md"),
        "## B.2 Milestone index\n\
         | ID | Title | Release | Size | Lane | Depends on |\n\
         |---|---|---|---|---|---|\n\
         | [HM-01](milestones/HM-01.md) | t1 | v0.1 | S | Core engine | - |\n\
         | [HM-02](milestones/HM-02.md) | t2 | v0.1 | S | Core engine | HM-01 |\n",
    )
    .expect("roadmap");
    write_milestone(&root, "HM-01", "depends_on: []");
    write_milestone(&root, "HM-02", "depends_on: [HM-01]");
    root
}

fn write_milestone(root: &Path, id: &str, depends_on: &str) {
    let n: u32 = id[3..].parse().expect("fixture id is HM-<number>");
    let body = format!(
        "---\nid: {id}\nkey: {id}\ntitle: \"t{n}\"\nrelease: v0.1\nkind: feature\nsize: S\n\
         status: done\nlane: core\ncrates: [hbr-diag]\ntiers: [T1]\n{depends_on}\n---\n\n# {id}\n"
    );
    fs::write(root.join("milestones").join(format!("{id}.md")), body).expect("milestone fixture");
}
