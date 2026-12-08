# STATUS.md — hobereau handoff (session of 2026-12-08, thirteenth session)

> Session thirteen summary: **HM-28 shipped** (hbr-link III: the
> deterministic BSD archive writer — `ar_archive_writer` 0.5.5's Darwin
> kind with the `object`-crate-built `__.SYMDEF` ranlib table, zero
> timestamps/uid/gid, mode 644, `#1/NN` long names; the strict
> archive reader exposing members + the object-crate ranlib decode; the
> fat container writer/reader with `lipo -create/-thin/-info` semantics,
> deterministic ascending-cputype slice order and per-cputype alignment
> (arm64 → 2^14, others → 2^12); the `StaticArchiver` seam with the
> in-process `DeterministicArchiver` primary and the opt-in
> `LibtoolArchiver` fallback over the §5.4 driver; four new registry
> codes HBR-0715..0718 — green end-to-end, tree left dirty, no commits).
> The session re-verified the session-twelve handoff: the baseline test
> run reproduced its 739-passed claim exactly before any edit, and
> HM-28's nouns were proven-undone (zero grep hits for
> ar/lipo/fat/ranlib in hbr-link). Registry now 149 constants
> (HBR-0715..0718 added). Next milestone: **HM-29 (hbr-bundle I:
> deterministic .app assembly; depends HM-10/19/17 — all done)**.
> `ship validate` must be run on the dirty tree.

## What was completed this session

One milestone, full TDD per pin, all gates green, tree dirty:

- **HM-28 — hbr-link III: deterministic ar writer and lipo**
  (`milestones/HM-28.md`, front matter `crates: [hbr-link]`,
  `depends_on: [HM-26]`):
  - `crates/hbr-link/src/archive.rs` (new): `write_archive` — the BSD
    (Darwin-kind) deterministic writer over `ar_archive_writer`
    (evaluate: Apache-2.0 WITH LLVM-exception, MSRV 1.88, rust-lang
    maintained, sole runtime dep the approved read-only `object` crate —
    adopted per the scope's "evaluate … else in-house"); member names
    validated (non-empty, no `/`, no duplicates — the approved writer
    stamps unique non-zero timestamps for duplicate names, which would
    break the A1 zero-timestamps pin); `read_archive` — the strict reader
    returning `ArchiveRead { members, symbols }` (members in file order
    sans the `__.SYMDEF` metadata member, plus the ranlib symbol names
    decoded via the object crate's archive-symbol iterator); the
    `StaticArchiver` trait + `DeterministicArchiver` (atomic write +
    BLAKE3 digest, zero spawns) + `ArchiveOutput`/`ArchiverId`.
  - `crates/hbr-link/src/fat.rs` (new): `CpuType` table (arm64/x86_64/
    i386/armv7, raw constants, page-size align exponents, lipo names),
    `FatSlice::from_object` (cputype/cpusubtype derived off the real
    Mach-O header; BE magics refused), `lipo_create` (sorted ascending by
    (cputype, cpusubtype), offsets aligned to `2 ^ align_exp(cputype)`,
    `FAT_MAGIC`/`FAT_MAGIC_64` big-endian, 64-bit entries when a layout
    exceeds 32 bits), `read_fat` (strict: byte positions named,
    `HBR-0717`/`0718`), `lipo_thin`, `lipo_info`,
    `render_lipo_info_line` (the `lipo -info` line shape).
  - `crates/hbr-link/src/libtool.rs` (new): `LibtoolArchiver` — the
    opt-in `libtool -static` fallback through the §5.4 `ToolDriver` seam
    (`ZERO_AR_DATE=1` rides the §6 scrub), root-independent golden-pinned
    argv, member staging under `build/tmp/archive/`, refusals
    `HBR-0704`/`0705`/`0706`; `libtool_argv` exported.
  - `crates/hbr-link/src/error.rs`: `ArchiveWriteFailed`/
    `ArchiveInvalid`/`FatContainerInvalid`/`CpuTypeUnsupported` mapped to
    HBR-0715..0718 (`hm28_parts`, the hm27_parts pattern); the
    variant→code test's case list split to stay under the clippy
    too-many-lines budget.
  - Registry: HBR-0715 `archive_write_failed`, HBR-0716 `archive_invalid`,
    HBR-0717 `fat_container_invalid`, HBR-0718 `cputype_unsupported`
    appended to the 07xx block; `cargo xtask codegen` → 149 constants.
  - `Cargo.toml` (workspace): `ar_archive_writer = "0.5.5"` with the
    approval/evaluation comment (ADR-0005's one-comment-at-a-time rule);
    `crates/hbr-link/Cargo.toml`: the dep, the `corpus` feature (T3 tier,
    hbr-compile precedent) and the extended package description.
  - `examples/archive_roundtrip.rs` (the named HM-28 deliverable):
    byte-identity double build, member listing, object-crate ranlib
    decode, the archiver primary + scripted libtool fallback, the fat
    create/thin/info round trip with the lipo -info line. Zero real tools.
  - Pins A1-A4 verbatim in `tests/hm28_pins.rs` (19 tests; A1 byte
    identity + object-crate header reads date/uid/gid 0, mode 0o644 + the
    ranlib decode + #1/NN long names + duplicate/empty refusals + non-
    object members; A2 member-listing golden + T3 real ar/llvm-nm/pgr
    (corpus, ignored); A3 fat round-trip + lipo -info golden + T3 real
    lipo/pgr (corpus, ignored) + malformed containers with byte
    positions; A4 exact offsets (x86_64 → 4096, arm64 → the next 16 KiB
    boundary) + recorded exponents 12/14 + deterministic layout +
    FAT_MAGIC bytes) — plus the archiver/libtool fallback tests over the
    FakeDriver and the T1 cputype-table tests.
  - Fixture layer: `tests/common/hm28.rs` (symbol-carrying arm64/x86_64
    Mach-O builders with a real LC_SYMTAB, the member set, the header-
    field reader, the listing renderer and the T3 `run_real_tool` helper
    — routed through `hbr_exec::RealDriver` after the repo spawn-seam
    gate caught the direct `std::process::Command` draft).
  - Goldens: `tests/goldens/archive_members_v1.txt`,
    `tests/goldens/fat_lipo_info_v1.txt`, `tests/goldens/libtool_argv_v1.txt`.
  - Bench: `archive_build_64_members` in the existing `benches/link.rs`
    target (no budget named by HM-28; HM-25/26/27 precedent) — 53.75 µs
    (criterion, 20 samples).

## Architectural decisions made

- **`ar_archive_writer` adopted, not in-house**: the scope's evaluation
  path passed cleanly (license in deny.toml's approved set; MSRV under
  the 1.90 claim; rustc's own writer = the strongest correctness
  referent; ranlib table via the approved `object` crate exactly as the
  scope line pins). It pulls `object` 0.39 beside the workspace 0.37 —
  deny.toml's `multiple-versions = "warn"` covers this; consolidation is
  a docs-milestone decision on the approved list.
- **Duplicate member names are refused (HBR-0715)**: the approved writer
  gives duplicate names unique non-zero timestamps (verified in its
  source) — refusing keeps A1's zero-timestamps pin absolute.
- **The reader hides `__.SYMDEF` from the member list and exposes the
  decoded symbol names instead** (`ArchiveRead { members, symbols }`):
  the object crate treats the table as metadata exactly like the
  consumers do; the decoded symbols are the stronger A1 evidence surface.
- **Fat slices re-sort, archive members do not**: member order is linker
  resolution order (preserved); slice order carries no semantics, so the
  deterministic ascending-(cputype, cpusubtype) order is imposed.
- **The T3 helper rides `hbr_exec::RealDriver`**: the repo spawn-seam
  gate (HM-07 A1) rejects direct `std::process::Command` outside
  hbr-exec — the helper scrubs through `EnvPolicy` like every other
  spawn.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over crates/ xtask (src/tests/examples) = 0; `cargo test --workspace
--all-features` **761 passed / 0 failed** (was 739; +22 HM-28);
`cargo test --workspace --benches` exit 0; `cargo test --workspace
--all-features r0` exit 0; `RUSTDOCFLAGS="-D warnings" cargo doc
--workspace --no-deps` clean; `cargo xtask docs-check` 129/129; **G7
MSRV `cargo +1.90 check --workspace --all-targets` exit 0**; **G4
`cargo deny check licenses bans` exit 0** (cargo-deny installed this
session — the previous session could not run it; "bans ok, licenses ok",
one unmatched ISC allowance warning). All three hbr-link examples run
(exit 0). Build env: rustup/rustc 1.99.1; export
`PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`.
**T3 corpus tests NOT run** (real ar/llvm-nm/lipo/pgr need macOS;
`#[cfg(feature = "corpus")] #[ignore]` per A.12 — CI owns the run).

Gotchas for the next session: (1) the HM-28 fixture layer lives in
`tests/common/hm28.rs` and is included only by `tests/hm28_pins.rs` —
`tests/common/mod.rs` is shared by the three older binaries and must keep
every item used in each of them; (2) the object crate's `ArchiveFile`
EXCLUDES the `__.SYMDEF` member from `members()` and exposes it through
`symbols()` — do not expect the table in the member list; (3) goldens
update only with `HBR_UPDATE_GOLDENS=1`; (4) registry entries stay
globally ascending — 0715..0718 taken, next hbr-link codes start at 0719;
(5) clippy pedantic trips on bare `x86_64`/`FAT_MAGIC`/`ToolDriver` in
doc comments — backtick them; `div_ceil`/`is_multiple_of` are the
preferred forms; (6) the hbr-exec repo spawn-seam test greps every test
file for `Command::new`/`process::Command` — T3 helpers must spawn via
`RealDriver`.

## Explicitly left undone (next milestones)

- **HM-29 (hbr-bundle I: deterministic .app assembly) is next and
  eligible** (depends HM-10/19/17 — all done). Read
  `milestones/HM-29.md` fully and inventory `crates/hbr-bundle/` against
  its pins before writing red tests.
- The HM-23 drift items (conditional settings reach the lowering,
  `.define` label form) and the HBR-0503 remediation text remain open
  follow-ups, not blockers.
- The A2/A3 T3 ratchet (real ar/llvm-nm/lipo/pgr runs against the HM-28
  bytes) is macOS CI work; the corpus tests are in place.
- Milestone front-matter drift untouched per C.8: HM-07..HM-28 say
  `todo` but are implemented (status.md + the PR scoreboard are the
  evidence; a docs milestone or the human merge step marks them).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-29.md` fully, then `crates/hbr-bundle/src/` — inventory
   what exists vs HM-29's pins (quote each pin verbatim and mark
   done/partial/missing first). The HM-28 synthesis pattern and
   `tests/hm28_pins.rs` are the model to follow.
2. First micro-step (TDD red): create
   `crates/hbr-bundle/tests/hm29_pins.rs` quoting HM-29's pins; the
   not-yet-implemented ones must fail before any change lands.
3. Registry: next hbr-bundle codes continue the 08xx block
   (`grep -c MESSAGE crates/hbr-diag/src/codes.rs` = 149 constants).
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
