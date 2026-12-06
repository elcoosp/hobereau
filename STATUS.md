# STATUS.md — session handoff (2026-12-06)

## What was completed this session

Two plan milestones landed on top of a clean `e6886e05219ac3c2bf45b534b6f69004ed18f4e2` tree:

1. **HM-07 — `hbr-exec`: ToolDriver, RealDriver, process groups, env policy**
   (`milestones/HM-07.md`, status `todo` → implemented in full; milestone file
   NOT flipped to done — the session protocol leaves Progress-log updates and
   status flips to the human-merge step, and this session ships uncommitted).
2. **HM-08 — `hbr-fixtures`: FakeDriver on the new seam, FixtureTree, proptest
   strategies** (`milestones/HM-08.md`, implemented in full, same caveat).

No commits were made; the whole session is left dirty and packaged for
`ship.toml` (one conventional commit per file, dependency-ordered).

### HM-07 specifics

- New production crate `crates/hbr-exec` (the D1/F11 fix): `ToolDriver` trait
  + `ToolRequest {argv, env, cwd, stdin, timeout, limits, tag}` +
  `ToolResponse {exit, signal, stdout, stderr, dur}`; `RealDriver` spawns each
  child as its own process group, kills timed-out children **with the whole
  group** via `rustix::process::kill_process_group` (ADR-0005 leaf, already in
  Cargo.lock), caps output with mandatory spill-to-file, feeds stdin, applies
  `env_clear()` + whitelist exactly; `RunningTool` cancellable handle;
  `JobHook`/`JobToken` jobserver seam for HM-13; `EnvPolicy` whitelist value
  type that refuses `HBR_*`; `RecordingDriver` renders deterministic NDJSON
  (no wall-clock field; root-relative cwd; BLAKE3 stream digests).
- Registry: hbr-exec block **HBR-1006..1099** appended (codes 1006..1015);
  xtask block narrowed to its five existing codes (1001..1005). Codes never
  renumbered; `cargo xtask codegen` regenerated `codes.rs` (95 constants).
- TDD evidence: `tests/pins.rs` + `tests/units.rs` written first (red =
  E0432 unresolved imports), then the implementation (green). The A3 test
  caught a real bug mid-cycle: a derived `Default` on `OutputLimits` would
  have capped streams at zero bytes and silently discarded output — replaced
  with an unlimited default (P2).
- Acceptance pins A1–A4 all encoded with verbatim plan quotes; A1 is a
  repository scan test (zero non-comment `process::Command` outside
  hbr-exec; `xtask/` exempted with rationale); A2 proves the group kill
  reaches the background group member via `/proc/<pid>` (Linux = T2 platform).

### HM-08 specifics

- `FakeDriver`/`ScriptStep` now implement the hbr-exec trait (seam types
  re-exported from `crates/hbr-fixtures/src/driver.rs`, so legacy import
  paths keep compiling). v1 scripted-compile tests kept and re-pinned to the
  HM-08 A2 quote.
- New `src/tree.rs` (`FixtureTree`, A4 two-roots) and `src/strategies.rs`
  (proptest strategies for tokens/settings/argv; `proptest` is named by the
  milestone). New tests: `tests/fixtures_v2.rs` (A1 determinism over every
  builder, A3 golden modes, A4 two roots, `object`-crate parseability of the
  Mach-O/archive builders), `tests/strategies.rs` (property tests).

### Refactors performed (old architecture → new plan)

- `crates/hbr-toolchain/src/driver.rs` (v1 RealDriver) **deleted**, together
  with `tests/real_driver.rs`; toolchain now depends on hbr-exec (prod) and
  hbr-fixtures (dev) — the v2 rule `hbr-toolchain <- diag, fs, exec` holds and
  the F11 flaw is fixed for the flagged crate.
- `hbr-link` src imports `FixtureSet` from `hbr-fixtures` directly (its
  legacy probe shape persists until HM-26; fixtures moved to its prod deps
  with a rationale comment — edge unchanged in substance since it existed
  through the removed toolchain re-export).
- All legacy `ToolRequest`/`ToolResponse` struct literals across
  compile/link/cli/bundle/swiftpm got `..Default::default()` (seam fields are
  additive; `patch_literals.py` did the sweep — two misfires were repaired by
  hand in `compile_fake_app.rs`/`link_double.rs`).

## Current state

- Gates green locally: fmt ✅, clippy pedantic `-D warnings` ✅ (0 errors,
  including pre-existing debt in hbr-diag/hbr-fs/hbr-graph/xtask that this
  session had to clear), suppression grep ✅, `cargo test --workspace
  --all-features` ✅, `cargo test --benches` ✅, codegen drift test ✅.
- Not run locally (CI owns them): G4 `cargo deny` (no cargo-deny binary in
  sandbox), G7 MSRV `cargo +1.90 check`. `proptest` (MIT/Apache-2.0, named by
  HM-08) and `rustix` (already in lock) are the only new edges; justify in
  PR body (done — `.github/pr-body.md`).
- `cargo xtask gates` needs cargo-deny for G4; everything else passes.

## Explicitly left undone (next session's queue)

1. **Flip `milestones/HM-07.md` and `milestones/HM-08.md` to `status: done`
   and append Progress-log lines** once the PR merges (C.1 step 7; left to
   the merge step so the milestone files ride their own docs commit).
2. **HM-09 is the next eligible milestone** (hbr-cas I: ActionKey v1 binary
   TLV preimage, deps HM-04 ✅ + HM-06 ✅). It is a *needs-refactor*: legacy
   `crates/hbr-cas/src/key.rs` still hashes a canonical JSON preimage (v1);
   D2 replaces it with the tagged binary TLV + typed ArgTokens. Start by
   reading `crates/hbr-cas/src/key.rs`, `benches/cas.rs`, the cas tests, and
   `docs/adr/0002-action-key-tlv-preimage.md`; the `hbr-cli` pipeline and
   `hbr-graph` action.rs consume `ActionKey`/`KeyInput` and must be rewired.
3. ROADMAP.md B.1/B.2 is stale (claims 2 done; 8 actually done). Only a docs
   milestone may edit it — propose the refresh in the next PR Drift section.
4. The 10xx registry-range reconciliation note (xtask 1001..1005 / hbr-exec
   1006..1099 vs A.5) should land in a docs milestone.

## Step-by-step instructions for the next agent

1. Read this file, then `milestones/HM-09.md` fully (front matter included).
2. Skim `docs/adr/0002-action-key-tlv-preimage.md` and
   `crates/hbr-cas/src/key.rs` (the v1 JSON preimage) — the milestone
   replaces it; keep `ActionKey`'s public surface (`key()`/`KeyInput`) stable
   for `hbr-cli/src/pipeline.rs` and `hbr-graph/src/action.rs`.
3. Run `cargo xtask gates` to confirm the baseline is green on the merged
   tree before touching anything.
4. TDD: write the failing contract tests quoting HM-09's pins verbatim
   (round-trip, domain separation, exclusions-by-construction), then
   implement the TLV encoder in `crates/hbr-cas/src/key.rs` (or a new
   `preimage.rs`), regenerate nothing (no registry codes unless an error enum
   is added — HM-09 lists none), rewire consumers, add a bench next to
   `benches/cas.rs` if a budget is named, keep the `cas_roundtrip` example
   green.
5. Update the two milestone files' Progress logs (HM-07/HM-08) in the same
   session, per C.1 step 7.

## Dev-loop artifacts (not deliverables)

- `/home/z/my-project/scripts/patch_literals.py` — the seam-literal sweep.
- `/home/z/my-project/scripts/clippy_converge.py` — the pedantic-debt
  convergence loop (clippy --fix + doc_markdown backticks + assert-forms).
- The `core` crash dump and `proptest-regressions/` written during the loop
  were deleted before packaging.
