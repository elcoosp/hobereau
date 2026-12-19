//! HM-03 example: the repository automation seam, run against the real repo.
//!
//! ```sh
//! cargo run -p xtask --example plan_v2
//! ```
//!
//! Prints the docs-check report over the real milestone files and the
//! ordered gate list that `cargo xtask gates` runs locally.

use xtask::docs_check;
use xtask::gates;

fn main() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root");

    let report = docs_check::check(&root).expect("the shipped plan is self-consistent");
    println!("docs-check over {}", root.display());
    println!(
        "  milestones checked: {} (index rows: {})",
        report.milestones_checked, report.index_rows_parsed
    );
    println!(
        "  architecture v2 doc: {} — archived v1 doc: {}",
        report.architecture_v2_present, report.archive_v1_present
    );

    let msrv = gates::workspace_msrv(&root).expect("workspace rust-version");
    println!("\ngates (MSRV {msrv}):");
    for gate in gates::gates(&msrv) {
        let env = gate
            .env
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(" ");
        let env = if env.is_empty() {
            String::new()
        } else {
            format!("  [{env}]")
        };
        println!("  {}: {}{}", gate.id, gate.command_line(), env);
    }
    println!("\nrun everything with: cargo xtask gates");
}
