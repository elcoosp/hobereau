//! The HM-126 GA-release demo (`cargo run -p xtask --example
//! ga_release`): the machine-checked GA checklist over the real tree —
//! every gate listed with its verification record, the filled compat
//! matrix, the consistent claims ledger, the frozen schema goldens, the
//! closed audit, the link-checked docs and the known-gaps list rendered
//! from the real unsupported-feature registry — plus the A2 upgrade
//! harness exercised over fakes on Linux: the fake runner scripts the
//! release tags and the install/version-probe responses, so the demo
//! shows a full install v0.9.0 → upgrade v1.0.0 sequence and the
//! honest blocked state the real tree records (no prior minors tagged).

use std::path::PathBuf;

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};

fn main() -> std::process::ExitCode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level under the repo root")
        .to_path_buf();

    // The full GA check over the real tree: the A1 checklist parity and
    // live checks, the A3 known-gaps freshness, the A2 upgrade state.
    // The upgrade half runs through the real `git tag` seam; the tree
    // carries no release tags yet, so it records the blocked state.
    let mut real_runner = xtask::api::real_runner();
    let report = match xtask::ga::check(&root, &mut real_runner) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!("{}", report.summary());
    println!("  known gaps rendered in {}:", xtask::ga::KNOWN_GAPS_PATH);
    for line in xtask::ga::known_gaps_markdown().lines().skip(7) {
        println!("    {line}");
    }

    // The A2 upgrade sequence over fakes on Linux: the fake runner
    // scripts the install/version-probe responses in order, the harness
    // emits the real install.sh → probe → install.sh → probe sequence
    // through the seam and verifies each probed version.
    let responses: Vec<Result<ToolResponse, Diagnostic>> = vec![
        Ok(ToolResponse::plain(0, b"installed hobereau 0.9.0\n", b"")),
        Ok(ToolResponse::plain(0, b"hobereau 0.9.0\n", b"")),
        Ok(ToolResponse::plain(0, b"installed hobereau 1.0.0\n", b"")),
        Ok(ToolResponse::plain(0, b"hobereau 1.0.0\n", b"")),
    ];
    let mut queue: std::collections::VecDeque<Result<ToolResponse, Diagnostic>> = responses.into();
    let mut fake_runner = |request: &ToolRequest| {
        println!(
            "  seam: {} (in {})",
            request.argv.join(" "),
            request.cwd.display()
        );
        queue
            .pop_front()
            .unwrap_or_else(|| panic!("the scripted runner drained early"))
    };
    let upgrade = xtask::ga::install_and_upgrade(
        &root,
        "1.0.0",
        "0.9.0",
        &PathBuf::from("dist/hobereau-x86_64-unknown-linux-gnu"),
        &PathBuf::from("dist/hobereau-x86_64-unknown-linux-gnu"),
        &mut fake_runner,
    );
    match upgrade {
        Ok(report) => match report.state {
            xtask::ga::UpgradeState::Tested { minors } => {
                println!(
                    "  upgrade demo ok: installed v0.9.0, upgraded to v1.0.0 (from {minors:?})"
                );
            }
            xtask::ga::UpgradeState::Blocked { have: _, reason } => {
                eprintln!("  upgrade demo blocked: {reason}");
                return std::process::ExitCode::FAILURE;
            }
        },
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::FAILURE;
        }
    }
    std::process::ExitCode::SUCCESS
}
