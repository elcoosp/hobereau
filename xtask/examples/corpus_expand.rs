//! The HM-120 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): drives the compatibility scoreboard
//! end to end — the expanded manifest validation (A1), the scoreboard
//! build over synthetic ledger rows with the gaps ratchet (A2/A3/A4), and
//! the real `cargo xtask corpus report` verdict over the checked-in
//! ledger.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p xtask --example corpus_expand
//! ```

use std::path::PathBuf;

use xtask::corpus::{self, CorpusEntry, LedgerRow};
use xtask::scoreboard::{self, GapEntry};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("the xtask crate lives inside the workspace");

    // Act 1 (real): the expanded manifest validates — at least 12 projects
    // across the categories, each pinned by SHA with license metadata (A1).
    let entries: Vec<CorpusEntry> = match corpus::load_manifest(&root, None) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("{}", error.diagnostic().message());
            std::process::exit(1);
        }
    };
    let mut categories: Vec<&str> = entries.iter().map(|e| e.category.as_str()).collect();
    categories.sort_unstable();
    categories.dedup();
    eprintln!(
        "--- corpus manifest ok: {} entries across {} categories ({})",
        entries.len(),
        categories.len(),
        corpus::MANIFEST_SCHEMA
    );
    for entry in &entries {
        eprintln!(
            "    {} [{} {}] {} @ {} licensed {}",
            entry.id, entry.category, entry.kind, entry.repo, entry.commit, entry.license
        );
    }

    // Act 2 (fakes): a synthetic ledger in a scratch dir — one project
    // passes with a timed reference (the speedup publishes), one regresses
    // under an assigned gap (known-gap), one regresses unassigned (the
    // check breaks, A3) — then the gaps ratchet shrinks the stale gap and
    // never adds one (A4).
    let scratch = std::env::temp_dir().join(format!("hobereau-hm120-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch dir is creatable");
    let ledger = scratch.join("ledger.jsonl");
    let mut row = |entry: &str, attempt: usize, reproducible: bool, seconds: f64| LedgerRow {
        entry: String::from(entry),
        commit: String::from("0000000000000000000000000000000000000000"),
        host: String::from("aarch64-apple-darwin"),
        xcode_version: String::from("FAKE Xcode 00.0 (scripted example rows)"),
        attempt,
        reproducible,
        differing: Vec::new(),
        claim: String::from("r0-swiftpm-package"),
        seconds: Some(seconds),
    };
    let rows = vec![
        row("swift-nio", 1, true, 41.5),
        row("vapor", 1, false, 33.0),
        row("wikipedia-ios", 1, false, 120.0),
    ];
    rows.iter()
        .chain(std::iter::once(&LedgerRow {
            entry: String::from("swift-nio"),
            commit: String::from("0000000000000000000000000000000000000000"),
            host: String::from("aarch64-apple-darwin"),
            xcode_version: String::from("FAKE Xcode 00.0 (scripted example rows)"),
            attempt: 1,
            reproducible: true,
            differing: Vec::new(),
            claim: String::from(corpus::REFERENCE_CLAIM),
            seconds: Some(190.0),
        }))
        .for_each(|fake| {
            corpus::append_ledger(&ledger, fake).expect("the fake row appends");
        });
    let gaps_path = scratch.join("gaps.toml");
    std::fs::write(
        &gaps_path,
        "schema = \"corpus-gaps-v1\"\n\n[[gap]]\nid = \"vapor\"\nmilestone = \"HM-42\"\n",
    )
    .expect("the fake gaps file writes");
    let gaps = scoreboard::parse_gaps(
        &std::fs::read_to_string(&gaps_path).expect("the fake gaps file reads"),
    )
    .expect("the fake gaps file parses");
    // A manifest-sized entry list keeps the demo's verdict honest about the
    // projects it did not fake rows for.
    let demo_entries: Vec<CorpusEntry> = {
        let mut demo: Vec<CorpusEntry> = entries
            .iter()
            .filter(|entry| entry.id == "swift-nio" || entry.id == "vapor")
            .cloned()
            .collect();
        demo.push(CorpusEntry {
            id: String::from("wikipedia-ios"),
            kind: String::from("xcodeproj-app"),
            source: String::from("external"),
            repo: String::from("https://github.com/wikimedia/wikipedia-ios"),
            commit: String::from("0000000000000000000000000000000000000000"),
            license: String::from("MIT"),
            tool_expectation: String::from("Xcode 15+"),
            category: String::from("UIKit with storyboards"),
            reference: None,
        });
        demo
    };
    let verdict = scoreboard::build_report(&demo_entries, &rows, &gaps, &root);
    eprintln!("\n--- scoreboard over the scripted rows (A2/A3) ---");
    println!("{}", scoreboard::render_markdown(&verdict));
    eprintln!(
        "--- check verdict: ok={} (unassigned failures: {:?} — the A3 break) ---",
        verdict.ok, verdict.unassigned_failures
    );
    let removed = scoreboard::refresh_gaps(&ledger, &gaps_path).expect("the refresh runs");
    let shrunk = std::fs::read_to_string(&gaps_path).expect("the shrunk ratchet reads");
    eprintln!(
        "--- gaps refresh removed {:?}; the ratchet now:\n{shrunk}--- (A4: only shrinks) ---",
        removed
    );
    let _ = std::fs::remove_dir_all(&scratch);

    // Act 3 (real): the scoreboard over the checked-in ledger. Before the
    // first nightly run it is empty: every project publishes `not-run`
    // honestly, the check passes, and `corpus/report.md` is written.
    eprintln!("\n--- cargo xtask corpus report (over the checked-in ledger) ---");
    let checked_rows = if root.join(corpus::DEFAULT_LEDGER).is_file() {
        corpus::read_ledger(&root.join(corpus::DEFAULT_LEDGER)).expect("the ledger reads back")
    } else {
        Vec::new()
    };
    let checked_gaps = scoreboard::parse_gaps(
        &std::fs::read_to_string(root.join(scoreboard::DEFAULT_GAPS))
            .unwrap_or_else(|_| String::from("schema = \"corpus-gaps-v1\"\n")),
    )
    .expect("the checked-in gaps ratchet parses");
    let real_verdict = scoreboard::build_report(&entries, &checked_rows, &checked_gaps, &root);
    eprintln!(
        "--- the real scoreboard: {} projects, {} ledger rows, ok={}",
        real_verdict.projects.len(),
        checked_rows.len(),
        real_verdict.ok
    );
    for project in &real_verdict.projects {
        eprintln!(
            "    {} [{}] {} (r0: {}, speedup: {}, assigned: {})",
            project.id,
            project.category,
            project.status,
            project.r0,
            project
                .speedup
                .map(|s| format!("{s:.2}x"))
                .unwrap_or_else(|| String::from("n/a")),
            project.assigned
        );
    }
    let written =
        scoreboard::write_report(&root, None, &scoreboard::render_markdown(&real_verdict))
            .expect("the real scoreboard writes");
    eprintln!("--- written {}", written.display());
    eprintln!(
        "\nGapEntry demo note: the scripted gaps file named HM-42 (the explicit-module \
              milestone that owns a SwiftPM-graph gap); the real assignments land via \
              human edits when the nightly records failures."
    );
}
