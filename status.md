# STATUS.md — hobereau handoff (session of 2026-12-08, eleventh session)

> Session eleven summary: **HM-25 shipped** (hbr-compile II: swiftc action
> factory — per-module batch/WMO compile actions, settings-driven argv
> synthesis, five-kind output-file-map, fingerprint-scoped module-cache
> redirect, canonical ModuleProduct CAS bundle — green end-to-end, tree
> left dirty, no commits). The session verified the session-ten handoff:
> HM-24 was landed in commits (`740b92d`..`276847a`), and the baseline
> gates were re-run clean before any change (679 tests, clippy pedantic,
> fmt, docs, MSRV 1.90, docs-check 129/129). Registry now 138 constants
> (HBR-0612..0613 added). Next milestone: **HM-26 (hbr-link I: Linker
> trait, Ld64Linker, typed flags — largely present from the v1 era but
> with no HM-26 pin tests/goldens/example-of-record; read its pins first)**.
> `ship validate` must be run on the dirty tree.

## What was completed this session

One milestone, full TDD per pin, all gates green, tree dirty:

- **HM-25 — hbr-compile II: swiftc action factory** (the v1-era factory
  compiled one file per action with a fixed argv and a two-key
  output-file-map; HM-25's nouns were `missing`):
  - `crates/hbr-compile/src/swift.rs` (new): the pure settings→argv
    synthesis (`swift_compile_argv`, `SwiftCompilePlan`): `-module-name`,
    `-parse-as-library` (library products), `-swift-version` (A4: derived
    from `SWIFT_VERSION` — the `SwiftPM` lowering bakes the tools-version
    default into the target settings per HM-21 — normalized
    4/4.2/5/6, unknown values fail closed `HBR-0612`),
    `-strict-concurrency=<level>` from `SWIFT_STRICT_CONCURRENCY`
    (default `complete` in Swift 6 mode, unset in mode 5), `-target
    arm64-apple-macos<min>`, `-sdk` (probed SDK root; the KEY argv drops
    the pair — SDK identity rides `sdk_fingerprint`, the same contract
    the link stage applies to `-syslibroot`), `-F`/`-I`
    (`FRAMEWORK_SEARCH_PATHS`/`HEADER_SEARCH_PATHS`), `OTHER_SWIFT_FLAGS`
    verbatim, driver-mode policy (A-scope: batch mode for debug
    (`-enable-batch-mode`), WMO for release (`-wmo`);
    `SWIFT_COMPILATION_MODE` overrides; `-Onone`/absent → batch,
    `-O*` → WMO), `-num-threads` from the plan, the implicit module cache
    redirected to repo-relative `build/modcache/<toolchain-fingerprint>`,
    both prefix maps (`-file-prefix-map`/`-debug-prefix-map`), `-MD`-style
    dependency emission (`-emit-dependencies` + the map's dependencies
    entries), `-output-file-map`, `-index-store-path`
    (`COMPILER_INDEX_STORE_ENABLE=YES`), `-emit-objc-header(-path)`
    (`SWIFT_OBJC_INTERFACE_HEADER_NAME`), and the repo-relative sources.
    Plus `ModuleProduct` — the canonical CAS payload of a module compile
    (encoding v1: entry count, then sorted `path | bytes` pairs; decode is
    total, a truncated/empty payload fails closed `HBR-0613`) — and
    `parse_as_library(Product)`.
  - `crates/hbr-compile/src/actions.rs`: `SwiftUnit` is now per-MODULE
    (`sources` replaces the per-file `source`; `platform`/`settings`/
    `parse_as_library`/`num_threads` added); `swiftc_action` digests the
    sorted source list into the key (A1: any source edit moves exactly the
    owning module's key), keys through the `-sdk`-stripped argv, exposes
    `normalized_argv()`/`objects()`/`interface_path()`/`map_path()`/
    `map_content()`, and `run()` bundles objects + interface into the
    `ModuleProduct` payload. Clang/PCH keys drop `-isysroot` the same way
    (the latent v1 gap that would have failed keying once a real probed
    SDK reached `clang_action`).
  - `crates/hbr-compile/src/filemap.rs`: `output_file_map(module, sources,
    interface)` carries the five kinds (object, swiftmodule, swiftdeps,
    dependencies, diagnostics; A2 byte-stable, token values) with the
    module interface on the primary (first sorted) source only.
  - `crates/hbr-compile/src/target.rs`: one module action per swift target
    (later clang sources still lower — flag-driven, not a loop break);
    `KNOWN_SETTINGS` grows to 19 (the swift set added, all fail-closed
    through the HM-19 stack, `HBR-0610`); new public `target_compile_plan`
    returning `TargetCompilePlan { actions, objects: Vec<ObjectArtifact>
    }` (path + owning key + `module_bundle` flag — the link stage's
    declared inputs); `target_compile_actions` stays as the action half.
  - `crates/hbr-cli/src/pipeline.rs`: consumes the plan's object artifacts
    (per-module entries share the module key) and decodes the
    `ModuleProduct` bundle for per-object digests on cache-hit rebuilds;
    the dead `object_path`/`action_source` helpers are gone.
  - Registry: HBR-0612 (`swift_setting_invalid`), HBR-0613
    (`module_product_invalid`) appended to the 06xx block; `cargo xtask
    codegen` → 138 constants.
  - `examples/compile_swift_fake.rs` (the named HM-25 deliverable): two
    targets lower → scheduled builds (cache short-circuit; the A1 edit
    re-runs exactly the owning module) → bundle decode → argv + map
    printouts. Zero real tools.
- Pins A1–A4 verbatim in `tests/hm25_pins.rs` (12 tests: the A1
  fake-tool scheduler run, A2 byte-stability + token scan, A3 output
  scan, A4 model derivation + fail-closed values, driver-mode policy,
  flag set, `parse_as_library` routing, five-kind map, bundle round-trip,
  run payload, failure diagnostics, target wiring).
- Bench added (no budget named by HM-25; kept in the existing target):
  `swiftc_action_key_build` (8-source module). Existing benches unchanged.

## Architectural decisions made

- **One swiftc action per MODULE, not per file** (A1's "the owning
  module's compile action"): batch/WMO compiles are one invocation per
  module, and per-file keys would be semantically wrong for Swift's
  cross-file type inference. The v1-era per-file action (HM-09-era demo
  shape) is superseded; HM-09's per-file pins are untouched — they are
  exercised on clang actions and HM-09 is a DONE row.
- **The module action's CAS payload is the canonical `ModuleProduct`
  bundle** (objects + interface, length-prefixed, sorted): a
  multi-output compile caches under one key without losing any product,
  and the link stage's per-object digests stay exact on cache-hit
  rebuilds by decoding the bundle.
- **The `-sdk` pair is stripped from the KEY argv** (SDK identity rides
  the key's `sdk_fingerprint`): the SDK root sits outside the worktree
  root and the [`KeyRewriter`] rejects out-of-root absolute paths — the
  same contract the link stage applies to `-syslibroot`. The latent v1
  `-isysroot` keying gap in `clang_action`/`pch_action` was fixed the
  same way (keys with `sdk_root: None` are unchanged, so no prior pin
  moves).
- **The executed swiftc argv is repo-relative** (sources, map, module
  cache): A3's scan applies to the executed argv, not just the keyed
  preimage — the checkout path appears only inside the two prefix-map
  flags.
- The scope's `-emit-module` rides the module-interface entry of the
  output-file-map and the existing HM-09 explicit-module factory
  (`swift_module_actions` already synthesizes `-emit-module`); a separate
  `-emit-module` invocation would drop the objects, and explicit modules
  themselves are FENCED to HM-42.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over src/ crates/ tests/ benches/ examples/ = 0;
`cargo test --workspace --all-features` **701 passed / 0 failed** (was
679; +22 HM-25); `cargo test --workspace --benches` exit 0;
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129; **G7 MSRV `cargo +1.90 check
--workspace --all-targets` exit 0**. Both hbr-compile examples run
(exit 0). Build env: rustup/rustc 1.99.1; export
`PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`.
**G4 `cargo deny` NOT run** (cargo-deny not installed in the sandbox;
this milestone adds no external dependency).
**T3 real-swiftc NOT run** (no swift toolchain in the sandbox; HM-25's
tiers are T1/T2 only per the milestone front matter — no corpus test was
required; CI owns any real-toolchain run).
Gotchas for the next session: (1) HM-25's module actions mean the CLI
plan dump carries `swiftc:<Target>` ids (one per swift target) — anything
keying on `swiftc:<source>` must switch to the plan's object artifacts;
(2) `SwiftcAction::run` reads every declared product — a fake script must
create the objects AND the `.swiftmodule` (see `tests/common/mod.rs` in
hbr-cli); (3) `ObjectArtifact.module_bundle` distinguishes bundle
payloads (swift) from plain object payloads (clang) for cache-hit
digests; (4) registry entries stay globally ascending — 0612/0613 taken,
next hbr-compile codes start at 0614; (5) `xtask codegen` writes
codes.rs — run it after any registry edit; (6) clippy `doc_markdown`
fires on bare `SwiftPM`/`KeyRewriter` in docs — backtick them.

## Explicitly left undone (next milestones)

- **HM-26 (hbr-link I: Linker trait, Ld64Linker, typed flags) is next
  and eligible** (depends HM-13/17/19/09 — all done). The v1-era crate
  already carries the `Linker` trait (`linker.rs`), `Ld64Linker`,
  `PeregrineLinker` and `LinkFlags`, but the HM-26 pin tests
  (unknown-flag refusal, ordered object digests, golden-stable argv),
  goldens and example-of-record do not exist. Read `milestones/HM-26.md`
  fully and inventory the crate against its pins before writing red
  tests.
- HM-27 (PeregrineLinker via pgr CLI) is partially present from the v1
  era (`peregrine.rs`); HM-28 (deterministic ar writer, lipo) is missing.
- The HM-23 drift items (conditional settings reach the lowering,
  `.define` label form) and the HBR-0503 remediation text remain open
  follow-ups, not blockers.
- Milestone front-matter drift untouched per C.8: HM-07..HM-25 say
  `todo` but are implemented (status.md + the PR scoreboard are the
  evidence; a docs milestone or the human merge step marks them).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-26.md` fully, then `crates/hbr-link/src/` (linker.rs,
   ld64.rs, request.rs, session.rs) — inventory what the v1-era crate
   does vs HM-26's pins (quote each pin verbatim and mark
   done/partial/missing first). The HM-24/HM-25 synthesis pattern and
   `tests/hm25_pins.rs` are the model to follow.
2. First micro-step (TDD red): create `crates/hbr-link/tests/hm26_pins.rs`
   quoting HM-26's pins; the not-yet-implemented ones must fail before
   any change lands.
3. Registry: next hbr-link codes continue the 07xx block (verify the
   highest used code with `grep -c MESSAGE crates/hbr-diag/src/codes.rs`
   = 138).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the `-D
   warnings` doc build, `cargo +1.90 check --workspace --all-targets`,
   `cargo xtask docs-check`, run every touched example once. Leave the
   tree dirty; refresh `ship.toml` (one [[commit]] per dirty file,
   `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and this
   file. Zip = full tracked tree + explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
