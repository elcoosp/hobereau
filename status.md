# STATUS.md — hobereau handoff (session of 2026-12-07, fifth session)

> Session five addendum (same day, continued): **HM-16 also shipped** —
> the hbr-toolchain v1 tests were re-pinned to HM-16 A1-A3 (verbatim, in
> the test headers), A4 landed as `ProbeCache` +
> `fingerprint_cached` (`<cache>/toolchain-meta/stat.v1`; warm probe
> re-hashes nothing, warm==cold), `hbr-fixtures::fake_toolchain` builder,
> `examples/probe_fake.rs` and the `toolchain_warm_hm16/warm_fingerprint`
> bench. `milestones/HM-16.md` is done; no registry changes. Next
> milestone after HM-16 remains HM-17 (SDK model) per the ROADMAP order —
> HM-17's pins should be checked against `discover_sdk` in
> `crates/hbr-toolchain/src/probe.rs` first. `ship validate` exits 0
> (24+11 commit blocks).

## What was completed this session

One milestone, all three slices, green end-to-end, tree left dirty (no
commits; `ship.toml` at the repo root carries the one-commit-per-file
plan):

- **HM-15 — hbr-graph IV: early cutoff, persistent state, rebuild
  reasons** (was `missing`: no cutoff, no Reason enum, no record store;
  `ActionInput::Output` was declared but never consumed). Implemented in
  full per `milestones/HM-15.md`, slices a+b+c:
  - **Slice a — constructive-trace keys**: `hbr-cas::DepOutput` +
    `KeyPreimage::with_dep_outputs` (TLV field `DEP_OUTPUTS = 0x07`,
    emitted only when non-empty so HM-14 keys are bit-identical); the
    scheduler re-keys dependents at spawn time from the settled-producers
    map (`dep_outputs_for`), the lookup key = trace key = declared
    preimage + producer output digests; outputs still land under the
    HM-14 concrete key on top of it. `explain`/`explain_diff` cover the
    new field (`KeyField::DepOutputs` names the changed producer).
  - **Slice b — record state + reasons**: `crates/hbr-graph/src/state.rs`
    — `ActionRecord`, `Reason` (the plan's 8 variants, documented
    derivation precedence: Forced > FirstBuild > ToolchainChanged >
    InputChanged > DepOutputChanged > ArgvChanged > cache outcomes),
    `StateStore` at `.hobereau/state/graph.v1` (magic `HBRSG001`, version
    1, BLAKE3 checksum frame, atomic write, HM-04 format conventions).
    Every executed action journals `Event::ActionReason` (additive kind
    `action_reason`; perfetto golden regenerated with
    `HBR_UPDATE_GOLDENS=1`). `Scheduler::{with_state, with_forced}`; state
    is loaded before the run, rewritten after it, GC-on-save drops records
    of removed actions; corrupt state = discard + HBR-0211 + rebuild (A4).
  - **Slice c — A2 stat pass + observability**:
    `CacheProvider::persist` (run-end hook) saves the discovery StatCache
    to `<cache>/stat.v1`; `with_discovery` loads it; a no-change rebuild
    therefore performs **zero re-hashes** (measured by
    `CasCache::stat_rehashes()` in the A2 pin — note the 1 s racy-window
    rule is settled at *record* time, so the A2 test sleeps once before
    the first hash).
  - Registry: HBR-0211 state_invalid, HBR-0212 state_io appended;
    `cargo xtask codegen` → 109 constants.
  - Pins A1–A4 verbatim in `crates/hbr-graph/tests/hm15_pins.rs` (8 tests;
    A1's red state was proven by stashing the scheduler change: the
    changed-output build served a stale dependent hit). The HM-13 journal
    pin (`tests/journal.rs`) was re-pinned to the additive
    `action_reason` events — a documented behavior delta, not a bug.
  - Example `crates/hbr-graph/examples/cutoff_demo.rs` (three builds:
    cold → byte-identical cutoff → `dep_output_changed`). Bench
    `graph_cutoff_hm15/no_op_rebuild_513_cutoff` ≈ 39.9 ms for a 513-action
    no-op rebuild (512 producers + one re-keyed dependent, state attached).
  - Consumer: hbr-cli `pipeline.rs` opens the state store at
    `<repo>/.hobereau/state`.
  - `milestones/HM-15.md` → status done + progress-log line (C.1.7).

## Architectural decisions made

- Re-keying lives in the scheduler (spawn time), not the provider: the
  dependent's declared `key()` remains its identity, the trace key is
  derived where the dep digests are already known. The provider stays
  key-agnostic (`resolve(trace_key, trace_preimage)`), so HM-14's two
  levels compose on top untouched.
- `ArgToken::OutputSlot(n)` numbers stay in argv (declared identity); the
  digests ride in a dedicated sorted preimage field — explainable,
  diffable, and backward compatible with every pre-HM-15 key.
- Reason derivation is a pure function over (previous record, current
  trace preimage, dep-output triples); the cache outcome only fills the
  residual ManifestMiss/CacheMiss case via the new defaulted
  `CacheProvider::manifest_candidates`.
- The stat cache persists at run end through the provider (not the
  scheduler) so out-of-tree providers keep a no-op default.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` clean (allow/expect
grep over crates/ xtask/ = 0); `cargo test --workspace --all-features`
all suites ok (journal + hm15 pins included); `cargo test --workspace
--benches` 20 targets ok; `RUSTDOCFLAGS="-D warnings" cargo doc
--workspace --no-deps` clean; `cargo xtask docs-check` 129/129; bench
numbers above. **G4 `cargo deny` NOT run** (cargo-deny is not installed
in this sandbox; the only new dependency is blake3, already on the
approved list and in the lockfile). Build env: rustup 1.99.1; export
`PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Gotchas for the next session: (1) the stat
cache racy window (1 s) is frozen at record time — sleep BEFORE the first
hash of a file, not before the second build; (2) two producers sharing a
declared key collide in the CAS (HBR-0105) — make argv carry the action
id; (3) `Reason::derive` for preimage-less actions reports
`ArgvChanged` on any declared-key change (the key's internals are not
observable behind the HM-13 seam); (4) adding an Event variant requires
kind()+to_map()+try_from_map()+trace.rs (action_id_of, cat_for,
args_for) + example match arms + pins fixture — the compiler walks you
through all of them; (5) `miss_outcome`/`run_action` in schedule.rs own
the run plumbing — execute() is the resolve/forced router only.

## Explicitly left undone (next milestones)

- **HM-16 (hbr-toolchain I) is next and eligible** (HM-07/08/04 done in
  code), but it is `needs-refactor` per the handoff: its tests pin
  archived v1 ids ("docs/ARCHITECTURE.md §12, HM-06 A1/A2" in
  `tests/probe.rs`/`tests/fingerprint.rs`/`tests/doctor.rs`) and
  `examples/probe_fake.rs` is missing (`doctor_fake.rs` exists). Next
  session must re-pin to HM-16's A1–A4 and add the named example.
- HM-24's hbr-compile still carries the v1 depfile normalizer
  (`crates/hbr-compile/src/depfile.rs`); the plan-faithful parser lives in
  hbr-graph — the legacy crate is needs-refactor for HM-24.
- HM-07..HM-10 front matter still says `todo` (code done) — stale-plan
  drift reported in the PR body, untouched per C.8.
- CLI `--paranoid` flag and SDK/toolchain root wiring land with
  HM-16/17/30 (`DiscoveryConfig` already models them; the HM-15 preimage
  carries `sdk_fingerprint` so nothing else is blocked).
- Bounded journal backpressure still deferred (HM-13 note).
- `cargo deny` not run this session (see above).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-16.md`, then `crates/hbr-toolchain/src/*` and its three
   test files to inventory the v1 pins that must be re-anchored to
   HM-16 A1–A4 (quote each verbatim).
2. First micro-step (TDD red): create `crates/hbr-toolchain/tests/hm16_pins.rs`
   quoting HM-16's A1–A4; `cargo test -p hbr-toolchain` must fail before
   any re-pin lands. A1 pins "never spawns xcrun" (FakeDriver asserts
   zero xcrun calls) — the fixture builder lives in hbr-fixtures (HM-08).
3. Keep the HM-15 seams in mind: `DiscoveryConfig` already models the
   SDK/toolchain roots HM-16 produces; `KeyPreimage` carries
   `toolchain_fingerprint`/`sdk_fingerprint` — the fingerprint output
   feeds straight into the existing fields.
4. Registry codes for HM-16 continue the hbr-toolchain block (HBR-1006+
   exists; check `crates/hbr-diag/registry.toml` before appending);
   `cargo xtask codegen` after any append.
5. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, `cargo doc
   --workspace --no-deps -D warnings`, `cargo xtask docs-check`, run every
   touched example once. Leave the tree dirty; refresh `ship.toml` (one
   [[commit]] per dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file.
