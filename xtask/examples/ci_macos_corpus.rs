//! The HM-33 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): drives the pinned-corpus machinery
//! end to end — the checked-in manifest validation (A2), the claims-ledger
//! stub write/read with a scripted fake row, and the real `cargo xtask
//! corpus run` verdict on this host.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p xtask --example ci_macos_corpus
//! ```
//!
//! On Linux (and any non-macOS host) the real run refuses with the A1
//! verdict — "The corpus runs only on macOS CI and never on session
//! gates" — before any entry work; that refusal is the demo's honest
//! third act. On a macOS host the same example performs the real R0
//! corpus run over the pinned `SwiftPM` sample (it builds the CLI and runs
//! `hobereau verify` twice per attempt) and prints the verdict.

use std::path::PathBuf;

use hbr_exec::{RealDriver, ToolDriver};
use xtask::corpus::{self, CorpusEntry, LedgerRow};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("the xtask crate lives inside the workspace");

    // Act 1 (real): the checked-in manifest validates — every entry pins a
    // commit SHA and a tool-version expectation (A2).
    let entries: Vec<CorpusEntry> = match corpus::load_manifest(&root, None) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("{}", error.diagnostic().message());
            std::process::exit(1);
        }
    };
    eprintln!(
        "--- corpus manifest ok: {} entries ({})",
        entries.len(),
        corpus::MANIFEST_SCHEMA
    );
    for entry in &entries {
        eprintln!(
            "    {} [{} {}] repo {} pinned at {} expecting {}",
            entry.id, entry.source, entry.kind, entry.repo, entry.commit, entry.tool_expectation
        );
    }

    // Act 2 (fake, clearly labelled): one claims-ledger stub row written
    // to a scratch ledger and read back — the HM-33 stub's shape (HM-65
    // owns the real ledger). The scripted row carries fixture data, never
    // a real toolchain claim.
    let scratch = std::env::temp_dir().join(format!(
        "xtask-example-ci-macos-corpus-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch dir is creatable");
    let fake_ledger = scratch.join("fake-ledger.jsonl");
    let fake_row = LedgerRow {
        entry: String::from("hello-macos"),
        commit: String::from("0000000000000000000000000000000000000000"),
        host: String::from("aarch64-apple-darwin"),
        xcode_version: String::from("FAKE Xcode 00.0 (scripted example row)"),
        attempt: 1,
        reproducible: true,
        differing: Vec::new(),
        claim: String::from("r0-swiftpm-app"),
        seconds: None,
    };
    let line = corpus::append_ledger(&fake_ledger, &fake_row).expect("the fake row appends");
    eprintln!("--- fake ledger row (scripted): {line}");
    let rows = corpus::read_ledger(&fake_ledger).expect("the fake ledger reads back");
    eprintln!("--- fake ledger read back: {} row(s)", rows.len());
    let _ = std::fs::remove_dir_all(&scratch);

    // Act 3 (real): the corpus run on THIS host. On a non-macOS host the
    // run refuses with the A1 verdict before any entry work; on macOS it
    // performs the real R0 double-build over the pinned SwiftPM sample.
    let ledger = scratch.join("real-ledger.jsonl");
    let driver = RealDriver::new();
    let mut runner = |request: &hbr_exec::ToolRequest| driver.run(request);
    eprintln!("--- cargo xtask corpus run (on this host) ---");
    match corpus::run(
        &root,
        None,
        Some(&ledger),
        corpus::DEFAULT_ATTEMPTS,
        &mut runner,
    ) {
        Ok(verdict) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("the verdict serializes")
            );
            if verdict.refused {
                eprintln!("--- refused on this host (the A1 verdict above) — demo complete");
            } else if verdict.reproducible {
                eprintln!("--- the corpus run passed R0 over the pinned sample");
            } else {
                eprintln!("--- the corpus run REGRESSED (see the diff report) — demo complete");
            }
        }
        Err(error) => {
            eprintln!("{}", error.diagnostic().message());
            std::process::exit(1);
        }
    }
}
