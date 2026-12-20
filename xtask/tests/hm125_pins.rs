//! HM-125 slice-c pin tests (A1) — the public-API snapshot + semver gate
//! in `xtask`. The other HM-125 pins (A2/A3/A4) live in the CLI crate's
//! `crates/hbr-cli/tests/hm125_pins.rs`; A1's seam is the `xtask` gate
//! runner, so its pins are tested here. Every test quotes its acceptance
//! pin verbatim in a comment (the testing-tiers convention).

use std::fs;
use std::path::PathBuf;

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use xtask::api::{self, ApiSnapshotError};
use xtask::gates::{gates, workspace_msrv};

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// A fake runner (the release.rs T2 shape): zero exit, scripted stdout —
/// the `hbr-exec` `ToolDriver` seam, so the gate logic is tested without
/// spawning the real snapshot tools.
fn ok_runner(stdout: &'static str) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    move |_request| Ok(ToolResponse::plain(0, stdout, ""))
}

/// HM-125 A1: "The public API of every published crate is snapshotted and
/// cargo-semver-checks passes against the previous release." — the
/// snapshot half: every published crate named by the policy
/// (`docs/api-stability.md`) has a checked-in `cargo public-api` snapshot
/// under `docs/api-snapshots/`, and the file is the tool's listing shape
/// (every non-blank line is a public item).
#[test]
fn a1_published_crates_have_checked_in_public_api_snapshots() {
    let root = repo_root();
    for crate_name in api::PUBLISHED_CRATES {
        let snapshot = root
            .join(api::SNAPSHOTS_DIR)
            .join(format!("{crate_name}.txt"));
        let text = fs::read_to_string(&snapshot)
            .unwrap_or_else(|e| panic!("snapshot for {crate_name} at {}: {e}", snapshot.display()));
        let items: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        assert!(
            !items.is_empty(),
            "snapshot for {crate_name} lists no public items"
        );
        assert!(
            items
                .iter()
                .all(|l| l.trim_start().starts_with("pub ") || l.trim_start().starts_with("impl")),
            "snapshot for {crate_name} carries a non-public-API line: {:?}",
            items.iter().find(
                |l| !l.trim_start().starts_with("pub ") && !l.trim_start().starts_with("impl")
            )
        );
    }
}

/// HM-125 A1: "... snapshotted ..." — the gate half: a published crate
/// without a checked-in snapshot refuses typed (the ratchet cannot start
/// silently).
#[test]
fn a1_api_gate_refuses_a_missing_snapshot() {
    let root = repo_root();
    let empty = std::env::temp_dir().join("hm125-missing-snapshots");
    let _ = fs::remove_dir_all(&empty);
    fs::create_dir_all(&empty).expect("temp snapshots dir");
    let error = api::check_snapshots(&root, &empty).expect_err("no snapshots in the empty dir");
    match error {
        ApiSnapshotError::Missing { crate_name } => {
            assert!(
                api::PUBLISHED_CRATES.contains(&crate_name.as_str()),
                "the missing-crate diagnostic names a published crate: {crate_name}"
            );
        }
        other => panic!("expected Missing, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&empty);
}

/// HM-125 A1: "... is snapshotted ..." — the ratchet: when the checked-in
/// snapshot carries an item the current public API (here: a fake runner's
/// listing) does not have, the gate refuses and names the drift. The API
/// may only change deliberately (regenerate + review). The drifted
/// snapshot is a two-line file so the refused detail deterministically
/// names the rogue item.
#[test]
fn a1_api_gate_detects_snapshot_drift() {
    let root = repo_root();
    let checked_in = root.join(api::SNAPSHOTS_DIR);
    let tampered = std::env::temp_dir().join("hm125-tampered-snapshots");
    let _ = fs::remove_dir_all(&tampered);
    fs::create_dir_all(&tampered).expect("temp snapshots dir");
    for crate_name in api::PUBLISHED_CRATES {
        let text = fs::read_to_string(checked_in.join(format!("{crate_name}.txt")))
            .expect("checked-in snapshot");
        let tampered_text = if *crate_name == api::PUBLISHED_CRATES[0] {
            "pub fn hbr_cli::hm125_drift_probe() -> ()\n".to_owned()
        } else {
            text
        };
        fs::write(tampered.join(format!("{crate_name}.txt")), tampered_text)
            .expect("tampered snapshot");
    }
    let current = "pub fn hbr_cli::existing() -> ()\n";
    let runner = &mut ok_runner(current);
    let error = api::verify_snapshots_fresh(&root, &tampered, runner)
        .expect_err("the tampered snapshot carries an item the current API does not");
    match error {
        ApiSnapshotError::Stale { crate_name, detail } => {
            assert_eq!(
                crate_name,
                api::PUBLISHED_CRATES[0],
                "the stale diagnostic names the drifted crate"
            );
            assert!(
                detail.contains("hm125_drift_probe"),
                "the drift detail names the rogue item: {detail}"
            );
        }
        other => panic!("expected Stale, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&tampered);
}

/// HM-125 A1: "... is snapshotted ..." — the no-op half: when the current
/// API matches the checked-in snapshot the gate accepts it (the ratchet is
/// stable, not always-fail). The fake runner echoes each crate's own
/// checked-in listing back (keyed off the request argv), so the only real
/// input is the committed snapshot pair.
#[test]
fn a1_api_gate_accepts_a_fresh_snapshot() {
    let root = repo_root();
    let mut texts: Vec<(String, &'static str)> = Vec::new();
    for crate_name in api::PUBLISHED_CRATES {
        let text = fs::read_to_string(
            root.join(api::SNAPSHOTS_DIR)
                .join(format!("{crate_name}.txt")),
        )
        .expect("checked-in snapshot");
        texts.push(((*crate_name).to_owned(), Box::leak(text.into_boxed_str())));
    }
    let runner = &mut move |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let which = request
            .argv
            .iter()
            .position(|a| a == "--package")
            .and_then(|i| request.argv.get(i + 1))
            .cloned()
            .unwrap_or_default();
        let out = texts
            .iter()
            .find(|(name, _)| *name == which)
            .map_or("", |(_, text)| *text);
        Ok(ToolResponse::plain(0, out, ""))
    };
    api::verify_snapshots_fresh(&root, &root.join(api::SNAPSHOTS_DIR), runner)
        .expect("the checked-in snapshots are the current public API");
}

/// HM-125 A1: "... cargo-semver-checks passes against the previous
/// release." — the gate discovers the previous release by its `v*` tag;
/// before the first release tag exists the state is explicit (the
/// checked-in snapshot is the v0.9 baseline), never a silent skip.
#[test]
fn a1_semver_baseline_comes_from_the_latest_release_tag() {
    let root = repo_root();
    let tags_out = "v0.8.0\nv0.9.0\nsome-branch\n";
    let runner = &mut ok_runner(tags_out);
    let baseline = api::latest_release_tag(&root, runner).expect("tags readable");
    assert_eq!(baseline, Some("v0.9.0".to_owned()), "latest v* tag wins");

    let runner = &mut ok_runner("");
    let baseline = api::latest_release_tag(&root, runner).expect("tags readable");
    assert!(baseline.is_none(), "no v* tag means no previous release");
}

/// The gates list carries the G8 api-gate, and the CI workflow runs the
/// exact command (the HM-03 A2 parity contract extended to the new gate).
#[test]
fn a1_g8_api_gate_is_in_the_gate_list_and_ci() {
    let root = repo_root();
    let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("CI workflow");
    let msrv = workspace_msrv(&root).expect("workspace rust-version");
    let list = gates(&msrv);
    let g8 = list
        .iter()
        .find(|g| g.id == "G8")
        .expect("G8 is in the gate list");
    assert_eq!(
        g8.command_line(),
        "cargo xtask api-gate",
        "G8 runs the api gate through the runner seam"
    );
    assert!(
        ci.contains("cargo xtask api-gate"),
        "CI workflow runs the exact G8 command"
    );
}
