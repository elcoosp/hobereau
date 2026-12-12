//! HM-64 demo: journals into answers. The demo records a two-build
//! journal through the real [`hbr_events::Journal`] sink, profiles it
//! with [`hbr_events::ProfileReport`] (critical path, cache savings,
//! what-if replay), prints the `profile-report-v1` numbers, writes the
//! self-contained HTML report, and ingests the compiler timing fixtures
//! into per-file attributions. No macOS toolchain is consulted; every
//! seam is the real journal/event model on Linux.
//!
//! Run: `cargo run -p hbr-cli --example profile_report`

use std::path::PathBuf;

use hbr_cli::profile::profile_report;
use hbr_events::{BuildId, CacheTier, Event, EventSink, Journal};

/// A scratch cache dir for the demo (fresh per run).
fn cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cli-profile-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Records the demo build: build 1 runs a diamond (s -> {l, r} -> t);
/// build 2 hits `s` (its recorded cost rides the hit) and re-runs the
/// rest.
fn record_build(journal: &Journal, build: &str, hit_s: bool) {
    let build_id = BuildId::parse(build).expect("build id");
    let start = |journal: &Journal, id: &str, deps: &[&str]| {
        journal.emit(Event::ActionStart {
            action_id: id.to_owned(),
            domain: "swiftc".to_owned(),
            key: format!("hbr:v1:swiftc:{id}"),
            deps: deps.iter().map(|d| (*d).to_owned()).collect(),
        });
    };
    let end = |journal: &Journal, id: &str, ms: u64| {
        journal.emit(Event::ActionEnd {
            action_id: id.to_owned(),
            domain: "swiftc".to_owned(),
            key: format!("hbr:v1:swiftc:{id}"),
            dur_ms: ms,
        });
    };
    journal.emit(Event::BuildStart);
    start(journal, "s", &[]);
    if hit_s {
        journal.emit(Event::CacheHit {
            action_id: "s".to_owned(),
            key: "hbr:v1:swiftc:s".to_owned(),
            tier: CacheTier::Local,
            cost_ms: Some(100),
        });
    } else {
        end(journal, "s", 100);
    }
    start(journal, "l", &["s"]);
    end(journal, "l", 200);
    start(journal, "r", &["s"]);
    end(journal, "r", 150);
    start(journal, "t", &["l", "r"]);
    end(journal, "t", 50);
    journal.emit(Event::BuildEnd { ok: true });
    let _ = build_id;
}

fn main() {
    let dir = cache_dir();
    println!("hbr-cli HM-64 demo — the journal becomes the answer\n");

    // 1. Record two real builds into the journal sink.
    let build_one = BuildId::parse("build-1").expect("build id");
    let build_two = BuildId::parse("build-2").expect("build id");
    let journal_one = Journal::open(&dir, &build_one).expect("journal opens");
    record_build(&journal_one, "build-1", false);
    journal_one.close().expect("journal closes");
    let journal_two = Journal::open(&dir, &build_two).expect("journal opens");
    record_build(&journal_two, "build-2", true);
    journal_two.close().expect("journal closes");
    let journal_path = dir
        .join("journals")
        .join(format!("{}.ndjson", build_two.as_str()));

    // 2. Profile the journal through the same seam the CLI command uses.
    let report = profile_report(
        journal_path.to_str().expect("utf8 path"),
        1,
        Some(dir.join("profile.html").to_str().expect("utf8 path")),
    )
    .expect("the journal profiles");
    println!(
        "- critical path: {} ms over {:?}",
        report["critical_path"]["total_ms"], report["critical_path"]["actions"]
    );
    println!(
        "- cache savings: {} ms (the hit's recorded cost)",
        report["cache_savings_ms"]
    );
    println!(
        "- what-if jobs=1: {} ms (the serial sum); the last build's wall sum is {} ms",
        report["what_if"]["projected_ms"], report["run_ms"]
    );
    println!("- report schema: {}", report["schema"]);
    println!(
        "- HTML report written: {} (self-contained, {} bytes)",
        dir.join("profile.html").display(),
        std::fs::metadata(dir.join("profile.html"))
            .map(|m| m.len())
            .unwrap_or(0)
    );

    // 3. The compiler timing ingestion (A3): the checked-in fixtures
    //    become per-file attributions.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let clang = std::fs::read(manifest_dir.join("../../fixtures/profile/clang-time-trace.json"))
        .expect("fixture reads");
    let clang_report = hbr_events::ingest_clang_time_trace(&clang).expect("trace ingests");
    println!(
        "- clang -ftime-trace: {} ms across {} file(s) ({} event(s) skipped)",
        clang_report.total_ms,
        clang_report.files.len(),
        clang_report.skipped
    );
    let swiftc = std::fs::read(manifest_dir.join("../../fixtures/profile/swiftc-stats.json"))
        .expect("fixture reads");
    let swiftc_report = hbr_events::ingest_swiftc_stats(&swiftc).expect("stats ingest");
    println!(
        "- swiftc stats: {} ms across {} file(s) ({} metric(s) skipped)",
        swiftc_report.total_ms,
        swiftc_report.files.len(),
        swiftc_report.skipped
    );

    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "\ndemo complete: the profile layer turned the recorded journal into the critical path, the cache savings, the what-if replay and per-file compiler attributions."
    );
}
