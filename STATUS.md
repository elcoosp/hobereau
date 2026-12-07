# STATUS.md — hobereau handoff (session of 2026-12-07, fourth session)

## What was completed this session

One milestone, green end-to-end, tree left dirty (no commits; `ship.toml` at
the repo root carries the one-commit-per-file plan):

- **HM-14 — hbr-graph III: two-level keys and discovered inputs** (was
  `missing`: zero commits referenced it; `grep -rn 'depfile|two.?level'`
  over hbr-graph/hbr-cas found no lookup, no manifest store, no `@sdk/`
  tokens). Implemented in full per `milestones/HM-14.md`:
  - **Parser** (`crates/hbr-graph/src/depfile.rs`, new): total make-syntax
    parser (continuations with odd/even backslash counting, `\ `-escaped
    spaces, `\#`, leading-`#` comments, multiple merged rules); rewrites
    every dependency to a hermetic token — **SDK and toolchain roots are
    checked before the repo root** (a nested SDK keys by its namespace);
    absolute paths outside every root and `..` are `HBR-0209`
    (`DepPathUnkeyable`); no rules is `HBR-0208` (`DepfileInvalid`).
    `fingerprint_digest()` is the domain-separated
    (`hbr:key:discovered-fingerprint`) digest that non-paranoid
    `@sdk/`/`@toolchain/` entries are keyed by.
  - **Manifest store** (`src/manifest.rs`, new): `DiscoveredManifest`
    (schema v1, sorted inputs, observational `result_key`) +
    `ManifestStore` at `<cache>/manifests/v1/<prekey[0..2]>/<prekey>.json` —
    one LRU list per pre-key, bound 16 (default), most-recent-first, atomic
    writes, missing/corrupt/unknown-version reads are empty lists.
  - **Seam** (`src/cache.rs`): `CacheProvider` gained **defaulted**
    `resolve(prekey, preimage) -> ResolvedKey::{Hit, Miss}` and
    `record(prekey, preimage, Option<&str>) -> Result<ActionKey, _>`;
    `CasCache::with_discovery(cache_dir, DiscoveryConfig)` opts in.
    Manifest level is consulted **before** the single-level fallback
    (correctness: a bare pre-key hit must not serve a build whose
    undeclared deps changed). A manifest whose stored `result_key`
    disagrees with its own inputs is poisoned → skipped. CasCache owns a
    `StatCache` for repo-input re-hashing.
  - **Trait** (`src/action.rs`): `Action::{preimage, depfile}`, both
    defaulted `None` — actions without a preimage keep exact HM-13
    behavior (all 15 HM-13 pin tests pass unchanged).
  - **Scheduler** (`src/schedule.rs`): one new call site
    (`ran_or_recorded`): after a successful run of a two-level action,
    read the declared depfile from the scratch dir → `record` → store
    under the returned concrete key. Record failure = `HBR-0208/0209/0210`
    **note** on a successful run, and *nothing is stored* — a lying tool
    cannot poison the cache. `CacheHit` events carry the concrete key;
    `CacheMiss`/`ActionStart` carry the pre-key.
  - **hbr-cas**: `KeyPreimage::with_discovered_inputs` (sorted BTreeMap,
    last-write-wins, canonical TLV unchanged).
  - **hbr-fs**: `PathToken` gained the A.6 `@sdk/` + `@toolchain/`
    namespaces (constructors, `FromStr`, `Display`, sort order
    repo<cas<sdk<toolchain) — landed here because A2 requires them (A.6
    promised them; they had never landed — drift reported in the PR body).
  - **Registry**: HBR-0208 depfile_invalid, HBR-0209 depfile_path_unkeyable,
    HBR-0210 manifest_io appended; `cargo xtask codegen` → 107 constants.
  - Pins A1–A4 quoted verbatim in `crates/hbr-graph/tests/hm14_pins.rs`
    (9 tests incl. proptest for A4). Example
    `crates/hbr-graph/examples/depfile_manifest.rs`. Bench group
    `graph_manifest_hm14`: parse-1k ≈ 265 µs, verify-512-hit ≈ 1.06 ms.
  - Consumer: hbr-cli `pipeline.rs` opts into discovery (repo root only).
  - `milestones/HM-14.md` → status done + progress-log line (C.1.7).

## Architectural decisions made

- The two-level logic lives **in the provider**, not the scheduler (one
  scheduler call site per direction); the defaults keep every HM-13
  provider compiling and behaving identically.
- Outputs land under the concrete key, never the bare pre-key, whenever a
  depfile is recorded; the pre-key itself holds a payload only for actions
  that discover nothing (then an empty-inputs manifest also verifies back
  to the pre-key, so both levels agree).
- Fingerprint keying is a manifest-entry digest choice, not a special key
  field; `sdk_fingerprint`/`toolchain_fingerprint` in the preimage plus the
  fingerprint-derived input digest both change the key on a fingerprint
  bump.
- A declared-but-missing depfile is a contract violation (note + no store),
  matching ccache's "don't cache what you couldn't verify" stance.
- SDK/toolchain roots take precedence over the repo root in the rewriter
  (specific namespace wins for nested roots); unit-tested.

## Gate state (verified this session)

`cargo fmt --all --check` PASS; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` clean; allow/expect grep
over crates/ xtask/ = 0; `cargo test --workspace --all-features
--no-fail-fast` 89 suites ok / 0 failed; `cargo test --workspace --benches`
20 targets ok; `cargo bench -p hbr-graph` numbers above; `cargo xtask
docs-check` 129/129; `RUSTDOCFLAGS=-D warnings cargo doc --workspace
--no-deps` clean; `cargo test --workspace --all-features r0` (G5) exit 0; MSRV
`cargo check --workspace --all-targets` (G7) clean. **G4 `cargo deny` NOT
run: cargo-deny is not installed in this sandbox and no new dependency was
added** (proptest is already a workspace dep). Build env: rustup 1.99.1 via
rustup-init; export `PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Gotchas: (1) tests that read a journal must
`close()` it first; (2) the scheduler creates `<scratch-root>/<build-id>`
itself; (3) `ManifestStore::get` is infallible by design — corrupt files are
empty lists; (4) `ActionKey::from_str` needs the full
`hbr:v1:<domain>:<hex>` text — store `key.to_string()` in manifest
`result_key`, not `digest_hex()`; (5) `PathToken::as_str()` is the bare
value (`usr/include/...`) — use `is_sdk()`/`to_string()` for namespace
assertions.

## Explicitly left undone (next milestones)

- **HM-15 (hbr-graph IV: early cutoff, persistent state, rebuild reasons)
  is next and fully unblocked** (depends_on HM-14 now done). Size M (2-3
  sessions per the plan), sliced a/b/c: (a) constructive-trace keys —
  dependents re-keyed from dependency output digests (the
  `ActionInput::Output` slot digests must replace `ArgToken::OutputSlot`
  numbers in the preimage; `with_discovered_inputs` is the pattern to
  extend); (b) `Reason` enum + events + ActionRecord store
  `.hobereau/state/graph.v1` (checksum-framed versioned file like the
  HM-04 StatCache format); (c) state GC + corruption handling. Pins A1–A4
  quoted verbatim in a new `tests/hm15_pins.rs`; example
  `examples/cutoff_demo.rs`.
- HM-16 is `partial` with drift: the hbr-toolchain crate is v1-legacy code —
  its tests pin archived v1 ids ("docs/ARCHITECTURE.md §12, HM-06 A1/A2" in
  `tests/probe.rs`/`tests/fingerprint.rs`) and `examples/probe_fake.rs` is
  missing (`doctor_fake.rs` exists). Next session doing HM-16 must re-pin to
  HM-16 A1/A2 and add the named example.
- HM-24's hbr-compile crate still carries the v1 depfile normalizer
  (`hbr-compile/src/depfile.rs`); the plan-faithful parser now lives in
  hbr-graph — the legacy crate is needs-refactor for HM-24.
- HM-07..HM-10 front matter still says `todo` (code done) — stale-plan drift
  reported in the PR body, untouched per C.8.
- CLI `--paranoid` flag and SDK/toolchain root wiring land with HM-16/17/30;
  `DiscoveryConfig` already models them.
- Jobserver child-tool fd inheritance (carried from HM-13) — HM-24+ slice.
- Bounded journal backpressure still deferred (HM-13 note; unbounded MPSC
  held again this session).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-15.md`, then `crates/hbr-graph/src/cache.rs` (the
   `resolve`/`record` seam), `src/manifest.rs` (the LRU store) and
   `crates/hbr-cas/src/key.rs` (`with_discovered_inputs` — the pattern for
   substituting dependency output digests). Skim
   `crates/hbr-graph/src/schedule.rs::execute` to see where re-keying
   hooks in.
2. First micro-step (TDD red): create `crates/hbr-graph/tests/hm15_pins.rs`
   quoting HM-15's A1–A4 verbatim; `cargo test -p hbr-graph` must fail
   before any cutoff/state code lands. A1 ("a producer re-runs and yields a
   byte-identical output, none of its dependents execute") pins the
   constructive-trace re-keying: the dependent's concrete key must derive
   from the producer's output digest.
3. Extend the key seam the same way HM-14 did: replace
   `ArgToken::OutputSlot(n)` with the producing action's output digest when
   building a dependent's concrete key — keep `Action::key()` the declared
   identity and re-key in the provider/scheduler, so HM-13/HM-14 pins stay
   green unchanged.
4. The state store belongs in hbr-graph (`.hobereau/state/graph.v1` via the
   `HOBEREAU_*`/cache-dir config, A.11); reuse the checksum-framed versioned
   format pattern from `hbr-fs` StatCache save/load; corruption = discard +
   diagnostic + rebuild from CAS (A4).
5. Registry codes for HM-15 continue the graph block (HBR-0211+); run
   `cargo xtask codegen` after any `registry.toml` append.
6. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, `cargo doc
   --workspace --no-deps -D warnings`, `cargo xtask docs-check`, and run
   every touched example once. Leave the tree dirty; refresh `ship.toml`
   (one [[commit]] per dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file.
