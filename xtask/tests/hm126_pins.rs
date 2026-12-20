//! HM-126 pin tests (slices a/b) — the machine-checked GA checklist
//! (`cargo xtask ga-check`), the known-gaps generator and the release
//! upgrade harness in `xtask`. Every test quotes its acceptance pin
//! verbatim in a comment (the testing-tiers convention).

use std::fs;
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use xtask::error::XtaskError;
use xtask::gates::{gates, workspace_msrv};

/// HM-126 A1, quoted verbatim:
/// "A machine-checked GA checklist lists every gate and xtask ga-check
/// fails if any is unmet."
const PIN_A1: &str = "A machine-checked GA checklist lists every gate and \
xtask ga-check fails if any is unmet.";

/// HM-126 A2, quoted verbatim:
/// "Release artifacts for v1.0.0 build reproducibly and pass install and
/// upgrade tests from the last two minor versions."
const PIN_A2: &str = "Release artifacts for v1.0.0 build reproducibly and \
pass install and upgrade tests from the last two minor versions.";

/// HM-126 A3, quoted verbatim:
/// "The known-gaps list is generated from the unsupported-feature
/// registry and every entry has an HBR code and a workaround."
const PIN_A3: &str = "The known-gaps list is generated from the \
unsupported-feature registry and every entry has an HBR code and a \
workaround.";

/// The repository root: this test lives at `xtask/tests/`, so the
/// workspace root is one level up from the crate manifest's parent
/// (`xtask` sits at the workspace root, not under `crates/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// A fake runner (the release.rs T2 shape): a scripted queue of tool
/// responses served in order — the `hbr-exec` `ToolDriver` seam, so the
/// GA and upgrade logic is tested without spawning real tools.
fn scripted(
    responses: Vec<Result<ToolResponse, Diagnostic>>,
) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
    let mut queue: std::collections::VecDeque<Result<ToolResponse, Diagnostic>> = responses.into();
    move |_request| {
        queue
            .pop_front()
            .unwrap_or_else(|| panic!("scripted runner drained early"))
    }
}

/// HM-126 A1, quoted verbatim: "A machine-checked GA checklist lists every gate and xtask ga-check fails if any is unmet." — the checklist half: the
/// checked-in `docs/ga.toml` lists every gate the real gate runner
/// defines (`xtask::gates::gates` over the workspace MSRV), in order,
/// with each row's command spelled exactly as the gate runner spells it
/// and a non-empty verification record (an unmet gate is a missing or
/// empty record, and that shape is refused by `a1_..._unmet` below).
#[test]
fn a1_checklist_lists_every_gate() {
    println!("pin: {PIN_A1}");
    let root = repo_root();
    let checklist = xtask::ga::load_checklist(&root).expect("the checked-in GA checklist loads");
    let msrv = workspace_msrv(&root).expect("workspace MSRV resolves");
    let expected: Vec<&str> = gates(&msrv).iter().map(|gate| gate.id).collect();
    let listed: Vec<&str> = checklist.gate.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(listed, expected, "the checklist lists every gate, in order");
    for (row, gate) in checklist.gate.iter().zip(gates(&msrv).iter()) {
        assert_eq!(
            row.command,
            gate.command_line(),
            "gate {} is spelled as the runner spells it",
            gate.id
        );
        assert!(
            !row.verified.trim().is_empty(),
            "gate {} carries a verification record",
            gate.id
        );
    }
}

/// HM-126 A1, quoted verbatim: "A machine-checked GA checklist lists every gate and xtask ga-check fails if any is unmet." — the refusal half: a checklist
/// that omits a gate (or drops its verification record) makes
/// `cargo xtask ga-check` fail with that gate named, over a synthetic
/// fixture tree (the parity check runs first, so the fixture needs only
/// the checklist file and the workspace manifest the MSRV resolver
/// reads).
#[test]
fn a1_ga_check_fails_when_a_gate_is_unmet() {
    println!("pin: {PIN_A1}");
    let fixture = std::env::temp_dir().join(format!("xtask-hm126-unmet-{}", std::process::id()));
    let _ = fs::remove_dir_all(&fixture);
    fs::create_dir_all(fixture.join("docs")).expect("fixture docs dir");
    let root = repo_root();
    fs::copy(root.join("Cargo.toml"), fixture.join("Cargo.toml"))
        .expect("the workspace manifest copies into the fixture");
    let checklist = fs::read_to_string(root.join("docs/ga.toml")).expect("checked-in checklist");
    // Split into the header (everything before the first `[[gate]]`) and
    // the `[[gate]]` blocks, then rebuild without the G7 block.
    let mut blocks: Vec<Vec<&str>> = vec![Vec::new()];
    for line in checklist.lines() {
        if line.trim() == "[[gate]]" {
            blocks.push(vec![line]);
        } else if let Some(block) = blocks.last_mut() {
            block.push(line);
        }
    }
    let rebuilt = std::iter::once(blocks[0].join("\n"))
        .chain(
            blocks[1..]
                .iter()
                .filter(|block| !block.iter().any(|line| line.contains("G7")))
                .map(|block| block.join("\n")),
        )
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(fixture.join("docs/ga.toml"), rebuilt).expect("fixture checklist written");
    let mut runner = scripted(Vec::new());
    let error =
        xtask::ga::check(&fixture, &mut runner).expect_err("a checklist missing a gate refuses");
    match &error {
        XtaskError::Ga { check, detail } => {
            assert_eq!(check, "gates");
            assert!(detail.contains("G7"), "the missing gate is named: {detail}");
        }
        other => panic!("expected the Ga refusal, got {other:?}"),
    }
}

/// HM-126 A1, quoted verbatim: "A machine-checked GA checklist lists every gate and xtask ga-check fails if any is unmet." — the green half: over the real
/// repository (every checklist item met, the live checks re-run
/// in-process), `cargo xtask ga-check` returns a report listing every
/// gate; the upgrade half (A2) is recorded in the summary as its honest
/// state instead of being faked green.
#[test]
fn a1_ga_check_reports_every_gate_on_the_green_tree() {
    println!("pin: {PIN_A1}");
    let root = repo_root();
    // The real tree carries no release tags yet (HM-125's semver baseline
    // recorded exactly that), so the upgrade half reports its honest
    // blocked state.
    let mut runner = scripted(vec![Ok(ToolResponse::plain(0, b"", b""))]);
    let report =
        xtask::ga::check(&root, &mut runner).expect("ga-check is green on the current tree");
    let msrv = workspace_msrv(&root).expect("workspace MSRV resolves");
    assert_eq!(report.gates_listed, gates(&msrv).len(), "every gate listed");
    assert!(report.unmet_gates.is_empty(), "no gate is unmet");
}

/// HM-126 A3, quoted verbatim: "The known-gaps list is generated from the unsupported-feature registry and every entry has an HBR code and a workaround." — the generated
/// `docs/known-gaps.md` is byte-identical to a fresh render from the real
/// unsupported-feature registry (`hbr_import::registry::REGISTRY`), and
/// every registry entry carries an HBR code and a non-empty workaround
/// that both appear in the rendered list.
#[test]
fn a3_known_gaps_generated_from_the_registry() {
    println!("pin: {PIN_A3}");
    let root = repo_root();
    let checked_in =
        fs::read_to_string(root.join(xtask::ga::KNOWN_GAPS_PATH)).expect("known-gaps file");
    let rendered = xtask::ga::known_gaps_markdown();
    assert_eq!(
        checked_in, rendered,
        "docs/known-gaps.md is the fresh registry render (refresh with cargo xtask ga-gaps)"
    );
    for entry in hbr_import::registry::REGISTRY {
        xtask::ga::validate_gap(entry).expect("every registry entry validates");
        assert!(
            rendered.contains(entry.feature) && rendered.contains(entry.code_label),
            "entry {} renders with its {} code",
            entry.feature,
            entry.code_label
        );
        assert!(
            rendered.contains(entry.workaround),
            "entry {} renders its workaround",
            entry.feature
        );
    }
}

/// HM-126 A3, quoted verbatim: "The known-gaps list is generated from the unsupported-feature registry and every entry has an HBR code and a workaround." — the refusal half: a registry
/// entry without a workaround (or without an HBR code) refuses, so a
/// future registry edit cannot ship a gap entry the list cannot render.
#[test]
fn a3_entry_without_workaround_is_refused() {
    println!("pin: {PIN_A3}");
    let no_workaround = hbr_import::registry::FeatureEntry {
        feature: "synthetic-gap",
        code: 2999,
        code_label: "HBR-2999",
        name: "synthetic_gap",
        severity: hbr_import::registry::Severity::Blocked,
        milestone: "HM-126",
        workaround: "",
    };
    let error = xtask::ga::validate_gap(&no_workaround).expect_err("an empty workaround refuses");
    match &error {
        XtaskError::Ga { check, detail } => {
            assert_eq!(check, "known-gaps");
            assert!(
                detail.contains("synthetic-gap"),
                "the offending entry is named: {detail}"
            );
        }
        other => panic!("expected the Ga refusal, got {other:?}"),
    }
    let no_code = hbr_import::registry::FeatureEntry {
        feature: "synthetic-gap",
        code: 2999,
        code_label: "2999",
        name: "synthetic_gap",
        severity: hbr_import::registry::Severity::Blocked,
        milestone: "HM-126",
        workaround: "do the thing manually",
    };
    xtask::ga::validate_gap(&no_code).expect_err("a non-HBR code label refuses");
}

/// HM-126 A2, quoted verbatim: "Release artifacts for v1.0.0 build reproducibly and pass install and upgrade tests from the last two minor versions." — the upgrade-plan half: the
/// harness resolves the last two minor releases through the real `git
/// tag` seam (scripted here), parses the semver tags and returns the two
/// most recent distinct minors in ascending order.
#[test]
fn a2_upgrade_plan_resolves_the_last_two_minors() {
    println!("pin: {PIN_A2}");
    let root = repo_root();
    let mut runner = scripted(vec![Ok(ToolResponse::plain(
        0,
        b"v0.7.0\nv0.8.1\nv0.9.0\nv0.8.0\nnot-a-tag\nv1.2.3\n",
        b"",
    ))]);
    let plan = xtask::ga::upgrade_plan(&root, &mut runner).expect("the tag list resolves");
    assert_eq!(
        plan.minors,
        vec!["v0.9".to_owned(), "v1.2".to_owned()],
        "the two most recent distinct minors, ascending"
    );
}

/// HM-126 A2, quoted verbatim: "Release artifacts for v1.0.0 build reproducibly and pass install and upgrade tests from the last two minor versions." — the honest-blocked half: with
/// no prior minor releases tagged (the tree's real state — the first
/// release is the v1.0.0 this milestone gates), the upgrade half records
/// its blocked state instead of faking a green run.
#[test]
fn a2_upgrade_records_honest_blocked_state_without_prior_releases() {
    println!("pin: {PIN_A2}");
    let root = repo_root();
    let mut runner = scripted(vec![Ok(ToolResponse::plain(0, b"", b""))]);
    let plan = xtask::ga::upgrade_plan(&root, &mut runner).expect("the tag list resolves");
    match plan.state {
        xtask::ga::UpgradeState::Blocked { have, reason } => {
            assert_eq!(have, 0, "no prior minor exists");
            assert!(
                reason.contains("minor"),
                "the reason names the missing minors: {reason}"
            );
        }
        xtask::ga::UpgradeState::Tested { minors } => {
            panic!("no prior minors exist; a Tested state would be fake: {minors:?}")
        }
    }
}

/// HM-126 A2, quoted verbatim: "Release artifacts for v1.0.0 build reproducibly and pass install and upgrade tests from the last two minor versions." — the sequence half: with two
/// prior minors staged (scripted artifact responses), the harness drives
/// the real install/upgrade sequence through the runner seam — install
/// the oldest minor's artifact, verify its version, install the current
/// artifact over it, verify the upgraded version — and reports Tested.
#[test]
fn a2_install_upgrade_sequence_runs_through_the_runner_seam() {
    println!("pin: {PIN_A2}");
    let root = repo_root();
    // The sequence the harness must emit, in order: the installer for the
    // prior artifact, the version probe (still old), the installer for
    // the current artifact, the version probe (now current).
    let responses = vec![
        Ok(ToolResponse::plain(0, b"installed v0.9.0\n", b"")),
        Ok(ToolResponse::plain(0, b"hobereau 0.9.0\n", b"")),
        Ok(ToolResponse::plain(0, b"installed v1.0.0\n", b"")),
        Ok(ToolResponse::plain(0, b"hobereau 1.0.0\n", b"")),
    ];
    let mut runner = scripted(responses);
    let report = xtask::ga::install_and_upgrade(
        &root,
        /* current_version */ "1.0.0",
        /* prior_version */ "0.9.0",
        /* current_artifact */ &PathBuf::from("dist/hobereau-x86_64-unknown-linux-gnu"),
        /* prior_artifact */ &PathBuf::from("dist/hobereau-0.9.0"),
        &mut runner,
    )
    .expect("the scripted install/upgrade sequence passes");
    match report.state {
        xtask::ga::UpgradeState::Tested { minors } => {
            assert_eq!(
                minors,
                vec!["v0.9".to_owned()],
                "the upgraded-from minor is recorded"
            );
        }
        xtask::ga::UpgradeState::Blocked { have: _, reason } => {
            panic!("a scripted two-version run is not blocked: {reason}")
        }
    }
}
