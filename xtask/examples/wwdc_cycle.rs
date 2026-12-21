//! The HM-128 annual-cycle demo (runnable on Linux, no Xcode): the SDK
//! version probe is a scripted fixture through the same `FakeDriver`
//! seam the canary lane scripts (the real tool answers on a macOS
//! host); the playbook, its `cycle-files` inventory, the inventoried
//! data files and the corpus manifest are the repository's real ones.
//! The demo renders both verdicts the gate can produce: the adopted
//! state (the SDK in use matches the files' `sdk-stamp` markers —
//! green, no PR due) and the cycle-due state (the next release moves
//! the SDK in use ahead of the stamps — the one PR the playbook's
//! sprint owes, named file by file, the gate refusing until the
//! stamps are raised by real beta-host validations).
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p xtask --example wwdc_cycle
//! ```

use std::path::{Path, PathBuf};

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use xtask::wwdc;

fn main() {
    let root = xtask_repo_root();
    let probe = std::env::temp_dir().join("hobereau-wwdc-example-probe");

    // The adopted state: the SDK in use is the version the inventoried
    // files were last validated against (the repo's `sdk-stamp: 26.2`
    // markers) — the gate is green and no PR is due.
    let adopted = FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-version"],
        ToolResponse::plain(0, b"Xcode 26.2\nBuild version 20C75\n".to_vec(), Vec::new()),
    )]);
    let plan =
        wwdc::run(&root, &adopted, &probe).expect("the adopted-state run over the real repo");
    print!("{}", plan.render_report_table());
    match wwdc::check(&plan) {
        Ok(()) => println!("verdict: green — the annual cycle is fully adopted\n"),
        Err(error) => println!("verdict: the gate refuses: {error}\n"),
    }

    // The cycle-due state: Apple ships the next release (Xcode 26.3 —
    // the stand-in for the next major Xcode following GA; the FENCE
    // forbids speculative support before the beta host validates it).
    // The report names the one PR the playbook's sprint produces, and
    // the gate refuses until the stamps ride real validations.
    let next_cycle = FakeDriver::new(vec![ScriptStep::new(
        &["xcodebuild", "-version"],
        ToolResponse::plain(
            0,
            b"Xcode 26.3\nBuild version 21A5281e\n".to_vec(),
            Vec::new(),
        ),
    )]);
    let plan = wwdc::run(&root, &next_cycle, &probe).expect("the cycle-due run over the real repo");
    print!("{}", plan.render_report_table());
    match wwdc::check(&plan) {
        Ok(()) => println!("verdict: green"),
        Err(error) => println!("verdict: the gate refuses (the cycle's PR is due):\n{error}"),
    }
}

/// The repository root: the example lives at `xtask/examples/`, so the
/// workspace root is one level up from the crate manifest's parent.
fn xtask_repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("the example lives inside the workspace")
}
