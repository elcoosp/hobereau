//! HM-128 pin tests — the annual platform-adoption playbook harness.
//! Every test quotes its acceptance pin verbatim in a comment (the
//! testing-tiers convention). The harness rides the real playbook
//! (`docs/playbooks/annual-cycle.md`), the real inventoried data files
//! and the real corpus manifest; the only fake is the SDK version
//! probe, scripted through the same `FakeDriver` seam the canary lane
//! scripts (`xcodebuild -version` — the real tool answers on a macOS
//! host).

use std::fs;
use std::path::{Path, PathBuf};

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use tempfile::tempdir;
use xtask::wwdc::{self, CycleFile, CyclePlan, CycleRow, StampVerdict};

/// HM-128 A1, quoted verbatim:
/// "Executing the playbook produces one PR updating platform tables,
/// preflight rule dates and oracle captures with the corpus green."
const PIN_A1: &str = "Executing the playbook produces one PR updating \
platform tables, preflight rule dates and oracle captures with the corpus \
green.";

/// HM-128 A2, quoted verbatim:
/// "The playbook lists every data file that changes per cycle and a test
/// fails if a listed file is stale relative to the SDK version in use."
const PIN_A2: &str = "The playbook lists every data file that changes \
per cycle and a test fails if a listed file is stale relative to the SDK \
version in use.";

/// The repository root: this test lives at `xtask/tests/`, so the
/// workspace root is one level up from the crate manifest's parent
/// (`xtask` sits at the workspace root, not under `crates/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// A driver whose `xcodebuild -version` answers with the given Xcode
/// version (the scripted-fake shape the canary lane uses on Linux).
fn version_driver(version_line: &str) -> FakeDriver {
    FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-version"],
        ToolResponse::plain(
            0,
            format!("{version_line}\nBuild version 21A5281e\n").into_bytes(),
            Vec::new(),
        ),
    )])
}

/// The probe tmp dir (the driver seam's scratch space).
fn probe_dir() -> PathBuf {
    std::env::temp_dir().join(format!("hm128-wwdc-probe-{}", std::process::id()))
}

/// Recursively copies `src` into `dst` (the self-contained cycle
/// fixture: playbook + inventoried files + the corpus manifest and its
/// one workspace fixture).
fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("destination dir created");
    for entry in fs::read_dir(src).expect("source dir readable") {
        let entry = entry.expect("dir entry readable");
        let to = dst.join(entry.file_name());
        if entry.file_type().expect("file type readable").is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).expect("file copied");
        }
    }
}

/// Builds a self-contained cycle fixture: the real playbook, the real
/// inventoried files, the real corpus manifest and its single workspace
/// fixture (`examples/hello-macos`), all under a temp root. The returned
/// guard keeps the scratch dir alive for the test's duration.
fn cycle_fixture() -> (PathBuf, tempfile::TempDir) {
    let root = repo_root();
    let guard = tempdir().expect("temp root created");
    let fixture = guard.path().join("cycle-fixture");
    // The playbook is a file, copied into the fixture's docs tree.
    let playbook_dst = fixture.join(wwdc::PLAYBOOK_PATH);
    fs::create_dir_all(playbook_dst.parent().expect("playbook parent")).expect("docs dir");
    fs::copy(root.join(wwdc::PLAYBOOK_PATH), &playbook_dst).expect("playbook copied");
    copy_dir(
        &root.join("examples/hello-macos"),
        &fixture.join("examples/hello-macos"),
    );
    for path in [
        "crates/hbr-dist/src/preflight_rules.toml",
        "docs/XCODEBUILD-COMPAT.md",
        "corpus/manifest.toml",
        "crates/hbr-toolchain/src/version_gate.rs",
    ] {
        fs::create_dir_all(fixture.join(path).parent().expect("parent exists"))
            .expect("fixture parent created");
        fs::copy(root.join(path), fixture.join(path)).expect("inventoried file copied");
    }
    (fixture, guard)
}

/// HM-128 A1: the full playbook execution on a self-contained fixture.
/// The SDK in use moves to the next release (Xcode 26.3); the run names
/// the ONE PR — every inventoried file (the platform/tool tables, the
/// preflight rule dates, the corpus tool expectations, the
/// version-gating window) — with the corpus manifest green; applying
/// the PR's stamp raises turns the cycle green.
#[test]
fn hm128_a1_playbook_execution_produces_one_pr() {
    println!("pin: {PIN_A1}");
    let (fixture, _guard) = cycle_fixture();
    let driver = version_driver("Xcode 26.3");
    let plan = wwdc::run(&fixture, &driver, &probe_dir()).expect("the cycle run");
    assert_eq!(
        plan.sdk_in_use,
        (26, 3),
        "the SDK in use is the new release"
    );
    assert!(
        plan.corpus_green,
        "the pinned corpus manifest validates: {}",
        plan.corpus_detail
    );
    assert_eq!(plan.rows.len(), 4, "every inventoried file rides the plan");
    let pr = plan.pr_rows();
    assert_eq!(pr.len(), 4, "the one PR updates every inventoried file");
    assert!(
        pr.iter().any(|row| row
            .file
            .path
            .to_string_lossy()
            .contains("preflight_rules.toml")),
        "the PR updates the preflight rule dates"
    );
    assert!(
        pr.iter().any(|row| row
            .file
            .path
            .to_string_lossy()
            .contains("XCODEBUILD-COMPAT.md")),
        "the PR updates the platform/tool tables"
    );
    let report = plan.render_report_table();
    assert!(
        report.contains("one PR: 4 file(s)"),
        "the report names exactly one PR: {report}"
    );
    assert!(
        wwdc::check(&plan).is_err(),
        "the cycle is due before the PR lands"
    );

    // Applying the PR: every stamp raises to the SDK in use, and the
    // corpus stays green — the playbook execution's end state.
    for path in [
        "crates/hbr-dist/src/preflight_rules.toml",
        "docs/XCODEBUILD-COMPAT.md",
        "corpus/manifest.toml",
        "crates/hbr-toolchain/src/version_gate.rs",
    ] {
        let file = fixture.join(path);
        let text = fs::read_to_string(&file).expect("file readable");
        let updated = text.replace("sdk-stamp: 26.2", "sdk-stamp: 26.3");
        fs::write(&file, updated).expect("stamp raised");
    }
    let adopted = wwdc::run(&fixture, &driver, &probe_dir()).expect("the adopted run");
    assert!(
        adopted.is_green(),
        "the cycle is green after the PR's stamps land"
    );
    assert!(
        adopted
            .render_report_table()
            .contains("one PR: none required"),
        "no further PR is due: {}",
        adopted.render_report_table()
    );
    wwdc::check(&adopted).expect("the adopted cycle passes the gate");
}

/// HM-128 A2, first half: the playbook lists every data file that
/// changes per cycle — the parsed inventory names the preflight rule
/// dates, the xcodebuild compatibility surface, the corpus tool
/// expectations and the code-held version-gating table, and every
/// listed file exists in the repository (playbook rot in either
/// direction fails).
#[test]
fn hm128_a2_playbook_lists_every_per_cycle_data_file() {
    println!("pin: {PIN_A2}");
    let root = repo_root();
    let playbook =
        fs::read_to_string(root.join(wwdc::PLAYBOOK_PATH)).expect("the real playbook reads");
    let inventory = wwdc::parse_inventory(&playbook).expect("the inventory parses");
    let paths: Vec<String> = inventory
        .iter()
        .map(|file| file.path.to_string_lossy().to_string())
        .collect();
    for expected in [
        "crates/hbr-dist/src/preflight_rules.toml",
        "docs/XCODEBUILD-COMPAT.md",
        "corpus/manifest.toml",
        "crates/hbr-toolchain/src/version_gate.rs",
    ] {
        assert!(
            paths.iter().any(|path| path == expected),
            "{expected} is listed"
        );
    }
    for file in &inventory {
        assert!(
            root.join(&file.path).is_file(),
            "{} exists",
            file.path.display()
        );
        assert!(
            !file.role.is_empty(),
            "{} carries a role",
            file.path.display()
        );
    }
}

/// HM-128 A2, second half: a listed file stale relative to the SDK
/// version in use FAILS the check — on the real repository, with the
/// SDK in use moved one minor ahead of the files' `sdk-stamp: 26.2`
/// markers, every inventoried file is reported stale with its stamp
/// named.
#[test]
fn hm128_a2_stale_listed_file_fails_the_check() {
    println!("pin: {PIN_A2}");
    let root = repo_root();
    let driver = version_driver("Xcode 26.3");
    let plan = wwdc::run(&root, &driver, &probe_dir()).expect("the cycle run over the real repo");
    assert!(
        !plan.is_green(),
        "the real repo is stamped for 26.2, not 26.3"
    );
    for row in &plan.rows {
        assert_eq!(
            row.verdict,
            StampVerdict::Stale { stamped: (26, 2) },
            "{} is stale at 26.2",
            row.file.path.display()
        );
    }
    let error = wwdc::check(&plan).expect_err("the staleness gate fails");
    let detail = error.to_string();
    for row in &plan.rows {
        assert!(
            detail.contains(&row.file.path.to_string_lossy().to_string()),
            "the failure names {}: {detail}",
            row.file.path.display()
        );
    }
}

/// The honest fresh verdict: with the SDK in use matching the stamps
/// (Xcode 26.2, the version the files were validated against), the real
/// repository's cycle is green and the gate passes.
#[test]
fn hm128_cycle_green_when_stamps_match_the_sdk_in_use() {
    let root = repo_root();
    let driver = version_driver("Xcode 26.2");
    let plan = wwdc::run(&root, &driver, &probe_dir()).expect("the cycle run");
    assert!(plan.is_green(), "stamps 26.2 == SDK in use 26.2: green");
    assert_eq!(plan.sdk_in_use, (26, 2));
    wwdc::check(&plan).expect("the gate passes");
}

/// The harness refuses to guess: with no scripted answer (the probe
/// cannot run), the run errors as `sdk-in-use` — never a made-up
/// version (the HBR-0318 convention the version probes share).
#[test]
fn hm128_missing_sdk_probe_refuses_honestly() {
    let root = repo_root();
    let driver = FakeDriver::new(Vec::new());
    let error = wwdc::run(&root, &driver, &probe_dir()).expect_err("the probe refuses");
    assert!(
        error
            .to_string()
            .contains("xcodebuild -version could not be run"),
        "the refusal names the probe: {error}"
    );
}

/// An unstamped inventoried file fails the gate: the harness refuses to
/// trust content whose validation provenance is missing (the stamp
/// convention the playbook carries).
#[test]
fn hm128_unstamped_file_fails_the_gate() {
    let (fixture, _guard) = cycle_fixture();
    let file = fixture.join("docs/XCODEBUILD-COMPAT.md");
    let text = fs::read_to_string(&file).expect("file readable");
    let stripped = text
        .lines()
        .filter(|line| !line.contains("sdk-stamp:"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&file, stripped).expect("stamp stripped");
    let driver = version_driver("Xcode 26.2");
    let plan = wwdc::run(&fixture, &driver, &probe_dir()).expect("the run");
    let row = plan
        .rows
        .iter()
        .find(|row| {
            row.file
                .path
                .to_string_lossy()
                .contains("XCODEBUILD-COMPAT.md")
        })
        .expect("the compat row exists");
    assert_eq!(
        row.verdict,
        StampVerdict::Unstamped,
        "the stripped file is unstamped"
    );
    let error = wwdc::check(&plan).expect_err("the gate fails on the unstamped file");
    assert!(
        error.to_string().contains("no parsable sdk-stamp marker"),
        "the failure names the missing stamp: {error}"
    );
}

/// The JSON report carries the versioned schema stamp and every row's
/// verdict (the additive JSON contract).
#[test]
fn hm128_report_json_is_versioned_and_complete() {
    let root = repo_root();
    let driver = version_driver("Xcode 26.3");
    let plan = wwdc::run(&root, &driver, &probe_dir()).expect("the cycle run");
    let json = plan.to_json_value();
    assert_eq!(
        json["schema"],
        wwdc::REPORT_SCHEMA,
        "the schema is versioned"
    );
    assert_eq!(json["sdk_in_use"], "26.3");
    let rows = json["rows"].as_array().expect("rows array");
    assert_eq!(rows.len(), 4, "every inventoried file renders");
    for row in rows {
        assert_eq!(row["verdict"], "stale", "each real file is stale at 26.3");
    }
}

/// Inventory rot is caught in both directions: a listed file that no
/// longer exists fails the run (the fixture's compat file is deleted).
#[test]
fn hm128_deleted_listed_file_fails_the_run() {
    let (fixture, _guard) = cycle_fixture();
    fs::remove_file(fixture.join("docs/XCODEBUILD-COMPAT.md")).expect("file removed");
    let driver = version_driver("Xcode 26.2");
    let error = wwdc::run(&fixture, &driver, &probe_dir()).expect_err("the run refuses");
    assert!(
        error.to_string().contains("XCODEBUILD-COMPAT.md"),
        "the refusal names the missing file: {error}"
    );
}

/// A hand-built plan keeps the gate honest for the corpus leg: a plan
/// with fresh rows but a non-validating corpus manifest fails the gate
/// (the "corpus green" half of A1).
#[test]
fn hm128_corpus_not_green_fails_the_gate() {
    let plan = CyclePlan {
        sdk_in_use: (26, 2),
        sdk_in_use_raw: String::from("Xcode 26.2"),
        rows: vec![CycleRow {
            file: CycleFile {
                path: PathBuf::from("docs/XCODEBUILD-COMPAT.md"),
                role: String::from("the xcodebuild compatibility surface"),
            },
            stamped: Some((26, 2)),
            verdict: StampVerdict::Fresh,
        }],
        corpus_green: false,
        corpus_detail: String::from("entry hello-macos points at a missing fixture"),
    };
    let error = wwdc::check(&plan).expect_err("the gate fails on the corpus leg");
    assert!(
        error
            .to_string()
            .contains("corpus manifest does not validate"),
        "the failure names the corpus leg: {error}"
    );
}
