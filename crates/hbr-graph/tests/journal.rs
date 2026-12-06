//! HM-04 journal contract tests (docs/ARCHITECTURE.md §12, §9 schema).
//!
//! Pins the NDJSON journal: one file per build at
//! `<cache>/journals/<build-id>.ndjson`, whose lines follow the append-only
//! §9 event schema with the documented field order. The journal is the
//! evidence source for gates and benches (§5.3).

use std::path::PathBuf;

use hbr_graph::{Journal, JournalEvent};

fn scratch(label: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-graph-journal-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

const SECTION9_ORDER: [&str; 10] = [
    "ts_ms",
    "build_id",
    "event",
    "action_id",
    "domain",
    "key",
    "dur_ms",
    "backend",
    "reason",
    "code",
];

#[test]
fn journal_lives_at_cache_journals_build_id_ndjson() {
    let cache = scratch("path");
    let journal = Journal::open(&cache, "build-42").expect("journal opens");
    let expected: PathBuf = cache.join("journals").join("build-42.ndjson");
    assert_eq!(journal.path(), expected, "§5.3 journal layout");
    assert!(expected.is_file(), "the journal file exists after open");
}

#[test]
fn every_line_follows_the_section_9_field_order() {
    let cache = scratch("order");
    let journal = Journal::open(&cache, "order-build").expect("journal opens");

    let mut event = JournalEvent::new(
        "order-build",
        "action_start",
        "swiftc:App/Foo.swift",
        "swiftc",
        "hbr:v1:swiftc:01",
    );
    event.dur_ms = 0;
    journal.write(&event).expect("write");
    let mut end = JournalEvent::new(
        "order-build",
        "action_end",
        "swiftc:App/Foo.swift",
        "swiftc",
        "hbr:v1:swiftc:01",
    );
    end.dur_ms = 12;
    journal.write(&end).expect("write");
    let mut diagnostic = JournalEvent::new(
        "order-build",
        "diagnostic",
        "swiftc:App/Foo.swift",
        "swiftc",
        "hbr:v1:swiftc:01",
    );
    diagnostic.code = "HBR-0004".to_owned();
    diagnostic.reason = "input file vanished".to_owned();
    journal.write(&diagnostic).expect("write");

    let text = std::fs::read_to_string(journal.path()).expect("journal readable");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "one NDJSON line per event");

    for line in &lines {
        let value: serde_json::Value = serde_json::from_str(line).expect("each line is JSON");
        assert_eq!(
            value["build_id"], "order-build",
            "build_id is carried on every event: {line}"
        );
        assert!(value["ts_ms"].is_u64(), "ts_ms is present (observational)");
        let mut previous = 0;
        for field in SECTION9_ORDER {
            let quoted = format!("\"{field}\"");
            let position = line
                .find(&quoted)
                .unwrap_or_else(|| panic!("{field} must appear in every journal line: {line}"));
            assert!(
                position >= previous,
                "field {field} is out of §9 order in {line}"
            );
            previous = position;
        }
    }
    assert!(lines[0].contains("\"action_start\""));
    assert!(lines[1].contains("\"action_end\""));
    assert!(lines[2].contains("\"diagnostic\"") && lines[2].contains("HBR-0004"));
}

#[test]
fn journal_appends_across_opens() {
    let cache = scratch("append");
    {
        let journal = Journal::open(&cache, "append-build").expect("opens");
        journal
            .write(&JournalEvent::new(
                "append-build",
                "cache_hit",
                "a",
                "scan",
                "k1",
            ))
            .expect("write 1");
    }
    {
        let journal = Journal::open(&cache, "append-build").expect("opens again");
        journal
            .write(&JournalEvent::new(
                "append-build",
                "cache_miss",
                "b",
                "link",
                "k2",
            ))
            .expect("write 2");
    }
    let text = std::fs::read_to_string(cache.join("journals").join("append-build.ndjson"))
        .expect("journal readable");
    assert_eq!(text.lines().count(), 2, "events append, never truncate");
}

#[test]
fn journal_open_failure_is_hbr_0203() {
    let cache = scratch("fail");
    let journal = Journal::open(&cache, "fail-build").expect("opens");
    let path = journal.path().to_path_buf();
    drop(journal);
    // Replace the journal file with a directory: the next open must fail
    // with the registered code instead of panicking.
    std::fs::remove_file(&path).expect("remove journal file");
    std::fs::create_dir_all(&path).expect("blocker dir");
    let error = Journal::open(&cache, "fail-build").expect_err("open on a directory fails");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0203");
}
