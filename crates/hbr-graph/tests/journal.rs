//! Journal contract tests after the HM-11/ADR-0007 migration: the journal
//! lives in `hbr-events`, one file per build at
//! `<cache>/journals/<build-id>.ndjson`, and the scheduler emits typed
//! [`hbr_events::Event`]s — the v1 §9 string schema is superseded
//! (superset reported in the PR drift section).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, KeyBuilder};
use hbr_diag::Diagnostic;
use hbr_events::{BuildId, Event, EventSink, Journal, JournalReader};
use hbr_graph::{Action, ActionGraph, ActionId, ActionOutput, CasCache, ExecCtx, Scheduler};

fn scratch(label: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-graph-journal-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A fake action whose output payload derives from its id.
struct FakeAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    behavior: Result<&'static [u8], Diagnostic>,
    log: Arc<Mutex<Vec<String>>>,
}

impl FakeAction {
    fn new(id: &str, deps: &[&str], log: Arc<Mutex<Vec<String>>>) -> Self {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("journal-test-toolchain")
            .sdk_fingerprint("journal-test-sdk")
            .arg(ArgToken::lit("fake"))
            .arg(ArgToken::lit(format!("@repo/{id}")))
            .build();
        FakeAction {
            id: ActionId::new(id).expect("valid id"),
            key: ActionKey::of(&preimage),
            deps: deps
                .iter()
                .map(|d| ActionId::new(*d).expect("valid dep id"))
                .collect(),
            behavior: Ok(b"payload"),
            log,
        }
    }

    fn failing(mut self, diagnostic: Diagnostic) -> Self {
        self.behavior = Err(diagnostic);
        self
    }
}

impl Action for FakeAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> hbr_graph::ActionKind {
        hbr_graph::ActionKind::compile()
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.log.lock().expect("log lock").push(self.id.to_string());
        match self.behavior {
            Ok(payload) => Ok(ActionOutput {
                payload: payload.to_vec(),
            }),
            Err(ref diagnostic) => Err(diagnostic.clone()),
        }
    }
}

fn build_id(label: &str) -> BuildId {
    BuildId::parse(label).expect("valid test build id")
}

#[test]
fn journal_lives_at_cache_journals_build_id_ndjson() {
    let cache = scratch("path");
    let id = build_id("build-42");
    let journal = Journal::open(&cache, &id).expect("journal opens");
    let expected: PathBuf = cache.join("journals").join("build-42.ndjson");
    assert_eq!(journal.path(), expected, "the journal layout is unchanged");
    assert!(expected.is_file(), "the journal file exists after open");
    assert_eq!(journal.build_id().as_str(), "build-42");
}

#[test]
fn scheduler_journals_every_state_change_as_typed_events() {
    let cache = scratch("states");
    let id = build_id("states-build");
    let journal = Journal::open(&cache, &id).expect("journal opens");
    let log = Arc::new(Mutex::new(Vec::new()));

    let mut graph = ActionGraph::new();
    for action in [
        FakeAction::new("clang:main.o", &[], Arc::clone(&log)),
        FakeAction::new("swiftc:App.swift", &["clang:main.o"], Arc::clone(&log)).failing(
            Diagnostic::new(
                hbr_diag::Code::new(204),
                "action panicked: swiftc:App.swift",
                "fix the action implementation",
            ),
        ),
    ] {
        graph.add(Arc::new(action)).expect("added");
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime builds")
        .block_on(async {
            Scheduler::new(
                Arc::new(graph),
                Arc::new(CasCache::new(
                    Arc::new(CasStore::open(&cache).expect("store opens")),
                    ActionCache::open(&cache).expect("action cache opens"),
                )),
                Arc::new(journal),
                2,
                id.clone(),
                &cache,
            )
            .run()
            .await
            .expect("the scheduler runs")
        });

    let entries = JournalReader::read_all(&cache.join("journals").join("states-build.ndjson"))
        .expect("replay");
    let kinds: Vec<&str> = entries.iter().map(|entry| entry.event.kind()).collect();
    // Every state change of both actions is journalled, in order.
    assert_eq!(
        kinds,
        [
            "action_reason", // clang:main.o (HM-15: every executed action
            // carries a Reason — first_build)
            "cache_miss",    // clang:main.o (cold store)
            "action_start",  // clang:main.o
            "action_end",    // clang:main.o
            "action_reason", // swiftc:App.swift (first_build)
            "cache_miss",    // swiftc:App.swift
            "action_start",  // swiftc:App.swift (deps sorted)
            "diagnostic",    // swiftc:App.swift failed
        ],
        "typed events cover the whole run: {kinds:?}"
    );
    assert_eq!(entries[0].build_id.as_str(), "states-build");
    assert!(entries[0].ts_ms > 0, "the envelope carries a ts stamp");

    // The action_start event carries the sorted dependency ids (the trace
    // exporter's flow input).
    let Event::ActionStart { deps, .. } = &entries[6].event else {
        panic!("action_start at index 6");
    };
    assert_eq!(
        deps.iter().map(String::as_str).collect::<Vec<_>>(),
        ["clang:main.o"]
    );

    // The failure surfaces with its HBR code.
    let Event::Diagnostic { code, .. } = &entries[7].event else {
        panic!("diagnostic at index 7");
    };
    assert_eq!(code, "HBR-0204");
}

#[test]
fn journal_appends_across_opens() {
    let cache = scratch("append");
    let id = build_id("append-build");
    {
        let journal = Journal::open(&cache, &id).expect("opens");
        journal.emit(Event::BuildStart);
    }
    {
        let journal = Journal::open(&cache, &id).expect("opens again");
        journal.emit(Event::BuildEnd { ok: true });
    }
    let entries = JournalReader::read_all(&cache.join("journals").join("append-build.ndjson"))
        .expect("journal readable");
    assert_eq!(entries.len(), 2, "events append, never truncate");
}

#[test]
fn journal_open_failure_is_hbr_1101() {
    let cache = scratch("fail");
    let id = build_id("fail-build");
    let journal = Journal::open(&cache, &id).expect("opens");
    let path = journal.path().to_path_buf();
    drop(journal);
    // Replace the journal file with a directory: the next open must fail
    // with the registered code instead of panicking.
    std::fs::remove_file(&path).expect("remove journal file");
    std::fs::create_dir_all(&path).expect("blocker dir");
    let error = Journal::open(&cache, &id).expect_err("open on a directory fails");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-1101",
        "journal io errors live in hbr-events since the ADR-0007 migration"
    );
}
