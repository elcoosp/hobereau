# STATUS.md — hobereau handoff (session of 2026-12-07, second session)

## What was completed this session

Two milestones, both green end-to-end (G0-G6 + allow-grep + benches), executed
on branch `feat/hbr-events-and-graph-v2` (tree left dirty, no commits):

- **HM-11 — hbr-events: event model, journal, Perfetto export** (was
  `missing`: no crate, zero commits). New crate `crates/hbr-events`:
  - `Event` enum v1 — superset of v1 §9: `build_start`, `build_end`,
    `action_start` (with sorted `deps` for trace flows), `action_end`,
    `cache_hit`/`cache_miss` with `CacheTier` (Local|Remote), `fallback`,
    `diagnostic`, `tool_exec` (argv digest, exit, dur_ms, maxrss_kb),
    `phase`, `resource_sample`, plus **`Extension { kind, fields }`** — the
    A2 forward-compatibility carrier (unknown kinds/fields preserved
    verbatim, round-trip lossless).
  - `Entry` envelope (`schema: 1`, observational `ts_ms`, `build_id`);
    sorted-key JSON wire form; reader strips envelope keys before decoding.
  - `Journal` = "EventSink trait over a cheap MPSC": `std::sync::mpsc` +
    writer thread, one flushed NDJSON line per event at
    `<cache>/journals/<build-id>.ndjson`; emits never block/fail; io errors
    become `HBR-1102` notes via `take_write_errors`; `close()`/`Drop` drain
    and join synchronously (tests must close before reading the file).
  - `JournalReader::read_all` — tolerant replay (unknown → `Extension`;
    unknown fields on known kinds ignored on decode, never stripped on
    disk; corrupt lines = hard `HBR-1103` with line numbers).
  - `Redactor`/`RedactingSink` (A4; HM-79 will register credentials here),
    `export_perfetto`/`validate_trace` (A3; worker lanes per sorted action
    id, dependency flow events from `ActionStart.deps`, exporter validates
    its own output), `TracingBridge` (tracing Layer → `Extension` events),
    `BuildId::now` (time-sortable: 12-hex millis + counter + pid).
  - Registry: block `hbr-events` HBR-1101..1199 appended,
    `cargo xtask codegen` regenerated `codes.rs` (102 constants).
  - Pins A1-A4 in `tests/pins.rs` (quoted verbatim), golden
    `tests/golden/perfetto.golden.json` (`HBR_UPDATE_GOLDENS=1`), bench
    group `events_*` (~2.7 µs/event through the MPSC), example
    `examples/journal_replay.rs`.
- **HM-12 — hbr-graph I** (was `needs-refactor`: legacy v1 §5.3 model). The
  legacy crate was refactored to the v2 A.6 contract, no shims kept:
  - `Action` trait v2: `kind()` → `#[non_exhaustive] ActionKind` (pub
    constructors `compile()…custom()` — outside impls match with wildcard),
    `inputs()` → `ActionInput::{File(PathToken), Blob(Digest),
    Output{action, slot}}`, `outputs()` → `OutputSlot { index, path }`
    (token paths), defaulted `weight()`/`cost_hint()`.
  - Validation: output-conflict detection (HM-12 A3 → **new `HBR-0205`**,
    appended to `registry.toml` + codegen), cycle diagnostics now name the
    **path** in edge order (`a -> c -> b -> a`, smallest-dep walk over Kahn
    leftovers) instead of the v1 sorted-members list.
  - `plan_dot` (deterministic DOT, sorted nodes/edges, DOT quoting) +
    `plan_json` gained `kind`/`outputs`/`weight`/`cost_hint_ms` (golden
    refreshed); graph bench gained `plan_dot_24_chain`.
  - **ADR-0007 migration executed**: the scheduler journals typed events
    through `hbr-events` (`CacheHit/CacheMiss` tier Local, `ActionStart`
    with deps, `ActionEnd`, `Diagnostic`); the v1 `journal.rs`
    (`JournalEvent`, §9 field order) is **deleted**; `HBR-0203` stays
    allocated but unused (journal io is `HBR-1102` now).
  - Consumers rewired minimally: hbr-compile action impls declare kinds;
    hbr-link `LinkSession` emits typed events (backend evidence rides in a
    `link_backend` **Extension** event on start+end; fallbacks/diagnostics
    are native `Fallback`/`Diagnostic`; `build_id` field removed from the
    session; serde_json moved to main deps); hbr-cli pipeline journals
    typed events and opens `BuildId::now()` journals. Consumer test pins
    updated from v1 `event`/`backend` wire keys to the typed `kind` shape.
- Micro-debt cleaned: broken `[FsError]` intra-doc link in
  `crates/hbr-fs/src/volume.rs` (would trip CI G6 `-D warnings`);
  duplicated `assert_eq!(graph.len(), 0)` in `graph.rs` tests.
- Milestone deliverables updated per C.1: `milestones/HM-11.md` and
  `HM-12.md` status → done + one Progress-log line each. HM-07..HM-10 front
  matter still says `todo` (done in code) — left as reported drift.

## Architectural decisions made

- No compat shim anywhere: the v1 §9 schema is deleted, not bridged.
- `Extension` is the additive-schema mechanism: foreign/future kinds land
  preserved; native kind strings must never be shadowed by extensions.
- Backend evidence for links is an extension event (`link_backend`), not a
  new native field — native fields stay the plan's closed superset.
- The journal's MPSC is unbounded with synchronous drain-on-drop; bounded
  backpressure is deliberately deferred to HM-13's scheduler design.
- Perfetto ts = ms×1000 with journal order inside a millisecond; finer
  stamps would be a schema addition (HM-65 can ask).
- Wall clock only in `ts_ms` and `BuildId::now` (plan line respected).

## Gate state (verified this session)

`cargo fmt --all --check` PASS; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors/0 warnings;
allow/expect/cfg_attr grep over crates/ + xtask/ = 0 hits; `cargo test
--workspace --all-features --no-fail-fast` 87 suites ok / 0 failed;
`cargo test --workspace --benches` exit 0; `cargo doc --workspace
--no-deps` 0 warnings. Build env tip unchanged: export
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` (sandbox disk ~10 GB).
Gotcha discovered this session: tests that read a journal file must
`close()` (or drop) the journal first — the writer thread drains
asynchronously.

## Explicitly left undone (next milestones)

- **HM-13 (hbr-graph II) is next**: scheduler, cache short-circuit
  rework, cancellation, jobserver. The HM-12 waves scheduler remains the
  interim executor. Read `milestones/HM-13.md` first; its deps (HM-12,
  HM-10, HM-07, HM-11) are all done in code now.
- HM-14/15 (two-level keys, early cutoff, persistent state) and the legacy
  v1 crates (hbr-model, hbr-swiftpm, hbr-compile, hbr-link, hbr-bundle,
  hbr-cli) still implement the archived architecture with stale
  §-citations; they are rewritten by their own milestones — do not
  mass-edit their docs outside a milestone (C.8).
- HM-11 tracing bridge currently forwards foreign events as extensions
  only; richer span→event mapping can grow with HM-64 (profile) needs.
- Bounded journal backpressure (see decisions) — HM-13 candidate.

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-13.md`, plus `crates/hbr-graph/src/schedule.rs` (the
   interim waves scheduler you will replace) and
   `crates/hbr-events/src/journal.rs` (the sink it emits into).
2. First micro-step (TDD red): create `crates/hbr-graph/tests/hm13_pins.rs`
   quoting HM-13's acceptance pins verbatim; `cargo test -p hbr-graph` must
   fail before the scheduler rewrite lands. The scheduler emits through
   `hbr_events::EventSink` today — keep that seam.
3. Keep consumer churn inside hbr-graph: hbr-cli/hbr-compile/hbr-link only
   touch the scheduler via `Scheduler::new(graph, cas, journal, jobs,
   BuildId, scratch_root)` — if the signature changes, update those call
   sites plus their tests in the same session.
4. Registry codes for HM-13 belong in the graph block (HBR-0206+); run
   `cargo xtask codegen` after any `registry.toml` append.
5. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`, `cargo test
   --workspace --benches`, the allow/expect grep, `cargo doc --workspace
   --no-deps` (0 warnings), and every touched example run once.
6. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
   this file. Tests that read journals must close them first.
