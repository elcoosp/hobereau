# STATUS.md — hobereau handoff (session of 2026-12-08, fifteenth session)

> Session fifteen summary: **HM-30 shipped** (hbr-cli I: the hobereau
> binary — the A.11 v0.1 surface `doctor | plan | build | clean | cache
> stats|gc|verify` with the global flags `--repo/--json/--dry-run/--jobs/
> --linker/--verify-cas/--verbose` and exit codes 0/1/2; the HM-20 layered
> config resolved through `LayeredConfig` (defaults < user config <
> `hobereau.toml` < `hobereau.local.toml` < `HBR_*` env < CLI) with origin
> evidence; `Event::ToolExec` emission through the new `JournalDriver`
> driver wrapper — every tool invocation through the §5.4 seam lands in
> the journal, so the A2 no-change-rebuild proof is a journal read; the
> bundle stage moved onto HM-29 `assemble_cached` (`bundle_cache: hit |
> miss` evidence + `CacheHit` events; the fenced `hbr-sign` re-seal is
> GONE from the build path); link keys persisted into `.hobereau/state`
> (`ActionRecord::from_declared("link:<target>")`) so `cache gc` roots
> cover them; `hobereau cache gc` over the new `hbr-cas`
> `CasStore::mark_sweep_all` combined-mark sweep (the per-family sweeps
> each remove every blob outside their own marks — see the PR Drift
> section); `HBR-0906` appended + 0905 remediation corrected (152
> constants); the v1 `link`/`verify` commands removed (verify re-lands
> with HM-31; HBR-0903 stays registered) — green end-to-end, tree left
> dirty, no commits). Registry now 152 constants. Next milestone:
> **HM-31 (hbr-cli II: verify, why, graph, diff (R0); depends HM-30 —
> now done)**, size M. `ship validate` must be run on the dirty tree.

## What was completed this session (session fifteen)

One milestone (all three slices), full TDD per pin, all gates green,
tree dirty:

- **HM-30 — hbr-cli I: the hobereau binary**
  (`milestones/HM-30.md`, front matter `crates: [hbr-cli]`,
  `depends_on: [HM-23, HM-25, HM-27, HM-29, HM-28, HM-15, HM-20]`):
  - Slice a (surface + config + cache commands): `crates/hbr-cli/src/
    cli.rs` — the A.11 surface, `--verbose`, `run_argv_with_output`
    (injectable stdout/stderr; `run_argv` delegates; help/version render
    on stdout, usage errors on stderr); `src/config.rs` — the layered
    resolution (`LayeredConfig`) into jobs/backend/cache_dir/verify_cas
    with origin renderings; `pipeline::cache_stats/cache_gc/cache_verify`
    over the HM-10 APIs.
  - Slice b (journal proof + cached bundle): `src/journal.rs` —
    `JournalDriver` (ToolDriver wrapper emitting `Event::ToolExec` with
    the BLAKE3 argv digest, exit and duration; outcomes ride through);
    `build()` threads the journalled driver into `CompileConfig`, the
    scheduler (`with_driver`), `LinkSession` and the `--verify-cas`
    re-runs; `bundle_targets` runs `assemble_cached` with the full
    `BundleKeyInput` (executable + resource digests + plist digest) and
    journals `CacheHit` on replay; the `hbr-sign` re-seal and its JSON
    evidence are removed.
  - Slice c (example + bench + registry + docs): `examples/hello-macos.rs`
    (the runnable demo; fake tools on Linux), the
    `no_change_rebuild_one_module` bench (hit-replay + zero-tools asserts
    inside the loop), registry 0905 remediation corrected + 0906 appended
    (`cargo xtask codegen` → 152 constants), rustdoc refresh across
    `crates/hbr-cli/src/` and the re-homed test citations.
  - Tests: `tests/hm30_pins.rs` (A1/A2/A3 quoted verbatim; every command
    `--json` one-object on stdout; the real binary exercised via
    `CARGO_BIN_EXE_hobereau` + `RealDriver` — HM-07 A1 spawn-seam-clean)
    + the re-homed `tests/cli.rs` (config layers via `plan --json`, the
    cached-bundle mutation/replay shape, cache stats/gc/verify over a
    built store, verbose echo + NO_COLOR, dry-run, bare-dir HBR-0902).
  - hbr-cas fallout: `CasStore::mark_sweep_all` added (combined-mark
    sweep; the per-family sweeps would destroy the other family's
    reachable blobs) + the contract test `the_combined_sweep_keeps_both_
    families`; both per-family doc comments corrected.
  - Goldens: none needed (the CLI emits live JSON; no new golden files).

## Architectural decisions made

- **The journal driver lives in hbr-cli**: the A.5 DAG has no
  `hbr-exec → hbr-events` edge, and the emission is a CLI concern —
  `JournalDriver` wraps any `ToolDriver` and is transparent about
  outcomes; only the argv DIGEST enters the event (P1).
- **Link keys land in `.hobereau/state`**: the scheduler records graph
  actions only; the link stage runs outside it, so its keys are merged
  (`ActionRecord::from_declared`) after the scheduler's save — the gc
  roots need them, and the state stays the one action history.
- **`plan` is digest-free for link shapes**: object digests do not exist
  at plan time; the shape reports output path, backend policy and input
  count; bundle shapes come from the real `BundlePlan::for_target_in_
  workspace` (plist digest included).
- **`run_argv_with_output` is the T2 capture seam**: injectable
  stdout/stderr for the pins; the REAL binary is additionally exercised
  through `CARGO_BIN_EXE_hobereau` spawned via `RealDriver` (the HM-07
  A1 hygiene test forbids `Command::new` outside hbr-exec — the pin test
  routes through the seam itself).
- **Progress lines buffer in `Pipeline.progress`** and the CLI drains
  them to stderr — `--json` stdout stays exactly one object; NO_COLOR
  (https://no-color.org) gates the markers.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over crates/ xtask (src/tests/benches/examples) = 0; `cargo test
--workspace --all-features` green (was 772 passed; the hbr-cli suites
add 25 tests: 13 lib + 9 cli + 3 pins, plus the hbr-cas combined-sweep
test); `cargo test --workspace --benches` exit 0; `RUSTDOCFLAGS="-D
warnings" cargo doc --workspace --no-deps` clean; `cargo xtask
docs-check` green; **G7 MSRV `cargo +1.90 check --workspace
--all-targets` exit 0**; **G4 `cargo deny check licenses bans` exit 0**.
The hbr-cli example runs (exit 0) and both benches record numbers. Build
env: rustup/rustc 1.99.1; export `PATH="$HOME/.cargo/bin:$PATH"
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`. **No T3/T4/T5 work
exists for HM-30** (tiers: T1, T2 only).

Gotchas for the next session: (1) the spawn-seam hygiene test
(`hbr-exec/tests/repo_spawn_seam.rs`) greps ALL of crates/** for
`Command::new(`/`process::Command` — any new test that wants the real
binary must spawn it through `RealDriver` + `ToolRequest` with a valid
`cwd`; (2) `cache gc` MUST go through `mark_sweep_all` — calling
`mark_sweep` then `mark_sweep_content` sweeps the other family's
reachable blobs (families are indistinguishable by blob name);
(3) `bundle` summaries carry `bundle_cache: hit | miss` — the hit path
re-normalizes and re-digests (HM-29 repair semantics); (4) goldens
update only with `HBR_UPDATE_GOLDENS=1` (none this session); (5)
registry entries stay globally ascending — cli's next code is 0907;
(6) the `ship validate` union check wants exactly one [[commit]] per
dirty file — status.md's refresh is part of the set; (7) the v1
`link`/`verify` commands are GONE — HM-31 re-lands verify (HBR-0903 is
registered and waiting, never reused).

## Explicitly left undone (next milestones)

- **HM-31 (hbr-cli II: verify, why, graph, diff (R0)) is next and
  eligible** (size M; depends HM-30 — done in code). Read
  `milestones/HM-31.md` fully; the HM-30 synthesis and
  `tests/hm30_pins.rs` are the model to follow.
- The HM-23 drift items (conditional settings reach the lowering,
  `.define` label form) and the HBR-0503 remediation text remain open
  follow-ups, not blockers.
- Milestone front-matter drift untouched per C.8: HM-07..HM-30 say
  `todo` but are implemented (status.md + the PR scoreboard are the
  evidence; a docs milestone or the human merge step marks them).
- The A2/A3 T3 ratchet for HM-28 (real ar/llvm-nm/lipo/pgr runs) remains
  macOS CI work; the corpus tests are in place.
- hbr-link's A.5 violation (normal `hbr-fixtures` dependency via
  `LinkSession::link(&FixtureSet)`) remains open — hbr-cli inherits the
  dependency until the seam is fixed in a link milestone.

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-31.md` fully, then `crates/hbr-cli/src/` — inventory
   what exists vs HM-31's pins (quote each pin verbatim and mark
   done/partial/missing first). HM-31 owns verify/why/graph/diff (R0);
   the verify command machinery (mirror root, double-build, digest
   diff) was REMOVED with the v1 surface — re-land it over the v2 seams
   (R0 = link + bundle digests; no sign blob any more).
2. First micro-step (TDD red): create the HM-31 pins test quoting the
   milestone's pins; the not-yet-implemented ones must fail before any
   change lands.
3. Registry: next hbr-cli codes continue the 09xx block at HBR-0907
   (`grep -c MESSAGE crates/hbr-diag/src/codes.rs` = 152 constants).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the `-D
   warnings` doc build, `cargo +1.90 check --workspace --all-targets`,
   `cargo deny check licenses bans`, `cargo xtask docs-check`, run every
   touched example once. Leave the tree dirty; refresh `ship.toml` (one
   [[commit]] per dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file. Zip = full tracked tree +
   explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
## What was completed this session

One milestone (all three slices), full TDD per pin, all gates green,
tree dirty:

- **HM-29 — hbr-bundle I: deterministic .app assembly**
  (`milestones/HM-29.md`, front matter `crates: [hbr-bundle]`,
  `depends_on: [HM-10, HM-19, HM-17]`):
  - Slice a (A4 + layout + digest): `crates/hbr-bundle/src/assemble.rs` —
    `PkgInfo` written from the product signature (`plan.pkg_info()`),
    `normalize_tree` (exe `0755`, files `0644`, dirs `0755`, every file
    and directory stamped to `fixed_mtime()`; files open read-write, dirs
    read-only under cfg(unix)), `bundle_digest` records extended to
    `mode + file:<blake3> | symlink:<target>` via `symlink_metadata`
    (symlinks hashed by target string, never the bytes behind them),
    `BUNDLE_MTIME_UNIX`/`fixed_mtime` exported.
  - Slice b (plist merge + codes): `crates/hbr-bundle/src/plist.rs` —
    `parse_info_plist_xml` (strict reader: prolog/DOCTYPE skip, top-level
    dict of string/integer/bool/array-of-strings, entity decode, byte
    positions in every refusal); `src/plan.rs` — `BundleIdentity`
    (`DTPlatformName/DTPlatformBuild/DTSDKName/DTSDKBuild/DTXcodeBuild/
    DTCompiler`, empty field omits the key), `InfoPlist::synthesized_
    from_workspace` + `BundlePlan::for_target_in_workspace` (reads the
    repo-relative INFOPLIST_FILE, attributes parse failures to the real
    path), `for_target` refuses INFOPLIST_FILE (P2), identifier via
    `INFOPLIST_KEY_CFBundleIdentifier` or `PRODUCT_BUNDLE_IDENTIFIER`,
    `LSMinimumSystemVersion` from `min_os`; `src/error.rs` —
    `PlistFileInvalid` (HBR-0811) + `CacheUnusable` (HBR-0812); registry
    0811/0812 appended + the 08xx block amendment; `cargo xtask codegen`
    → 151 constants.
  - Slice c (cached action): `assemble_cached(plan, root, copy,
    &BundleKeyInput, &ActionCache, &CasStore)` — state key from the
    HM-09 TLV preimage, `ActionCache::get` (missing OR unreadable
    manifest → honest miss, replaced by the re-assembly put; replay
    failures → HBR-0812), hit path replays `OutputManifest` then
    re-normalizes (replay sets modes; mtimes are ours) and re-digests;
    trees with symlink entries are never stored (the manifest schema
    carries regular files only — documented in the rustdoc).
  - Goldens: `tests/goldens/bundle_info_plist_v1.txt` (the merged
    canonical plist: file base + INFOPLIST_KEY override + generated +
    DT* + LSMin) and `tests/goldens/bundle_listing_v1.txt` (the sorted
    normalized listing — layout + A4 modes visible).
  - Tests: `tests/hm29_pins.rs` (8 tests; every pin A1–A4 quoted
    verbatim; the file was written first and captured the red:
    exit 101, missing-API only) + 2 reader unit tests (writer↔reader
    round-trip; subset refusals) + the digest unit test renamed.
    `tests/bundle.rs` re-homed to HM-29 citations (same pin text).
  - hbr-sign fallout: `tests/goldens/hm13_blob.json` refreshed via
    `HBR_UPDATE_GOLDENS=1` — the HM-13 golden seals a bundle built
    through `hbr_bundle::assemble`; the diff is exactly PkgInfo in
    CodeResources + the Info.plist hash (LSMin added).
  - Bench: `assemble_cached_hit_replay_64_resources` in the existing
    `benches/bundle.rs` target — 15.447 ms (hit = 65 CAS fetches +
    writes + re-digest; honest P9 note in the PR body: slower than the
    5.604 ms miss at this scale; the value is the repair/no-op
    guarantee, no budget named by HM-29).

## Architectural decisions made

- **Merge precedence documented in the module docs**: file <
  `INFOPLIST_KEY_*` < generated < DT*; generated keys win because the
  build system mandates them (CFBundleExecutable/Name/PackageType from
  the target, identifier from the two setting spellings, versions from
  MARKETING_VERSION/CURRENT_PROJECT_VERSION with the Xcode defaults).
- **The DT* source is a plain struct, not a toolchain dependency**:
  `hbr-bundle ← diag, fs, cas, model` per the A.5 DAG, so
  `BundleIdentity` carries the probe-derived strings and the caller
  (graph/CLI) fills it from hbr-toolchain outputs.
- **Bundle digest covers mode + symlink targets, not dirs**: directory
  layout is implied by the sorted tokens; entry modes and link targets
  are the scope's "mode and symlink targets".
- **Symlink-bearing trees are assembled but never cached**: the HM-10
  manifest schema is append-only and carries regular files; replaying a
  link as a file would change the tree the digest pins. Honest miss.
- **The 08xx block amendment follows the HM-07 precedent**: sign keeps
  its used 0807..0810 and resumes 0813..0899; bundle continues 0811..0812.
  No code renumbered or reused; the registry header's own rule ("extending
  one is a registry edit, never a renumbering").

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over crates/ xtask (src/tests/examples) = 0; `cargo test --workspace
--all-features` **772 passed / 0 failed** (was 761; +11 HM-29);
`cargo test --workspace --benches` exit 0 (20 bench binaries);
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129; **G7 MSRV `cargo +1.90 check
--workspace --all-targets` exit 0**; **G4 `cargo deny check licenses
bans` exit 0** ("bans ok, licenses ok", the one unmatched ISC allowance
warning predates this session). The hbr-bundle example runs (exit 0) and
the new bench records a number. Build env: rustup/rustc 1.99.1; export
`PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`.
**No T3/T4/T5 work exists for HM-29** (tiers: T1, T2 only); the earlier
milestones' macOS corpus tests remain CI-owned (`#[cfg(feature =
"corpus")] #[ignore]` per A.12).

Gotchas for the next session: (1) the fixed bundle clock is
`BUNDLE_MTIME_UNIX` = 946684800 (2000-01-01T00:00:00Z) — never the host
clock; (2) resources keep their source-relative path under
`Contents/Resources/` (folder-reference semantics; do not flatten); (3)
goldens update only with `HBR_UPDATE_GOLDENS=1`; (4) registry entries
stay globally ascending — bundle's next codes continue INSIDE its new
`0811..0812` block only while space lasts, then need another boundary
amendment (or a docs milestone); sign resumes at 0813; (5) clippy
pedantic trips on bare `INFOPLIST_FILE`/`PkgInfo`/`BundleDigest` in doc
comments — backtick them (also inside quoted pins); `cast_unsigned()`
is the preferred form; (6) the `ship validate` union check wants exactly
one [[commit]] per dirty file — status.md's refresh is part of the set;
(7) `for_target` refuses INFOPLIST_FILE by design — use
`for_target_in_workspace`.

## Explicitly left undone (next milestones)

- **HM-30 (hbr-cli I: the hobereau binary) is next and eligible** (size
  L; depends HM-23/25/27/29/28/15/20 — all done in code). Read
  `milestones/HM-30.md` fully and inventory `crates/hbr-cli/` (v1-era
  binary: cli.rs/pipeline.rs/project.rs) against its pins before writing
  red tests.
- The HM-23 drift items (conditional settings reach the lowering,
  `.define` label form) and the HBR-0503 remediation text remain open
  follow-ups, not blockers.
- Milestone front-matter drift untouched per C.8: HM-07..HM-29 say
  `todo` but are implemented (status.md + the PR scoreboard are the
  evidence; a docs milestone or the human merge step marks them).
- The A2/A3 T3 ratchet for HM-28 (real ar/llvm-nm/lipo/pgr runs) remains
  macOS CI work; the corpus tests are in place.

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-30.md` fully, then `crates/hbr-cli/src/` — inventory
   what exists vs HM-30's pins (quote each pin verbatim and mark
   done/partial/missing first). The HM-29 synthesis pattern and
   `tests/hm29_pins.rs` are the model to follow.
2. First micro-step (TDD red): create the HM-30 pins test quoting the
   milestone's pins; the not-yet-implemented ones must fail before any
   change lands.
3. Registry: next hbr-cli codes continue the 09xx block
   (`grep -c MESSAGE crates/hbr-diag/src/codes.rs` = 151 constants).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the `-D
   warnings` doc build, `cargo +1.90 check --workspace --all-targets`,
   `cargo deny check licenses bans`, `cargo xtask docs-check`, run every
   touched example once. Leave the tree dirty; refresh `ship.toml` (one
   [[commit]] per dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file. Zip = full tracked tree +
   explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
