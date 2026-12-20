//! HM-33 — macOS CI: pinned corpus and T3 job (`milestones/HM-33.md`).
//! The acceptance pins are quoted verbatim in the comments above the tests
//! that encode them (ROADMAP section C.1 step 4, ARCHITECTURE A.12 testing
//! tiers).
//!
//! The corpus machinery (`xtask::corpus`) is pinned here over the real
//! seams: the checked-in `corpus/manifest.toml` (A2), the session-gate
//! list and the macOS workflow (A1), and the R0-on-the-SwiftPM-sample
//! orchestration (A3) driven through the same `hbr-exec` runner seam the
//! release pipeline uses. The one T3-class test (a real corpus run) is
//! `#[ignore]` behind the `corpus` feature — the macOS workflow runs it,
//! session gates never do (A1).

use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{RealDriver, ToolDriver, ToolRequest, ToolResponse};
use hbr_fixtures::golden_check_str;
use xtask::corpus::{
    self, A1_REFUSAL_REASON, CorpusEntry, DEFAULT_ATTEMPTS, DEFAULT_MANIFEST, LedgerRow,
    MANIFEST_SCHEMA,
};

/// HM-33 A1, quoted verbatim:
/// "The corpus runs only on macOS CI and never on session gates."
const PIN_A1: &str = "The corpus runs only on macOS CI and never on session \
gates.";

/// HM-33 A2, quoted verbatim:
/// "Every corpus entry pins a commit SHA and a tool-version expectation; \
/// unpinned entries fail manifest validation."
const PIN_A2: &str = "Every corpus entry pins a commit SHA and a tool-version \
expectation; unpinned entries fail manifest validation.";

/// HM-33 A3, quoted verbatim:
/// "R0 on the real toolchain for the `SwiftPM` sample passes, or the job \
/// reports the differing artifacts' diff."
const PIN_A3: &str = "R0 on the real toolchain for the SwiftPM sample \
passes, or the job reports the differing artifacts' diff.";

/// The repository root: this test lives at `xtask/tests/`, so the workspace
/// root is one level up from the crate manifest's parent (`xtask` sits at
/// the workspace root, not under `crates/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// A fresh scratch directory rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xtask-hm33-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The scripted runner seam (HM-07 A1): every spawn the corpus run makes is
/// answered here — the host probe, the tool-version recording, the CLI
/// build and the `hobereau verify` invocation — so the T2 pins exercise
/// the real orchestration without a real toolchain (A1: the real run is
/// macOS-CI-only).
struct Script {
    /// The `host:` line the `rustc -vV` probe answers.
    host: &'static str,
    /// The exit code the `hobereau verify` invocation answers with
    /// (`1` = the R0 regression exit, the verdict JSON still prints).
    verify_exit: i32,
    /// The JSON the `hobereau verify` invocation prints on stdout.
    verify_json: &'static str,
}

impl Script {
    /// The macOS host probe answer.
    const MACOS_HOST: &'static str = "aarch64-apple-darwin";
    /// The Linux host probe answer.
    const LINUX_HOST: &'static str = "x86_64-unknown-linux-gnu";
    /// A scripted fake Xcode report (obviously-fake fixture data; the run
    /// records whatever the real `xcodebuild -version` prints on macOS).
    const FAKE_XCODE: &'static str = "Xcode 99.0\nBuild version 99F1000\n";
}

/// The scripted runner over a [`Script`]'s answers (the shape
/// `xtask::release`'s tests use).
fn script_runner(script: &Script) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    let host = script.host;
    let verify_exit = script.verify_exit;
    let verify_json = script.verify_json;
    move |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let argv = &request.argv;
        if argv.len() >= 2 && argv[0] == "rustc" && argv[1] == "-vV" {
            return Ok(ToolResponse::plain(
                0,
                format!("rustc 1.99.1\nhost: {host}\n"),
                "",
            ));
        }
        if argv.first().is_some_and(|program| program == "xcodebuild") {
            return Ok(ToolResponse::plain(0, Script::FAKE_XCODE, ""));
        }
        if argv.len() >= 2 && argv[0] == "cargo" && argv[1] == "build" {
            return Ok(ToolResponse::plain(0, "", ""));
        }
        if argv.len() >= 2 && argv[1] == "verify" {
            return Ok(ToolResponse::plain(verify_exit, verify_json, ""));
        }
        Ok(ToolResponse::plain(0, "", ""))
    }
}

/// The verify verdict the honest scripted run answers with: the `SwiftPM`
/// sample rebuilt at a different root produces identical digests.
const HONEST_VERIFY: &str = concat!(
    r#"{"command":"verify","mirror":"/fake/verify-mirror","copied_inputs":7,"#,
    r#""reproducible":true,"differing":[],"targets":[{"name":"HelloApp","#,
    r#""digest":"1111","mirror_digest":"1111","bundle_digest":"2222","#,
    r#""mirror_bundle_digest":"2222"}]}"#,
);

/// The verify verdict the regressing scripted run answers with: the binary
/// digest differs across the checkout roots (an R0 regression).
const REGRESSING_VERIFY: &str = concat!(
    r#"{"command":"verify","mirror":"/fake/verify-mirror","copied_inputs":7,"#,
    r#""reproducible":false,"differing":["HelloApp"],"targets":[{"name":"HelloApp","#,
    r#""digest":"1111","mirror_digest":"9999","bundle_digest":"2222","#,
    r#""mirror_bundle_digest":"3333"}]}"#,
);

/// HM-33 A1, quoted verbatim (see [`PIN_A1`]): the corpus runs only on
/// macOS CI and never on session gates. The pin is enforced three ways:
/// the session-gate list carries no corpus invocation, the CI workflow
/// runs neither the corpus feature nor `-- --ignored`, and the `corpus
/// run` orchestration refuses on a non-macOS host probe.
#[test]
fn a1_the_corpus_runs_only_on_macos_ci_and_never_on_session_gates() {
    println!("pin: {PIN_A1}");

    // (a) The session gates (the ordered G0-G7 list the gates runner and
    // CI share) carry no corpus invocation and run no ignored tests.
    for gate in xtask::gates::gates("1.90") {
        let line = gate.command_line();
        assert!(
            !line.contains("corpus"),
            "session gate {} must not invoke the corpus: {line}",
            gate.id
        );
        assert!(
            !line.contains("-- --ignored"),
            "session gate {} must not run ignored (T3) tests: {line}",
            gate.id
        );
    }

    // (b) The main CI workflow (the session gate realized) likewise never
    // enables the corpus feature or runs ignored tests.
    let ci = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml"))
        .expect("the CI workflow exists");
    assert!(
        !ci.contains("corpus"),
        "the session-gate CI must not mention the corpus feature"
    );
    assert!(
        !ci.contains("-- --ignored"),
        "the session-gate CI must not run ignored (T3) tests"
    );

    // (c) The corpus run refuses on a non-macOS host probe with the A1
    // reason, before any entry work and without touching the ledger.
    let root = repo_root();
    let ledger = scratch("a1-refused").join("ledger.jsonl");
    let script = Script {
        host: Script::LINUX_HOST,
        verify_exit: 0,
        verify_json: HONEST_VERIFY,
    };
    let verdict = corpus::run(
        &root,
        None,
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut script_runner(&script),
    )
    .expect("the refusal is a verdict, not an error");
    assert!(verdict.refused, "a Linux host refuses the corpus run");
    assert!(!verdict.reproducible, "a refused run claims nothing");
    assert_eq!(verdict.host, Script::LINUX_HOST);
    assert!(verdict.refusal_reason.contains(A1_REFUSAL_REASON));
    assert_eq!(verdict.rows, Vec::<LedgerRow>::new(), "no rows on refusal");
    assert!(
        !ledger.exists(),
        "a refused run never writes the ledger (pin: only on macOS CI)"
    );

    // (d) The macOS corpus job exists, is scheduled nightly, can be
    // dispatched by hand, and runs on macOS runners only.
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/macos.yml"))
        .expect("the HM-33 macOS workflow exists at .github/workflows/macos.yml");
    assert!(
        workflow.contains("schedule:"),
        "the corpus job is scheduled (the nightly T3 run)"
    );
    assert!(
        workflow.contains("cron:"),
        "the corpus job's schedule is a cron expression"
    );
    assert!(
        workflow.contains("workflow_dispatch:"),
        "the corpus job can be dispatched by hand"
    );
    assert!(
        workflow.contains("macos-latest"),
        "the corpus job runs on macOS runners (pin: only on macOS CI)"
    );
    for os in ["ubuntu-latest", "windows-latest"] {
        assert!(
            !workflow.contains(os),
            "the corpus job must not run on {os} (pin: only on macOS CI)"
        );
    }
}

/// The manifest header the fixtures mount their entry under.
fn manifest_header() -> String {
    format!("schema = \"{MANIFEST_SCHEMA}\"\n")
}

/// The unpinned manifest fixtures (label, entry block): every shape the
/// A2 pin refuses — a missing, short or non-hex commit SHA, a missing or
/// empty tool-version expectation, a missing license, a duplicate id and
/// an unknown kind.
fn unpinned_manifest_fixtures() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "missing commit",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/app\"\nlicense = \"MIT\"\ntool_expectation = \"swift >= \
             5.9\"\n",
        ),
        (
            "short commit",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/app\"\ncommit = \"abc1234\"\nlicense = \"MIT\"\
             \ntool_expectation = \"swift >= 5.9\"\n",
        ),
        (
            "non-hex commit",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/app\"\ncommit = \
             \"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz\"\nlicense = \"MIT\"\ntool_expectation = \
             \"swift >= 5.9\"\n",
        ),
        (
            "missing tool expectation",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/app\"\ncommit = \
             \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\n",
        ),
        (
            "empty tool expectation",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/app\"\ncommit = \
             \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
             \ntool_expectation = \"\"\n",
        ),
        (
            "missing license",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/app\"\ncommit = \
             \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\ntool_expectation = \"swift >= \
             5.9\"\n",
        ),
        (
            "duplicate id",
            "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/a\"\ncommit = \
             \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
             \ntool_expectation = \"swift >= 5.9\"\n\n[[entry]]\nid = \"a\"\nkind = \
             \"swiftpm-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/b\"\ncommit = \
             \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\nlicense = \"MIT\"\
             \ntool_expectation = \"swift >= 5.9\"\n",
        ),
        (
            "unknown kind",
            "id = \"a\"\nkind = \"cargo-app\"\nsource = \"external\"\nrepo = \
             \"https://example.invalid/a\"\ncommit = \
             \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
             \ntool_expectation = \"rust >= 1.90\"\n",
        ),
    ]
}

/// A fully pinned entry block the negative fixtures mount under the header.
const PINNED_ENTRY: &str = "id = \"a\"\nkind = \"swiftpm-app\"\nsource = \
\"external\"\nrepo = \"https://example.invalid/a\"\ncommit = \
\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\
\ntool_expectation = \"swift >= 5.9\"\n";

/// HM-33 A2, quoted verbatim (see [`PIN_A2`]): every corpus entry pins a
/// commit SHA and a tool-version expectation; unpinned entries fail
/// manifest validation. The checked-in manifest validates, and every
/// unpinned shape fails with a diagnostic naming the entry.
#[test]
fn a2_every_corpus_entry_pins_a_commit_sha_and_a_tool_version_expectation() {
    println!("pin: {PIN_A2}");

    // The checked-in manifest validates and its entry is fully pinned.
    let root = repo_root();
    let manifest_text =
        std::fs::read_to_string(root.join(DEFAULT_MANIFEST)).expect("the corpus manifest exists");
    let entries = corpus::parse_manifest(&manifest_text).expect("the checked-in manifest pins");
    assert!(
        !entries.is_empty(),
        "the manifest carries at least one corpus entry"
    );
    for entry in &entries {
        assert_eq!(
            entry.commit.len(),
            40,
            "a pinned commit SHA is 40 hex chars"
        );
        assert!(
            entry
                .commit
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "a pinned commit SHA is lowercase hex"
        );
        assert!(
            !entry.tool_expectation.trim().is_empty(),
            "a pinned tool-version expectation is present"
        );
        assert!(!entry.license.trim().is_empty(), "the license is recorded");
    }
    corpus::validate_entries(&entries, &root).expect("the workspace entries exist");

    // Every unpinned shape fails manifest validation.
    let header = manifest_header();
    for (label, entry_text) in unpinned_manifest_fixtures() {
        let text = format!("{header}[[entry]]\n{entry_text}");
        let error = corpus::parse_manifest(&text)
            .expect_err(&format!("unpinned entry ({label}) fails validation"));
        let message = error.diagnostic().message().to_string();
        assert!(
            message.contains('a') && message.contains("corpus/manifest.toml"),
            "the diagnostic names the entry and the manifest: {message}"
        );
    }

    // An unknown source is a refusal (P2: unknown input fails closed), and
    // a workspace entry whose path does not exist fails validation.
    let bad_source = format!("{header}[[entry]]\n{PINNED_ENTRY}")
        .replace("source = \"external\"", "source = \"tarball\"");
    assert!(
        corpus::parse_manifest(&bad_source).is_err(),
        "an unknown source fails validation"
    );
    let ghost: Vec<CorpusEntry> = vec![CorpusEntry {
        id: String::from("ghost"),
        kind: String::from("swiftpm-app"),
        source: String::from("workspace"),
        repo: String::from("examples/does-not-exist"),
        commit: String::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        license: String::from("MIT"),
        tool_expectation: String::from("swift >= 5.9"),
        category: String::from("SwiftPM sample"),
        reference: None,
    }];
    assert!(
        corpus::validate_entries(&ghost, &root).is_err(),
        "a workspace entry without an existing path fails validation"
    );

    // A wrong schema header is a refusal too.
    let wrong_schema = format!("{header}[[entry]]\n{PINNED_ENTRY}")
        .replace(&header, "schema = \"corpus-manifest-v0\"\n");
    assert!(
        corpus::parse_manifest(&wrong_schema).is_err(),
        "a foreign schema version fails validation"
    );
}

/// The sample-only manifest fixture the A3 runs mount (HM-120 expanded the
/// checked-in manifest to the full corpus; the HM-33 A3 pin is about the
/// `SwiftPM` sample's R0 behavior, so the scripted runs ride the sample
/// entry alone — the entry block is the checked-in manifest's verbatim).
fn sample_manifest(root: &Path) -> PathBuf {
    use std::fmt::Write as _;
    let manifest_text =
        std::fs::read_to_string(root.join(DEFAULT_MANIFEST)).expect("the corpus manifest exists");
    let entries = corpus::parse_manifest(&manifest_text).expect("the checked-in manifest pins");
    let sample = entries
        .iter()
        .find(|entry| entry.id == "hello-macos")
        .expect("the SwiftPM sample entry exists");
    let mut text = format!("schema = \"{MANIFEST_SCHEMA}\"\n");
    let _ = write!(
        text,
        "\n[[entry]]\nid = \"{}\"\nkind = \"{}\"\nsource = \"{}\"\nrepo = \"{}\"\ncommit = \
         \"{}\"\nlicense = \"{}\"\ntool_expectation = \"{}\"\ncategory = \"{}\"\n",
        sample.id,
        sample.kind,
        sample.source,
        sample.repo,
        sample.commit,
        sample.license,
        sample.tool_expectation,
        sample.category
    );
    // The reference argv is deliberately NOT copied: the A3 pins count the
    // verify-attempt rows (the recorded retry policy); the timed reference
    // row is HM-120's own pin, tested by the HM-120 suite.
    let path = scratch("a3-manifest").join("manifest.toml");
    std::fs::write(&path, text).expect("the sample manifest writes");
    path
}

/// The honest A3 half (see [`PIN_A3`]): the scripted macOS run passes R0
/// on the first attempt — one passing ledger row, the verify evidence
/// embedded, no diff report.
fn a3_honest_run_records_a_passing_row(root: &Path) {
    let ledger = scratch("a3-honest").join("ledger.jsonl");
    let manifest = sample_manifest(root);
    let script = Script {
        host: Script::MACOS_HOST,
        verify_exit: 0,
        verify_json: HONEST_VERIFY,
    };
    let verdict = corpus::run(
        root,
        Some(&manifest),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut script_runner(&script),
    )
    .expect("the honest run completes");
    assert!(!verdict.refused);
    assert!(verdict.reproducible, "the honest run passes R0");
    assert_eq!(verdict.entries_checked, 1, "the SwiftPM sample runs");
    assert_eq!(verdict.rows.len(), 1, "one ledger row for one attempt");
    assert_eq!(verdict.rows[0].attempt, 1);
    assert!(verdict.rows[0].reproducible);
    // The recorded Xcode identity is the full `xcodebuild -version`
    // output (the risk-table mitigation: the toolchain version rides
    // every result).
    assert_eq!(
        verdict.rows[0].xcode_version,
        "Xcode 99.0\nBuild version 99F1000"
    );
    let entry = &verdict.entries[0];
    assert_eq!(entry.attempt, 1);
    assert_eq!(entry.differing, Vec::<String>::new());
    assert!(
        entry.diff_report.is_empty(),
        "no diff report when R0 passes"
    );
    assert_eq!(
        entry.verify["command"], "verify",
        "the verify evidence is embedded"
    );
    assert!(
        entry.verify["reproducible"].as_bool().unwrap_or(false),
        "the verify verdict rides the evidence"
    );
}

/// The regressing A3 half (see [`PIN_A3`]): the scripted macOS run fails
/// R0; the recorded retry policy runs a second attempt, every attempt
/// gets a ledger row, and the job's differing-artifacts report is
/// written for upload.
fn a3_regressing_run_reports_the_diff(root: &Path) {
    let scratch = scratch("a3-regressing");
    let ledger = scratch.join("ledger.jsonl");
    let manifest = sample_manifest(root);
    let script = Script {
        host: Script::MACOS_HOST,
        verify_exit: 1,
        verify_json: REGRESSING_VERIFY,
    };
    let verdict = corpus::run(
        root,
        Some(&manifest),
        Some(&ledger),
        DEFAULT_ATTEMPTS,
        &mut script_runner(&script),
    )
    .expect("the regressing run completes as a verdict");
    assert!(!verdict.refused);
    assert!(!verdict.reproducible, "the regressing run fails R0");
    assert_eq!(
        verdict.rows.len(),
        DEFAULT_ATTEMPTS,
        "a ledger row per attempt"
    );
    assert_eq!(verdict.rows[0].attempt, 1);
    assert_eq!(verdict.rows[1].attempt, 2);
    assert!(!verdict.rows[0].reproducible && !verdict.rows[1].reproducible);
    let entry = &verdict.entries[0];
    assert_eq!(entry.differing, vec![String::from("HelloApp")]);
    assert_eq!(entry.attempt, 2, "the retry is the recorded second attempt");
    assert!(
        !entry.diff_report.is_empty(),
        "the differing artifacts are reported (pin: or the job reports the diff)"
    );
    let report_path = PathBuf::from(&entry.diff_report);
    let report_text = std::fs::read_to_string(&report_path).expect("the diff report is written");
    let report: serde_json::Value =
        serde_json::from_str(&report_text).expect("the diff report is valid JSON");
    assert_eq!(report["command"], "corpus-diff");
    assert_eq!(report["entry"], "hello-macos");
    assert_eq!(
        report["differing"],
        serde_json::json!(["HelloApp"]),
        "the report names the differing artifacts"
    );
    let artifacts = report["artifacts"]
        .as_array()
        .expect("artifact diffs listed");
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0]["target"], "HelloApp");
    assert_eq!(
        artifacts[0]["root_digest"], "1111",
        "the root artifact digest"
    );
    assert_eq!(
        artifacts[0]["mirror_digest"], "9999",
        "the mirror artifact digest"
    );
    assert_eq!(
        report["verify"]["reproducible"], false,
        "the raw verify evidence rides the report"
    );

    // The ledger file on disk carries exactly the appended rows (NDJSON).
    let rows = corpus::read_ledger(&ledger).expect("the ledger reads back");
    assert_eq!(rows.len(), DEFAULT_ATTEMPTS);
    assert_eq!(rows[0].entry, "hello-macos");
    assert!(!rows[0].reproducible);
}

/// HM-33 A3, quoted verbatim (see [`PIN_A3`]): R0 on the real toolchain
/// for the `SwiftPM` sample passes, or the job reports the differing
/// artifacts' diff — over the scripted runner seam (the real-toolchain
/// execution is macOS-CI-only per A1 and rides the corpus-gated `#[ignore]`
/// test below).
#[test]
fn a3_r0_on_the_real_toolchain_for_the_swiftpm_sample_passes_or_reports_the_diff() {
    println!("pin: {PIN_A3}");
    let root = repo_root();
    a3_honest_run_records_a_passing_row(&root);
    a3_regressing_run_reports_the_diff(&root);
}

/// The claims-ledger stub row is deterministic NDJSON (no wall clock, no
/// absolute paths — P1): the rendered line is golden-pinned and reads
/// back into the same row. HM-65 (`hbr-bench`) owns the real ledger;
/// this stub carries the corpus verdicts until then.
#[test]
fn the_claims_ledger_stub_row_is_deterministic_ndjson() {
    let row = LedgerRow {
        entry: String::from("hello-macos"),
        commit: String::from("a4a233d2e52f0c05a7b308f88b45f1cb48d137e7"),
        host: String::from("aarch64-apple-darwin"),
        xcode_version: String::from("Xcode 99.0\nBuild version 99F1000"),
        attempt: 1,
        reproducible: true,
        differing: Vec::new(),
        claim: String::from("r0-swiftpm-app"),
        seconds: None,
    };
    let line = corpus::ledger_row_json(&row);
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm33_ledger_row_v1.jsonl");
    golden_check_str(&golden, &format!("{line}\n")).expect("the ledger-row golden");
    assert!(
        !line.contains('\n'),
        "one NDJSON line (embedded newlines are escaped)"
    );
    assert!(
        !line.contains(std::env::temp_dir().to_str().unwrap_or("___")),
        "no absolute paths in the ledger row (P1)"
    );
    let scratch = scratch("ledger-roundtrip");
    let ledger = scratch.join("ledger.jsonl");
    let written = corpus::append_ledger(&ledger, &row).expect("the row appends");
    assert_eq!(written, line);
    let rows = corpus::read_ledger(&ledger).expect("the ledger reads back");
    assert_eq!(rows, vec![row], "the row round-trips");
}

/// The macOS workflow realizes the HM-33 scope: the T3 tier (`#[ignore]`
/// tests behind the per-crate `corpus` features) runs, the R0 corpus run
/// carries the recorded retry policy, the runner and Xcode versions are
/// recorded (the risk table's mitigation), the optional pgr build is
/// pinned to a tag, and the ledger and reports are uploaded as artifacts
/// with a job summary.
#[test]
fn the_macos_workflow_runs_the_t3_tier_and_the_corpus_r0_with_the_recorded_retry() {
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/macos.yml"))
        .expect("the HM-33 macOS workflow exists");
    // The T3 tier: every crate's corpus-feature ignored tests.
    assert!(
        workflow.contains("--features xtask/corpus,hbr-link/corpus,hbr-compile/corpus"),
        "the T3 job enables the corpus features"
    );
    assert!(
        workflow.contains("-- --ignored"),
        "the T3 job runs the ignored real-tool tests"
    );
    // The R0 corpus run with the recorded retry policy (one automatic
    // retry: two attempts, a ledger row per attempt).
    assert!(
        workflow.contains("corpus run"),
        "the job drives the corpus run over the real sample"
    );
    assert!(
        workflow.contains("--attempts 2"),
        "the recorded retry policy is explicit in the workflow"
    );
    assert!(
        workflow.contains("corpus validate"),
        "the job validates the manifest before running"
    );
    // The risk mitigation: runner and Xcode versions recorded in results.
    assert!(
        workflow.contains("xcodebuild -version"),
        "the Xcode version is recorded"
    );
    assert!(
        workflow.contains("GITHUB_STEP_SUMMARY"),
        "the job summary carries the result"
    );
    // The optional pgr build is pinned to the recorded peregrine COMMIT
    // SHA (the drift repair: the old `v0.22.0` tag never existed, so the
    // step silently skipped and T3 was ld64-only) and allowed to fail.
    assert!(
        workflow.contains("PGR_SHA: 60f1138bced2a1e8a5e8719f1513ced013d85cc5"),
        "the pgr build is pinned by commit SHA"
    );
    assert!(
        workflow.contains("continue-on-error"),
        "the optional pgr build failing does not fail the corpus job"
    );
    // The ledger and the diff reports upload as artifacts.
    assert!(
        workflow.contains("actions/upload-artifact"),
        "the ledger and reports upload as artifacts"
    );
    assert!(
        workflow.contains("corpus-ledger"),
        "the ledger artifact is named"
    );
}

/// The checked-in manifest pins the real `SwiftPM` sample: the entry points
/// at the in-repo fixture the CLI builds end-to-end, its commit is the
/// workspace commit the sample was last changed at, and the manifest
/// records the retry policy the run implements.
#[test]
fn the_checked_in_manifest_pins_the_real_swiftpm_sample() {
    let root = repo_root();
    let manifest_text =
        std::fs::read_to_string(root.join(DEFAULT_MANIFEST)).expect("the corpus manifest exists");
    assert!(
        manifest_text.contains("retry policy"),
        "the manifest records the retry policy"
    );
    let entries = corpus::parse_manifest(&manifest_text).expect("the manifest validates");
    let sample = entries
        .iter()
        .find(|entry| entry.id == "hello-macos")
        .expect("the SwiftPM sample entry exists");
    assert_eq!(sample.kind, "swiftpm-app", "the sample is a SwiftPM app");
    assert_eq!(
        sample.source, "workspace",
        "the sample lives in this repository"
    );
    assert_eq!(
        sample.repo, "examples/hello-macos",
        "the sample is the in-repo fixture the CLI builds"
    );
    let sample_dir = root.join(&sample.repo);
    assert!(
        sample_dir.join("Package.swift").exists() && sample_dir.join("hobereau.toml").exists(),
        "the sample is a buildable SwiftPM fixture"
    );
    // The pinned commit is the last workspace commit that touched the
    // sample (provenance of the recorded entry); the probe rides the
    // hbr-exec seam (HM-07 A1 — no process spawns outside hbr-exec).
    let env: std::collections::BTreeMap<String, String> =
        std::env::vars().filter(|(key, _)| key == "PATH").collect();
    let request = ToolRequest::new(
        &[
            "git",
            "log",
            "-1",
            "--format=%H",
            "--",
            "examples/hello-macos",
        ],
        &root,
        "hm33-manifest-provenance",
    )
    .with_env(env);
    let head = RealDriver::new()
        .run(&request)
        .expect("git log runs through the seam");
    assert_eq!(
        sample.commit,
        String::from_utf8_lossy(&head.stdout).trim(),
        "the entry pins the sample's last-touching commit"
    );
}

/// T3-class (A.12): the real corpus run — the real host probe, the real
/// Xcode probe, the real CLI double-build of the `SwiftPM` sample at two
/// checkout roots. `#[ignore]` behind the `corpus` feature: the macOS
/// workflow runs it, session gates never do (A1). On a non-macOS host the
/// run refuses with the A1 verdict (the honest behavior, still asserted).
#[cfg(feature = "corpus")]
#[ignore = "T3-class: a real-toolchain corpus run (A.12, macOS CI only); the macOS workflow runs it"]
#[test]
fn real_corpus_run_r0_on_the_swiftpm_sample() {
    let root = repo_root();
    let ledger = scratch("real-corpus").join("corpus-ledger.jsonl");
    let mut runner = |request: &ToolRequest| RealDriver::new().run(request);
    let verdict = corpus::run(&root, None, Some(&ledger), DEFAULT_ATTEMPTS, &mut runner)
        .expect("the corpus run completes");
    if verdict.refused {
        // A Linux host: the A1 refusal is the honest outcome.
        assert!(verdict.refusal_reason.contains(A1_REFUSAL_REASON));
        return;
    }
    assert!(
        verdict.reproducible,
        "R0 on the real toolchain for the SwiftPM sample passes, or the job reports the \
         differing artifacts' diff: {:?}",
        verdict.entries
    );
    assert!(
        ledger.exists(),
        "the real run records its verdicts in the claims ledger"
    );
}
