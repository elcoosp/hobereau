//! The HM-118 pins tests (`xtask/tests/fuzz_pins.rs`): every acceptance
//! pin quoted verbatim above the test that encodes it, exercising the
//! real repository check, the real workflow file and the real seed
//! corpora through the real parser seams.

use std::collections::BTreeSet;

use hbr_fixtures::{GoldenMode, golden_check_str_with};

/// The repo root this integration test runs against.
fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level under the repo root")
        .to_path_buf()
}

/// A1 "Every parser crate exposes a fuzz target that runs in the PR smoke
/// job; a new parser without a target fails a repository check."
#[test]
fn a1_every_parser_crate_has_a_fuzz_target_and_the_check_enforces_it() {
    let root = repo_root();
    // The check runs green over the real tree: coverage, target assets,
    // limits tests and corpora all hold.
    let report = xtask::fuzz::check(&root).expect("the fuzz check is green");
    assert!(
        report.targets_checked >= 15,
        "every scope-named parser family has a target: {}",
        report.targets_checked
    );
    // The detector really finds the parser crates (a sample of the
    // scope-named families).
    let detected = xtask::fuzz::detect_parser_crates(&root).expect("the scan runs");
    // hbr-cas exposes its scanner through `PackStore::open` (no
    // parse-prefixed entry), so the lexical detector does not flag it; its
    // coverage rides the cas_pack target entry regardless.
    for crate_name in [
        "hbr-pbxproj",
        "hbr-xcconfig",
        "hbr-swiftpm",
        "hbr-bundle",
        "hbr-resources",
        "hbr-daemon",
        "hbr-graph",
        "hbr-dist",
        "hbr-mcp",
        "hbr-bsp",
        "hbr-diag",
        "hbr-sign",
        "hbr-remote",
        "hbr-import",
        "hbr-link",
    ] {
        assert!(
            detected.contains(crate_name),
            "the detector flags {crate_name} as a parser crate"
        );
    }
    // A NEW parser without a target fails the check: a manifest that
    // covers one fewer crate (and drops the allowlist entry) produces the
    // coverage violation naming the crate.
    let manifest = xtask::fuzz::load_manifest(&root).expect("the manifest loads");
    let mut reduced = manifest.clone();
    reduced.targets.retain(|target| {
        !target
            .crates
            .iter()
            .any(|crate_name| crate_name == "hbr-link")
    });
    reduced.allowlist.retain(|entry| entry.name != "hbr-link");
    let violations = xtask::fuzz::coverage_violations(&reduced, &detected);
    assert_eq!(
        violations,
        vec!["hbr-link".to_owned()],
        "a new parser without a target fails the repository check"
    );
    // And a stale allowlist entry is a violation too (pure: a synthetic
    // detected set and manifest — a crate both allowlisted and covered).
    let mut synthetic_detected: BTreeSet<String> = BTreeSet::new();
    synthetic_detected.insert("hbr-demo".to_owned());
    let allowlisted = xtask::fuzz::FuzzManifest {
        targets: Vec::new(),
        allowlist: vec![xtask::fuzz::AllowlistedCrate {
            name: "hbr-demo".to_owned(),
            reason: "synthetic".to_owned(),
        }],
    };
    assert!(
        xtask::fuzz::stale_allowlist_entries(&allowlisted, &synthetic_detected).is_empty(),
        "an allowlisted, uncovered, detected crate is not stale"
    );
    let covered = xtask::fuzz::FuzzManifest {
        targets: vec![xtask::fuzz::FuzzTarget {
            name: "demo".to_owned(),
            crates: vec!["hbr-demo".to_owned()],
            entries: vec!["hbr_demo::parse".to_owned()],
            limits_test: std::path::PathBuf::from("crates/hbr-demo/tests/hm118_limits.rs"),
            corpora: std::path::PathBuf::from("corpora/demo"),
        }],
        allowlist: vec![xtask::fuzz::AllowlistedCrate {
            name: "hbr-demo".to_owned(),
            reason: "synthetic".to_owned(),
        }],
    };
    let stale_entries = xtask::fuzz::stale_allowlist_entries(&covered, &synthetic_detected);
    assert_eq!(
        stale_entries,
        vec!["hbr-demo".to_owned()],
        "a covered crate must not stay allowlisted"
    );
}

// A2 "All parsers enforce ParseLimits and return a typed diagnostic when
// exceeded (tests)."
#[test]
fn a2_every_target_declares_a_limits_test_quoting_the_pin() {
    let root = repo_root();
    let manifest = xtask::fuzz::load_manifest(&root).expect("the manifest loads");
    assert!(
        !manifest.targets.is_empty(),
        "the manifest declares targets"
    );
    for target in &manifest.targets {
        let limits_path = root.join(&target.limits_test);
        let text = std::fs::read_to_string(&limits_path)
            .unwrap_or_else(|error| panic!("{} reads: {error}", target.limits_test.display()));
        assert!(
            text.contains(xtask::fuzz::A2_PIN),
            "the limits test of {} quotes the A2 pin verbatim",
            target.name
        );
    }
    // The check itself enforces the same property (the check is green
    // only when every declared limits test quotes the pin).
    xtask::fuzz::check(&root).expect("the check is green with the limits tests present");
}

/// A2 (enforcement, not just declaration): each newly capped parser
/// really refuses when the limit is exceeded — sampled here through the
/// real seams, proven per-crate by the `hm118_limits` suites.
#[test]
fn a2_the_capped_parsers_refuse_typed_when_exceeded() {
    // hbr-swiftpm: the manifest size cap.
    let oversized = format!(
        "// swift-tools-version:5.9\nlet package = \"{}\"\n",
        "x".repeat(4 * 1024 * 1024 + 8)
    );
    let reason = hbr_swiftpm::parse_manifest(&oversized)
        .expect_err("the oversized manifest takes the fallback path");
    assert_eq!(reason.construct, "the manifest size");
    // hbr-diag: the registry size cap.
    let registry = format!("schema = 3\n{}", "# pad\n".repeat(16 * 1024 * 1024 / 6 + 8));
    let error = hbr_diag::Registry::load(&registry).expect_err("the oversized registry refuses");
    assert!(error.to_string().contains("parse limit"));
    // hbr-bsp: the frame-length cap.
    let mut wire = format!("Content-Length: {}\r\n\r\n", 64 * 1024 * 1024).into_bytes();
    wire.extend_from_slice(b"{}");
    let mut reader = std::io::Cursor::new(wire);
    let error = hbr_bsp::rpc::read_message(&mut reader).expect_err("the oversized frame refuses");
    assert!(error.to_string().contains("parse limit"));
    // hbr-link: the fat slice-count cap.
    let mut fat = 0xCAFE_BABE_u32.to_be_bytes().to_vec();
    fat.extend_from_slice(&100_000_u32.to_be_bytes());
    let error = hbr_link::read_fat(&fat).expect_err("the oversized slice count refuses");
    assert!(error.to_string().contains("parse limit"));
}

/// A3 "The nightly fuzz job uploads crashing inputs as artifacts and
/// opens an issue (workflow golden)."
#[test]
fn a3_the_nightly_fuzz_job_uploads_and_opens_an_issue_workflow_golden() {
    let root = repo_root();
    let workflow_path = root.join(".github/workflows/fuzz.yml");
    let workflow = std::fs::read_to_string(&workflow_path).expect("the fuzz workflow exists");
    // The structural requirements of the pin, asserted on the real file.
    assert!(
        workflow.contains("actions/upload-artifact"),
        "the nightly job uploads crashing inputs as artifacts"
    );
    assert!(
        workflow.contains("gh issue create"),
        "the nightly job opens an issue"
    );
    assert!(workflow.contains("cron:"), "the nightly lane is scheduled");
    assert!(
        workflow.contains("max_total_time=60"),
        "the PR smoke lane runs 60 s per touched target"
    );
    // And the whole file is pinned by the golden.
    let golden = root.join("xtask/tests/goldens/fuzz_workflow_v1.yml");
    golden_check_str_with(&golden, &workflow, GoldenMode::from_env())
        .expect("the fuzz workflow golden");
}

/// A4 "Seed corpora are checked in and minimized."
#[test]
fn a4_seed_corpora_are_checked_in_and_minimized() {
    let root = repo_root();
    let manifest = xtask::fuzz::load_manifest(&root).expect("the manifest loads");
    for target in &manifest.targets {
        let corpora = root.join("fuzz").join(&target.corpora);
        let seeds: Vec<_> = std::fs::read_dir(&corpora)
            .unwrap_or_else(|error| panic!("{} reads: {error}", target.corpora.display()))
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        assert!(
            !seeds.is_empty(),
            "the corpus of {} is checked in and non-empty",
            target.name
        );
        for seed in &seeds {
            let len = seed.metadata().expect("seed metadata").len();
            assert!(
                len <= xtask::fuzz::MAX_SEED_BYTES,
                "seed {} is minimized ({} bytes)",
                seed.display(),
                len
            );
        }
    }
}

/// A4 + the REAL seam: every seed of every target replays through the
/// target's real public parser seam on stable (the same call sites the
/// libFuzzer harness runs) — every outcome is a parse or a typed
/// refusal, never a panic.
#[test]
fn a4_every_seed_replays_through_the_real_seam() {
    let root = repo_root();
    let manifest = xtask::fuzz::load_manifest(&root).expect("the manifest loads");
    let mut replayed = 0_usize;
    for target in &manifest.targets {
        let count = xtask::fuzz::replay_target(&root, &target.name)
            .unwrap_or_else(|error| panic!("replaying {} succeeds: {error}", target.name));
        assert!(count > 0, "{} replays at least one seed", target.name);
        replayed += count;
    }
    assert!(replayed >= 20, "every target's corpus replayed: {replayed}");
    // An unknown target refuses honestly.
    let error =
        xtask::fuzz::replay_seed("no-such-target", b"").expect_err("an unknown target refuses");
    assert!(error.to_string().contains("unknown fuzz target"));
}

/// The detector is deterministic: two runs agree (the check's teeth must
/// not depend on directory iteration order).
#[test]
fn the_detector_is_deterministic() {
    let root = repo_root();
    let first: BTreeSet<String> = xtask::fuzz::detect_parser_crates(&root).expect("first scan");
    let second: BTreeSet<String> = xtask::fuzz::detect_parser_crates(&root).expect("second scan");
    assert_eq!(first, second);
}
