# STATUS.md — hobereau handoff (session of 2026-12-08, twelfth session)

> Session twelve summary: **HM-27 shipped** (hbr-link II: PeregrineLinker via
> pgr CLI — the pgr argv tail (`-cache`/`-verify`/`--time-json`/`--trace`)
> over the shared ld64-shaped body, the `peregrine.lock` pin gate, the
> contract-minimum upstream-gap gate, the optional `pgr-verify --strict`
> probe face, the `--time-json`/`--trace`/`-dependency_info` parsers
> journalled into events, five new registry codes HBR-0710..0714 — green
> end-to-end, tree left dirty, no commits). The session verified the
> session-eleven handoff and found it **stale in the other direction**:
> HM-26 had already landed in commits (`c40800b`..`c6bc1fd`, 16:05 vs the
> 14:39 status commit) and its pins were re-verified (A1-A3 in
> `tests/hm26_pins.rs`, golden, example, bench — all passing) before HM-27
> was picked. Registry now 145 constants (HBR-0710..0714 added). Next
> milestone: **HM-28 (hbr-link III: deterministic ar writer and lipo;
> depends HM-26 — done)**. `ship validate` must be run on the dirty tree.

## What was completed this session

One milestone, full TDD per pin, all gates green, tree dirty:

- **HM-27 — hbr-link II: PeregrineLinker via pgr CLI** (the v1-era crate
  already carried `PeregrineLinker::locate`/probe/link and the backend
  policy, migrated to the v2 seam during the HM-26 session, but the pgr
  CLI mapping, the machine-output parsers, the pin, the upstream-gap
  register and the HM-27 pin tests were `missing`):
  - `crates/hbr-link/src/request.rs`: `build_pgr_argv` — the ld64-shaped
    body (elements 1-16, unchanged) plus the peregrine tail in documented
    order: `-cache <dir>` (the HM-27 scope's `<cache>/pgr-cache` lane),
    `-verify`, `--time-json <path>`, `--trace <path>`. With
    `PgrLinkOptions::default()` the pgr argv is byte-identical to
    `build_ld64_argv` (one request surface, no existing pin moves).
  - `crates/hbr-link/src/peregrine.rs`: `PgrLinkOptions` (cache_dir,
    verify_gate, time_json, trace, strict_probe, pin),
    `PeregrineLinker::with_options`; the probe is now version → pin →
    contract minimum → fixture link → object parse → optional
    `pgr-verify --strict` (sibling binary beside pgr; missing verifier or
    failing strict run = `HBR-0703` fail closed). `MIN_CONTRACT_VERSION =
    "0.22.0"`; a below-minimum pgr is `HBR-0714` (upstream gap
    `pgr-min-version`). `LinkerCaps.version` is the parsed release token
    (the pin and minimum gates consume it). `link` parses the machine
    outputs after a successful run; any unreadable output fails the link
    closed (`HBR-0710`/`0711`/`0713`).
  - `crates/hbr-link/src/time_json.rs` (new): `parse_time_json` →
    `TimeReport { rows: Vec<LinkPhase>, notes }` (the documented M58
    interchange: phase token, detail kind, wall µs, permille share,
    notes) and `parse_trace_json` → `Vec<TraceSpan>` (Chrome-trace
    complete events, other faces tolerated).
  - `crates/hbr-link/src/dep_info.rs` (new): `decode_dependency_info` →
    `DependencyInfo { format_version, linker_version, inputs, missing,
    outputs }` — the ld64-family opcode record peregrine documents
    (0x00 version row leads, 0x10 inputs, 0x11 missing, 0x40 outputs,
    rows sorted by (opcode, path)); the strict reader names byte
    positions on every broken shape. Header constants beyond `zero` are
    NOT hard-coded (upstream gap `dependency-info-header-constants`).
  - `crates/hbr-link/src/pin.rs` (new): `PeregrinePin::load` reads
    `<root>/peregrine.lock` (one version line, `#` comments); drift or a
    malformed pin is `HBR-0712` — forced peregrine fails closed, auto
    falls back with the drift as its reason.
  - `crates/hbr-link/src/gaps.rs` (new): `upstream_gaps()` — the
    append-only register (pgr-min-version, time-json-key-names,
    dependency-info-header-constants); gap hits are typed `HBR-0714`,
    never silent attempts, never peregrine patches (ADR-0013).
  - `crates/hbr-link/src/linker.rs`: `LinkOutput` carries
    `time_report`/`trace_spans`/`dependency_info` (empty for ld64);
    `run_with_argv` extracted (the shared run half) and
    `probe_fixture_link` extracted (returns the fixture output for the
    strict face).
  - `crates/hbr-link/src/session.rs`: `journal_artifacts` emits
    `link_phase` per row + `link_phase_note` per note (A4),
    `link_trace_span` per span, `link_dependency_info` with the decoded
    inputs/outputs (A5 — the discovered-input feed for the HM-14
    consumer); `verify_identity` carries the artifacts.
  - Registry: HBR-0710 `pgr_time_json_invalid`, HBR-0711
    `dependency_info_invalid`, HBR-0712 `peregrine_pin_drift`, HBR-0713
    `pgr_trace_invalid`, HBR-0714 `peregrine_upstream_gap` appended to
    the 07xx block; `cargo xtask codegen` → 145 constants.
  - `examples/link_double.rs` (the named HM-27 deliverable, rewritten):
    full options + pin, double-link verify (`byte_identity = Some(true)`),
    printed parsed rows/notes, decoded dependency inputs, pin-drift and
    upstream-gap fallbacks with reason events, forced-peregrine
    fail-closed with remediation. Zero real tools.
- Pins A1-A5 verbatim in `tests/hm27_pins.rs` (15 tests: A1 fail-closed
  twice — red version probe and garbage probe output, both with no
  fallback event and no ld64 invocation; A2 chosen-backend evidence +
  fallback reason; A3 equality sets `byte_identity` + mismatch
  `HBR-0707` through the peregrine backend; A4 phase events + events
  golden + `HBR-0710`; A5 declared-input equality (record rows are
  sorted by (opcode, path) per the peregrine contract) + truncated
  record naming the byte position; pgr argv canonical order + golden +
  root independence; empty-options identity with the ld64 argv; pin
  green/drift/malformed; upstream-gap register + below-minimum pgr;
  strict gate missing/failing/green; trace events + golden +
  `HBR-0713`).
- HM-27 fixture layer: `tests/common/hm27.rs` (recorded sample loaders,
  the dependency-info record writer, the deterministic payload renderer
  for the events goldens, and the artifact/version/pin/strict setup
  variants) — separate from `tests/common/mod.rs` so each test binary's
  shared module stays fully used (no dead code, no suppressions).
- Goldens: `tests/goldens/pgr_argv_v1.txt`,
  `tests/goldens/pgr_time_json_v1.json` (the recorded interchange
  sample), `tests/goldens/pgr_time_json_events_v1.txt`,
  `tests/goldens/pgr_trace_v1.json`,
  `tests/goldens/pgr_trace_events_v1.txt`.
- Bench added (no budget named by HM-27; kept in the existing target,
  HM-25/26 precedent): `pgr_time_json_parse_64_rows`. Existing benches
  unchanged.

## Architectural decisions made

- **The pgr tail rides after the ld64-shaped body** (elements 17-20):
  the two backends share one request surface and unconfigured options
  render the exact HM-26 argv, so the HM-26 golden and pins are
  untouched and the key contract is unchanged (the key argv strips
  `-syslibroot`; the pgr tail is part of the identity via
  `LinkKeyConfig.backend`).
- **Gate order in the probe**: version → pin → contract minimum →
  fixture link → object parse → strict. Pin drift and upstream gaps
  therefore flow through the existing policy unchanged: forced
  peregrine fails closed (A1), auto falls back with the typed reason
  (A2). No `session.rs` policy code moved.
- **The probe reports the parsed release token** (`pgr 1.2.3
  (peregrine)` → `1.2.3`): the gates need the comparable token. The one
  v1-era test asserting the raw stdout was re-pinned
  (`tests/link.rs`).
- **Upstream gaps are registered data, not guesses**: peregrine v0.22's
  README documents the `--time-json` shape and the dependency-info
  opcode table but not the exact key names / header constants.
  hobereau pins the documented semantics, records the gaps
  (`upstream_gaps()`), refuses a below-contract pgr, and the recorded
  real output from a macOS/CI pgr run is the ratchet that closes them.
- **`peregrine.lock` is a one-line version file** parsed in-crate: the
  `toml` crate's approved-use list covers only the registry and the
  manifest (Cargo.toml §3 comment), so no new dependency and no new
  approved use.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over src/ crates/ tests/ benches/ examples/ build.rs = 0;
`cargo test --workspace --all-features` **739 passed / 0 failed** (was
701; +38 HM-27); `cargo test --workspace --benches` exit 0;
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129; **G7 MSRV `cargo +1.90 check
--workspace --all-targets` exit 0**. Both hbr-link examples run (exit 0).
Build env: rustup/rustc 1.99.1; export `PATH="$HOME/.cargo/bin:$PATH"
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`.
**G4 `cargo deny` NOT run** (cargo-deny not installed in the sandbox;
this milestone adds no external dependency).
**Real pgr NOT run** (no peregrine binary in the sandbox; HM-27's tiers
are T1/T2 only per the milestone front matter; CI owns any real-toolchain
run).
Gotchas for the next session: (1) the HM-27 fixture layer lives in
`tests/common/hm27.rs` and is included only by `tests/hm27_pins.rs` —
`tests/common/mod.rs` is shared by all three binaries and must keep every
item used in each of them; (2) the decoded dependency-info input list is
sorted by (opcode, path) — compare against the sorted declared inputs;
(3) goldens update only with `HBR_UPDATE_GOLDENS=1`
(`pgr_time_json_events_v1.txt` / `pgr_trace_events_v1.txt` render journal
payloads minus the `schema`/`ts_ms`/`build_id` envelope keys); (4) the
strict probe expects a `pgr-verify` sibling file to exist
(`setup_strict` writes one); (5) registry entries stay globally
ascending — 0710..0714 taken, next hbr-link codes start at 0715;
(6) clippy `doc_markdown` fires on bare `byte_identity`/
`-dependency_info` in doc comments — the verbatim pin quotes in
`hm27_pins.rs` A3/A5 sit in plain `//` comments for that reason.

## Explicitly left undone (next milestones)

- **HM-28 (hbr-link III: deterministic ar writer and lipo) is next and
  eligible** (depends HM-26 — done). Read `milestones/HM-28.md` fully
  and inventory the crate against its pins before writing red tests.
- HM-29 (hbr-bundle I) depends HM-10/19/17 — all done; it is the second
  eligible row if HM-28 needs slicing across sessions.
- The HM-23 drift items (conditional settings reach the lowering,
  `.define` label form) and the HBR-0503 remediation text remain open
  follow-ups, not blockers.
- The upstream-gap ratchet (recorded real `--time-json` /
  dependency-info bytes from a real pgr) is CI/macOS work, recorded in
  `crates/hbr-link/src/gaps.rs` and the PR body.
- Milestone front-matter drift untouched per C.8: HM-07..HM-27 say
  `todo` but are implemented (status.md + the PR scoreboard are the
  evidence; a docs milestone or the human merge step marks them).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-28.md` fully, then `crates/hbr-link/src/` — inventory
   what exists vs HM-28's pins (quote each pin verbatim and mark
   done/partial/missing first). The HM-26/HM-27 synthesis pattern and
   `tests/hm27_pins.rs` are the model to follow.
2. First micro-step (TDD red): create
   `crates/hbr-link/tests/hm28_pins.rs` quoting HM-28's pins; the
   not-yet-implemented ones must fail before any change lands.
3. Registry: next hbr-link codes continue the 07xx block at 0715
   (`grep -c MESSAGE crates/hbr-diag/src/codes.rs` = 145).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the `-D
   warnings` doc build, `cargo +1.90 check --workspace --all-targets`,
   `cargo xtask docs-check`, run every touched example once. Leave the
   tree dirty; refresh `ship.toml` (one [[commit]] per dirty file,
   `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and this
   file. Zip = full tracked tree + explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
