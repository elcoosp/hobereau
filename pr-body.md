# HM-110 — hbr-xcodegen: generate and edit .xcodeproj

## (a) Delta scoreboard

- **Row touched**: `milestones/HM-110.md` — `todo` → `partial` (C.7:
  A1-A3 landed at T1/T2 with every session gate green; A4's T3 half is
  hardware-gated with CI wired). Why this row: every lower-ID row is
  done or blocked-external — HM-39/40/80/82/85/86/101/102/106 are all
  `partial` with their remaining nouns hardware-gated (macOS
  `xcodebuild`/`codesign`/`hdiutil`/`pkgutil` lanes or the T4
  Apple-SDK cross-compile), nightly/per-milestone CI already wired —
  HM-110 was the lowest-ID row whose `depends_on` (HM-35 pbx_parse,
  HM-36 pbx_import) are done **in code**, re-verified this session:
  `crates/hbr-pbxproj/src/cst.rs::Cst::print` (HM-35 A2 lossless CST),
  `crates/hbr-pbxproj/src/lower.rs::import_project_report` (HM-36 A1),
  `crates/hbr-pbxproj/src/sync.rs::enumerate` (HM-36 A2).
- **Spot-checks (2 random done rows, path+symbol evidence)**:
  - HM-106 — `crates/hbr-bsp/src/replay.rs::replay_session`,
    `crates/hbr-bsp/src/options.rs::resolve_tokens`,
    `crates/hbr-bsp/src/compdb.rs::export_compdb` +
    `crates/hbr-bsp/tests/goldens/hm106_replay_v1.txt` — all present.
  - HM-109 — `crates/hbr-cli/src/why.rs::causal_chain` (line 199) and
    `why::why` with the `not` half (line 296), the
    `KeyPreimage::explain_diff` consult at
    `crates/hbr-cli/src/preimage.rs` (line 278),
    `crates/hbr-events/src/event.rs::Event::KeyPreimage` +
    `crates/hbr-cli/tests/goldens/hm109_cache_doctor_v1.json` /
    `hm109_diff_builds_v1.json` — all present. No drift found.
- **Status flips**: `milestones/HM-110.md` only (the earlier Phase-0
  ratchet already flipped HM-07..HM-38; no stale `todo` rows remain).

## (b) Capability, real seam, design tradeoffs, slice map

**Capability**: `hobereau generate [--check]` writes the deterministic
objectVersion-77 `.xcodeproj` for the selected project — synchronized
folders over the real target table, one shell-script build phase per
target invoking `hobereau build` (`alwaysOutOfDate = YES`), the
`Hobereau` `PBXAggregateTarget` as the external build target, one
shared scheme per native target — plus the CST-backed lossless editor
for existing pbxproj documents.

**Real seam**: the round-trip oracle is the REAL HM-36 lowering —
`hbr_pbxproj::import_project_report` must lower the generated document
back to a model equal to the canonical form (A1, asserted in
`tests/hm110_pins.rs::a1_*`). The synchronized folders are planned with
the REAL `hbr_pbxproj::sync::enumerate` the importer itself runs; the
schemes are verified through the REAL `hbr_pbxproj::import_schemes_in`;
the editor navigates the REAL HM-35 CST. No mirror trait, no oracle
harness standing in for a noun.

**Design tradeoffs**:
- **Sync-only v1**: targets whose files cannot be represented as
  synchronized folders (a file not on disk, a classification
  disagreement with Xcode's rules, dependency edges, build rules,
  non-macos platforms) refuse typed `HBR-2501` — the generator never
  drops a fact silently. The generated shape is exactly what the
  lowering accepts; `PBXLegacyTarget` is never emitted (the lowering
  refuses it, `HBR-0420`, ADR-0017 decision 4).
- **Canonical form as the A1 contract**: import defines target order
  (name-sorted), path rendering (`@repo/` anchors), and where
  `min_os`/platform live (the settings); the generator normalizes the
  handed model into that form, reports every normalization
  (`generate-report-v1` → `normalizations`), and the A1 pin asserts
  `import(generate(model)) == canonical(model)`.
- **BLAKE3 identity ids** (A2): `isa|identity` digests truncated to the
  24-hex format — two runs are byte-identical, an unrelated edit never
  renames an object, a collision refuses `HBR-2504`.
- **Script-driven targets**: Xcode builds nothing itself; the
  navigator is the viewer. Freshness is hobereau's decision
  (`alwaysOutOfDate`), the trust posture stays untrusted (`trusted:
  false`; a model carrying a trusted script refuses).

**Slice map**: a — generator core (canonical model + emitter + ids +
report); b — the CLI verb with `--check`; c — the CST editor + the
`hbr-pbxproj` sync fix + docs + the T3 CI lane. All three landed in
this session; each ended in observable e2e behavior (the pins file).

## (c) Modules / APIs / new seams

- New crate `crates/hbr-xcodegen` (workspace member): public API
  `generate_project`, `GeneratedProject::{round_trip, write,
  drifted_files, file_paths}`, `GenerateOptions`, `canonicalize` /
  `canonicalize_with`, `CanonicalModel::to_project`,
  `set_target_build_setting`, `set_project_build_setting`
  (`EditReport`/`Splice`), `IdAllocator`, `escape_string`; typed
  `XcodegenError` → registry `HBR-2501..2504` via `diagnostic()`.
- New CLI verb `hobereau generate [--check]`
  (`crates/hbr-cli/src/generate.rs`, dispatched before the pipeline
  stage like the other verb surfaces).
- **hbr-pbxproj additions (two, additive)**:
  - `decode_string` re-exported (the editor needs the parser's escape
    inverse; the function already existed `pub` in `cst.rs`).
  - `sync.rs::walk` **bug fix** (see (e)).

## (d) Tests / benches / results / not-run

- `cargo test -p hbr-xcodegen` — 8 lib unit tests + 6 pin tests green
  (A1 round-trip equality, A2 determinism + id stability + golden, A3
  splices + typed refusals over the generated document AND the
  checked-in `fixtures/import-report/xcodeproj-clean` Simple fixture,
  A4's T2 scheme-reader half, idempotence
  `generate(import(generate(p))) == generate(p)`, the disk-backed
  ghost-file refusal). RED first: the pins file was written before any
  implementation and captured exit 101 unresolved-API errors.
- `cargo test -p hbr-cli --test hm110_pins` — 3 CLI pins green
  (generate over the real `load_project` lowering of the demo app,
  byte-stable regeneration + `--check` pass, `--check` drift refusal
  exit 1 naming the drift).
- `cargo test -p hbr-pbxproj` — 30 green including the new
  `nested_file_exceptions_are_group_relative` regression.
- Full gates: `cargo xtask gates` (G0-G7, exactly CI) — transcript in
  status.md; the allow/expect grep = 0 matches; benches compile
  (`cargo test --workspace --benches` inside G3/G5); no bench added —
  HM-110 names no performance budget.
- **Not-run (explicit)**: A4's T3 half — the real `xcodebuild -list`
  acceptance (feature `xcodegen-t3`, `#[ignore]`, the macOS corpus job
  runs it: `.github/workflows/macos.yml`). No macOS host in this
  sandbox; the T2 scheme-reader half covers the document shape on
  Linux.

## (e) Drift + micro-debt cleaned

- **hbr-pbxproj sync bug (HM-36 fallout, fixed, evidence-backed)**:
  `walk` subtracted the *nested* directory prefix below depth 1, so
  `SyncExceptions` paths — documented group-relative
  ("`Info.plist` or `Sub/inner.swift`") — never matched nested files;
  only top-level exceptions worked. The HM-36 tests only pinned
  top-level exceptions, so the defect survived. HM-110's A1 round-trip
  caught it (unclaimed fixture files landed as import resources).
  Fixed by threading the group prefix through the recursion; the new
  regression test pins the documented semantics. No renumbering, no
  plan prose edited.
- `decode_string` export rides the existing `pub` item — additive,
  nothing renumbered.
- Registry: the hbr-xcodegen `25xx` block appended between 24xx and
  26xx (global ascending, append-only note carried); codegen at 500
  constants.
- Milestone front matter untouched except the `status:` flip (C.8).

## (f) Example + how to run

```sh
cargo run -p hbr-xcodegen --example generate_xcodeproj
# round-trip ok: 2 target(s), objectVersion 77, pbxproj N bytes
# edit ok: 2 splice(s) on target App, document N -> N+4 bytes
# wrote …/Demo.xcodeproj/project.pbxproj (+ the shared scheme)

cargo test -p hbr-xcodegen --test hm110_pins
cargo test -p hbr-cli --test hm110_pins
hobereau generate --repo examples/hello-macos [--check]
```

## (g) Gaps / risks

- The T3 `xcodebuild -list` acceptance has never actually run — the
  macOS corpus lane carries it; a scheme-shape detail Xcode dislikes
  would surface there (the schemes carry the four-attribute
  BuildableReference the real reader requires, so the risk is low).
- Explicit file-reference lists (targets whose files cannot form
  synchronized folders) are future scope; today they refuse `HBR-2501`
  with the reason named.
- Generation is one-way by design (the milestone's risk row: Xcode
  rewrites projects on open); deterministic regeneration is the
  documented recovery, and `--check` gates the drift.

Per-file history lives on `feat/xcodegen-deterministic-xcodeproj`.
