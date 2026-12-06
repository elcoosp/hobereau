//! The `xtask` binary: `cargo xtask gates` and `cargo xtask docs-check`.

use std::path::PathBuf;
use std::process::ExitCode;

use hbr_diag::render_human;
use xtask::docs_check;
use xtask::gates;

/// The repository root: the workspace containing this crate.
#[must_use]
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

const USAGE: &str = "usage: cargo xtask <gates|docs-check>";

fn main() -> ExitCode {
    let root = repo_root();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        Some("gates") => gates::run_gates_default(&root),
        Some("docs-check") => docs_check::check(&root).map(|report| {
            println!(
                "docs-check ok: {} milestones, {} index rows, architecture v2: {}, \
                 archived v1: {}",
                report.milestones_checked,
                report.index_rows_parsed,
                report.architecture_v2_present,
                report.archive_v1_present,
            );
        }),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", render_human(&error.diagnostic()));
            ExitCode::FAILURE
        }
    }
}
