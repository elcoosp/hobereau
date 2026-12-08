# STATUS.md — hobereau handoff (session of 2026-12-08, tenth session)

> Session ten summary: **HM-24 shipped** (hbr-compile I: clang action
> factory — settings-driven argv synthesis, PCH actions, tool-diagnostic
> parsing, compile_commands fragments, R0 date-time hygiene — green
> end-to-end, tree left dirty, no commits). The session verified the
> session-nine handoff: HM-23 was landed in commits (`93c8b8b`..`e676c83`),
> and the earlier rows' pin files were spot-checked (hm15/hm17/hm19/hm20/
> hm23). Registry now 136 constants (HBR-0610..0611 added). Next
> milestone: **HM-25 (hbr-compile II: swiftc action factory; depends
> HM-24, done in this session's tree)**. `ship validate` must be run on
> the dirty tree.

## What was completed this session

One milestone, full TDD per pin, all gates green, tree dirty:

- **HM-24 — hbr-compile I: clang action factory** (the v1-era factory
  keyed correctly but synthesized a fixed five-flag argv; HM-24's nouns
  were `missing`):
  - `crates/hbr-compile/src/clang.rs` (new): the pure settings→argv
    synthesis (`clang_compile_argv`, `ClangCompilePlan`): `-x` per family,
    `-target arm64-apple-macos<min>` + `-arch arm64`, `-isysroot` from the
    probed SDK root (`CompileConfig::sdk_root`, the HM-17 seam), defines
    (quote-grouped values), include paths, `OTHER_CFLAGS`/`OTHER_CPLUSPLUSFLAGS`
    routed per family, `-std` per family, `-fmodules`, `-O<level>`, `-g`,
    both prefix maps, `-Wdate-time`/`-Werror=date-time` (R0 strict, A.7),
    `-MD -MF`, `-include-pch`; `source_language` (extension routing, fail
    closed HBR-0609); `CompileCommandFragment` + JSON for HM-106 (A1/A2).
  - `crates/hbr-compile/src/actions.rs`: `ClangUnit` gains `settings` +
    `pch` (`PchInput` = path + PCH action key); new `PchUnit`/`PchAction`/
    `pch_action` (`clang -x c-header` → `build/<target>/<stem>.pch`, keys on
    the prefix header + discovered includes, dependents embed the PCH key —
    A4); the executed argv is now repo-relative (the checkout path appears
    only inside the prefix-map flags — A2); `ClangAction::normalized_argv()`
    renders the key's typed argv; `CompileConfig` gains `sdk_root` +
    `settings_stack`; `expect_ok` attaches parsed related diagnostics to
    `HBR-0606`.
  - `crates/hbr-compile/src/diagnostics.rs` (new): `parse_tool_diagnostics`
    — clang stderr → typed `Diagnostic`s (`HBR-0611`) with severity mapping
    and repo-relative span labels; unparsable lines ride as notes.
  - `crates/hbr-compile/src/target.rs`: fail-closed expansion of the 11
    known C-family settings through the effective stack (`HBR-0610` on
    failure), `GCC_PREFIX_HEADER` → one PCH action per target wired into
    every clang unit, `MACOSX_DEPLOYMENT_TARGET` overrides `Target::min_os`.
  - `crates/hbr-compile/src/error.rs`: `SettingUnresolved` (`HBR-0610`).
  - Registry: HBR-0610 (`setting_unresolved`), HBR-0611 (`tool_diagnostic`)
    appended to the 06xx block; `cargo xtask codegen` → 136 constants.
  - `examples/compile_clang_fake.rs` (the named HM-24 deliverable): HM-19
    stack → PCH + clang units → two scheduled builds (cache short-circuit)
    → A4 include-discovery invalidation → fragment + parsed diagnostic
    printouts. Zero real tools.
- Pins A1–A4 verbatim in `tests/hm24_pins.rs` (12 tests + 1 `#[ignore]`d
  T3 real-clang R0 test behind the new `corpus` feature, per A.12).
- Bench added (no budget named by HM-24; kept in the existing target):
  `clang_compile_argv_synthesis` ≈ 1.55 µs; existing
  `clang_action_key_build` ≈ 84.5 µs (sandbox hardware, not a claim).

## Architectural decisions made

- **Repo-relative executed argv** (A2 literally true of the executed argv,
  not just the keyed preimage): the driver already ran tools with `cwd =`
  the root. The in-repo fake scripts (`tests/compile.rs`, both examples)
  now pin the factory's own synthesized argv through `-MF`, so a synthesis
  regression fails loudly.
- **The factory consumes expanded settings** (expansion stays in
  `hbr-model` per HM-19): `CompileConfig::settings_stack` takes the
  canonical `target_settings_stack` composition; `None` falls back to the
  target's own layer with condition parameters absent. The known-setting
  set is closed (`KNOWN_SETTINGS`, 11 names) and fails closed `HBR-0610`.
- **PCH dependents embed the PCH action key** as a key setting — the same
  constructive-trace pattern the HM-09 explicit-module actions use; no new
  key mechanism.
- **`-target` + `-arch` both synthesized** (the scope names both); the
  deployment triplet replaces the old `-mmacosx-version-min`-only argv.
- The T3 tier rides a new `corpus` feature on hbr-compile (A.12's
  `#[cfg(feature = "corpus")] #[ignore]` convention; no crate had one
  before).

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over src/ crates/ tests/ benches/ examples/ = 0;
`cargo test --workspace --all-features` **679 passed / 0 failed**;
`cargo test --workspace --benches` exit 0; `cargo test --workspace
--all-features r0` 1 passed; `RUSTDOCFLAGS="-D warnings" cargo doc
--workspace --no-deps` clean; `cargo xtask docs-check` 129/129; **G7 MSRV
`cargo +1.90 check --workspace --all-targets` exit 0** (toolchain installed
this session). Both hbr-compile examples run (exit 0). Build env: rustup/
rustc 1.99.1; export `PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`.
**G4 `cargo deny` NOT run** (cargo-deny not installed in the sandbox; this
milestone adds no external dependency).
**T3 A3 real-clang NOT run** (no clang in the sandbox and no root to
install one — apt denied; the test is feature-gated + `#[ignore]`d, CI owns
the run).
Gotchas for the next session: (1) `ScriptStep` matches segment-wise argv
prefixes — after the synthesis change the fake scripts must pin the
synthesized argv (see `tu_pattern` in `examples/compile_clang_fake.rs`);
(2) `common::config` now takes `Arc<dyn ToolDriver>` — clone with
`Arc::clone(&x) as Arc<dyn ToolDriver>` at `Arc<FakeDriver>` call sites
(the T3 test passes a `RealDriver` through the same helper); (3) clippy
`doc_markdown` fires on bare `compile_commands` in `///` docs — backtick
it; (4) registry entries stay globally ascending — 0610/0611 taken, next
hbr-compile codes start at 0612; (5) `xtask codegen` writes codes.rs —
run it after any registry edit.

## Explicitly left undone (next milestones)

- **HM-25 (hbr-compile II: swiftc action factory, size L) is next and
  eligible** — depends HM-24 (done in this tree). Read
  `milestones/HM-25.md` fully, then inventory `swiftc_action`
  (`crates/hbr-compile/src/actions.rs` — it still carries the v1-era fixed
  argv) against its pins before writing the red tests. The HM-24 synthesis
  pattern (`clang.rs`) and the `settings_stack`/`sdk_root` config fields
  are the model to follow; `LoweredPackage` (`crates/hbr-swiftpm/src/lower.rs`)
  is the importer hand-off to consume.
- HM-26 (hbr-link I) needs HM-13/HM-17/HM-19/HM-09 — all done; it is the
  parallel-lane alternative (rule B.3: two milestones touching different
  crates may go in parallel, but one session = one milestone).
- The HM-23 drift items (conditional settings reach the lowering,
  `.define` label form) and the HBR-0503 remediation text remain open
  follow-ups, not blockers for HM-25.
- `cargo deny` not run this session (tool unavailable in sandbox).
- Milestone front-matter drift untouched per C.8: HM-07..HM-24 say `todo`
  but are implemented (status.md + the PR scoreboard are the evidence; a
  docs milestone or the human merge step marks them).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-25.md` fully, then `crates/hbr-compile/src/actions.rs`
   (`swiftc_action`) and `src/filemap.rs` — inventory what the current
   swiftc factory does vs HM-25's pins (quote each pin verbatim and mark
   done/partial/missing first). Reuse the HM-24 synthesis shape
   (`ClangCompilePlan` → a `SwiftCompilePlan`) and the
   `settings_stack`/`sdk_root` fields.
2. First micro-step (TDD red): create `crates/hbr-compile/tests/hm25_pins.rs`
   quoting HM-25's pins; the not-yet-implemented ones must fail before any
   change lands.
3. Registry: next hbr-compile codes start at HBR-0612 (verify with `grep -c
   MESSAGE crates/hbr-diag/src/codes.rs` = 136).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the `-D
   warnings` doc build, `cargo +1.90 check --workspace --all-targets`,
   `cargo xtask docs-check`, run every touched example once. Leave the
   tree dirty; refresh `ship.toml` (one [[commit]] per dirty file,
   `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and this
   file. Zip = full tracked tree + explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
