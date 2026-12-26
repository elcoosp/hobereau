//! The HM-55 per-project oracle parity table demo (runnable on any host):
//! the aggregator over the differential-oracle milestones (HM-39 settings
//! parity, HM-40 argv conformance) that the compatibility scoreboard
//! publishes. The captures and ratchets are the checked-in ones; the
//! resolution side is the real seam (the model settings engine and the
//! compile-argv synthesis) — the same inputs the nightly `oracle diff` /
//! `argv-oracle diff` steps read.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p xtask --example parity_table
//! ```

use std::path::PathBuf;

use xtask::parity;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("the xtask crate lives inside the workspace");
    let report = match parity::collect(&root) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{}", error.diagnostic().message());
            std::process::exit(1);
        }
    };
    print!("{}", parity::render_markdown(&report));
    eprintln!(
        "{} per-project parity rows ({}, ok={})",
        report.projects.len(),
        report.schema,
        report.ok
    );
    if !report.ok {
        std::process::exit(1);
    }
}
