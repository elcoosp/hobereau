# STATUS.md — hobereau handoff (session of 2026-12-08, fourteenth session)

> Session fourteen summary: **HM-29 shipped** (hbr-bundle I: the
> deterministic .app assembly — the full
> `Contents/{MacOS,Resources,Info.plist,PkgInfo}` layout with the
> `PkgInfo` product signature; A4 normalization — exe `0755`/files
> `0644`/dirs `0755` and every mtime pinned to the fixed bundle clock
> `BUNDLE_MTIME_UNIX` = 946684800 (2000-01-01T00:00:00Z); the Info.plist
> merge with the documented precedence `INFOPLIST_FILE` <
> `INFOPLIST_KEY_*` < generated keys (executable/name/package-type/
> identifier via `INFOPLIST_KEY_CFBundleIdentifier` or
> `PRODUCT_BUNDLE_IDENTIFIER`/versions/`LSMinimumSystemVersion`) <
> `BundleIdentity` DT* keys; the strict phase-1 plist reader refusing
> nested dicts/data/date/real with HBR-0811 (tag + byte position); the
> mode-and-symlink-aware digest record `hbr:bundle:v1\n<token>\n<mode>\n
> <file:<blake3> | symlink:<target>>`; the cached action
> `assemble_cached` over the HM-10 `ActionCache`/`CasStore` (miss →
> assemble + store manifest + blobs; hit → replay + re-normalize +
> re-digest, repairing a damaged tree); new registry codes
> HBR-0811/0812 with the 08xx block amendment (sign keeps 0807..0810,
> resumes 0813..0899 — no renumbering, the HM-07 precedent) — green
> end-to-end, tree left dirty, no commits).
> The session re-verified the session-thirteen handoff: the baseline
> `cargo test --workspace --all-features` run exited 0 before any edit,
> and HM-29's nouns were proven-undone (zero grep hits for
> PkgInfo/mtime/DTPlatform/DTSDK/DTXcode/INFOPLIST_FILE/
> LSMinimumSystemVersion/symlink-digest/cache-consult in hbr-bundle —
> the crate carried only the v1 HM-11 heritage). Registry now 151
> constants. Next milestone: **HM-30 (hbr-cli I: the hobereau binary;
> depends HM-23/25/27/29/28/15/20 — now all done)**, size L.
> `ship validate` must be run on the dirty tree.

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
