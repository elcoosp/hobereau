//! The `xtask` binary: `cargo xtask gates` and `cargo xtask docs-check`.

use std::path::{Path, PathBuf};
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

const USAGE: &str = "usage: cargo xtask <gates|docs-check|codegen>";

/// Regenerates the checked-in `crates/hbr-diag/src/codes.rs` from the
/// registry (HM-06 A1): adding a code requires editing only the registry.
fn run_codegen(root: &Path) -> Result<usize, xtask::error::XtaskError> {
    let registry_path = root.join("crates/hbr-diag/registry.toml");
    let registry_text = std::fs::read_to_string(&registry_path).map_err(|source| {
        xtask::error::XtaskError::RepoFile {
            path: registry_path,
            source,
        }
    })?;
    let generated = hbr_diag::codegen::generate_codes(&registry_text).map_err(|_detail| {
        xtask::error::XtaskError::GateFailed {
            gate: "codegen",
            exit: 1,
        }
    })?;
    let count = generated.matches("pub const").count() / 2;
    let codes_path = root.join("crates/hbr-diag/src/codes.rs");
    std::fs::write(&codes_path, &generated).map_err(|source| {
        xtask::error::XtaskError::RepoFile {
            path: codes_path,
            source,
        }
    })?;
    Ok(count)
}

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
        Some("codegen") => run_codegen(&root).map(|count| {
            println!("codegen ok: wrote {count} code constants to crates/hbr-diag/src/codes.rs");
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
