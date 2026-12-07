# status.md — hobereau handoff (session of 2026-12-07)

## What was completed this session

Two milestones, both green end-to-end (G0-G6 + allow-grep; see "Gate state"), plus a
broken-HEAD repair the previous handoff did not know about:

- **HM-09 — hbr-cas I: ActionKey v1 binary canonical encoding** (branch
  `refactor/cas-action-key-tlv-preimage`, needs-refactor verdict → executed as a teardown):
  the v1 canonical-JSON preimage (`KeyInput` + `ActionKey::build(&KeyInput, root)`) is
  **deleted** and replaced by the ADR-0002/TLV contract in `crates/hbr-cas/src/key.rs`:
  five-byte header (`HBRK` magic + `SCHEMA_VERSION`), tagged fields with u64 LE length
  prefixes in canonical order (domain, toolchain fingerprint, SDK fingerprint, argv,
  sorted inputs, sorted settings); typed `ArgToken {Lit, Path(PathToken), Cas(Digest),
  OutputSlot(u32)}`; `KeyBuilder` collects and `ActionKey::of(&KeyPreimage)` hashes;
  `KeyRewriter::rewrite(_argv)` is the only string→token bridge (prefix-map flags
  rewritten, absolute-out-of-root and `..` refused with HBR-0102); `KeyExplain` JSON +
  `explain_diff` name the first differing preimage field. Key string form
  `hbr:v1:<domain>:<blake3-hex>` unchanged. `Domain` extended to the 12 names in HM-09's
  scope line. HM-09 A3's compile-fail half is three ` ```compile_fail ` doctests on
  `ArgToken`/`KeyBuilder` (no trybuild dependency needed). All four consumers rewired
  (hbr-compile ×4 factories, hbr-bundle `state_key` — its `root` arg dropped as
  meaningless, hbr-cli `link_key`) plus their tests/benches/examples; no compat shim kept.
- **HM-10 — hbr-cas II: blob store II** (same branch, feat): content-blob family
  `put_content`/`get_content` (unique-temp + atomic rename, idempotent), **`ActionCache`**
  at `<cache>/ac/v1/<hh>/<hash>` mapping `ActionKey` → **`OutputManifest`** (sorted
  `(relpath, Digest, mode)`, schema v1, tolerant reader, `validate()` refuses escaping
  paths via `PathToken`), **`replay`** fetch+verify-all-before-write, writes modes,
  re-hashes what landed (HM-10 A5); **`verify`** + **`quarantine_content`** move corrupt
  blobs to `<root>/quarantine/<hex>` so the next get is a Miss (A4); mark-sweep takes an
  advisory `File::lock` (`<root>/.gc.lock`) via the new `sweep_hex` core, and
  **`mark_sweep_content`** extends it to content digests; **`stats`**/`CasStats` API.
  New registry codes HBR-0109/0110/0111 appended to `crates/hbr-diag/registry.toml` and
  `cargo xtask codegen` regenerated `codes.rs` (drift test green). New HM-09 example
  `examples/key_explain.rs`; `examples/cas_roundtrip.rs` extended with manifest replay;
  bench gains the `cas_store_io` group (1 KiB/64 KiB/1 MiB/64 MiB put/get baselines).
- **Broken-HEAD repair (found and fixed at session start)**: HEAD `a3553e2` did not
  compile despite the previous session's green-gates claim. Fixes: duplicate
  `impl Default for VolumeCache` in `crates/hbr-fs/src/volume.rs` (commits `09088de` and
  `4f20a75` applied the same patch twice) dropped + mangled `caps_for` docs mended;
  `crates/hbr-fixtures/tests/fixtures_v2.rs` rewritten against the v2 `FixtureTree`
  builder with the previously-undeclared `object`/`walkdir` dev-deps added to
  `crates/hbr-fixtures/Cargo.toml`; `crates/hbr-exec/tests/units.rs` rewritten against the
  shipped seam API (it targeted the orphaned v1 `model.rs`/`policy.rs`, both now deleted,
  as is fixtures' orphaned `src/tree.rs`).

## Architectural decisions made

- No compat shim: consumers are rewired, so nothing can keep hashing JSON preimages.
  Raw argv reaches the typed preimage only through `KeyRewriter` (the plan's "Rewriter").
- The preimage is versioned in-band (`SCHEMA_VERSION` byte + field tags); a bump
  invalidates every old key (ADR-0002 accepts this pre-cache).
- `ActionKey` stays a two-field value (domain, digest); diffs run on preimages — this is
  what the `why` command (HM-31/HM-108) will consume.
- Two blob families share the one `<cache>/cas/v1` layout: action-key blobs (HM-13's
  short-circuit seam) and content blobs (manifest replay targets). Collapsing them into a
  single namespace is deliberately left to HM-14's two-level keys.
- `OutputManifest` has no key field — the manifest's address *is* the action key.
- Quarantined blobs live inside the store root (`quarantine/<hex>`); a later sweep removes
  them as unreachable garbage, which is correct for corrupt bytes.

## Gate state (verified this session)

`cargo fmt --all --check` PASS; `cargo clippy --workspace --all-targets --all-features
-- -D warnings -W clippy::pedantic` 0 errors/0 warnings; allow/expect/cfg_attr grep over
crates/ + xtask/src = 0 hits; `cargo test --workspace --all-features --no-fail-fast` all
suites ok (42 in hbr-cas alone: 8 key pins, 8 action-cache pins, 3 store, 8 gc, 12 lib
incl. 3 compile-fail doctests, 3 doc tests); `cargo test --workspace --benches` all bench
targets compile and verify-run; hbr-diag codegen drift test green after `cargo xtask
codegen` (94 constants). Build tip for the next session: export
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` — the sandbox disk is ~10 GB total and
default incremental compilation fills it (this session hit ENOSPC twice).

## Explicitly left undone (next milestones)

- **HM-11 (hbr-events) is the next milestone**: missing entirely (no `crates/hbr-events`),
  depends only on HM-06 (done). Design: ADR-0007 + `milestones/HM-11.md` — Event enum v1,
  `EventSink` trait, NDJSON journal at `<cache>/journals/<build-id>.ndjson`, tolerant
  reader, redactor hook, Perfetto export with golden (A1-A4 pins). HM-12/HM-13 stay
  blocked on it.
- The legacy v1 crates (hbr-graph, hbr-model, hbr-swiftpm, hbr-compile, hbr-link,
  hbr-bundle, hbr-cli) still implement the archived architecture and keep their stale v1
  §-citations in doc comments; they are rewritten by their own milestones (HM-12+,
  HM-18+). Do not mass-edit their docs outside a milestone (C.8).
- HM-10 A3 is proven at thread level; a true two-process test wants a spawnable helper
  (candidate follow-up with HM-13).
- Milestone-file drift, unresolved per session rules (plan docs are never edited to match
  reality): `milestones/HM-07.md` and `HM-08.md` still say `status: todo` although both are
  done in code; HM-09/HM-10 files also remain `todo` with empty progress logs. The next
  session should read the code, not the status fields.

## Where the next session should start

1. Read `ROADMAP.md` Part C (operating manual), then `milestones/HM-11.md` and
   `docs/adr/0007-hbr-events-single-observability-seam.md`. Skim
   `crates/hbr-exec/src/recording.rs` (the NDJSON conventions already in place) and
   `crates/hbr-graph/src/schedule.rs` (the journal call sites that will adopt hbr-events).
2. Set `export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` before any build.
3. First micro-step (TDD red): create `crates/hbr-events/` with its manifest wired into
   the workspace `Cargo.toml` members, and write `tests/pins.rs` quoting HM-11 A1
   verbatim — "Every event round-trips through NDJSON losslessly." — against an `Event`
   enum that does not exist yet; `cargo test -p hbr-events` must fail to compile before
   any implementation lands.
4. Implement in ADR-0007 order: `Event` model → `EventSink` trait → NDJSON journal writer
   → tolerant `JournalReader` → redactor hook → Perfetto exporter (golden under
   `HBR_UPDATE_GOLDENS=1`). Append HBR-11xx codes to `crates/hbr-diag/registry.toml`,
   then run `cargo xtask codegen` (the diag drift test fails otherwise).
5. Gates before handoff: `cargo fmt --all --check`, `cargo clippy --workspace
   --all-targets --all-features -- -D warnings -W clippy::pedantic`, `cargo test
   --workspace --all-features`, `cargo test --workspace --benches`, the
   allow/expect/cfg_attr grep, and `cargo run -p hbr-events --example journal_replay`
   (HM-11's deliverable example). Add `hbr-events` to the dependency graph per
   ROADMAP A.5 (`hbr-events <- diag`) and keep hbr-fixtures a dev-dependency-only crate.
6. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty file,
   `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and this file.
