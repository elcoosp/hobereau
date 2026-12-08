# STATUS.md — hobereau handoff (session of 2026-12-08, ninth session)

> Session nine summary: **HM-23 shipped** (hbr-swiftpm III: lowering into
> the model — source discovery, resource bundles with `Bundle.module`
> accessors, synthesized C module maps, settings lowering under the
> tools-version gates — green end-to-end, tree left dirty, no commits).
> The session verified the session-eight handoff: HM-22 was landed in
> commits (`0ba34c4`..`d225612`), HM-19/HM-20 done in code
> (`tests/hm19_pins.rs`, `tests/hm20_pins.rs`). Registry now 134
> constants (HBR-0513..0516 added). Next milestone: **HM-24 (hbr-compile
> I: clang action factory; depends HM-14+HM-17+HM-19+HM-09, all done in
> code)**. `ship validate` must be run on the dirty tree.

## What was completed this session

One milestone, full TDD per pin, all gates green, tree dirty:

- **HM-23 — hbr-swiftpm III: lowering into the model** (was `missing`:
  the v2-era `lower.rs` carried declared paths only, explicitly deferred
  settings/discovery/bundles/maps to HM-23):
  - `crates/hbr-swiftpm/src/discover.rs` (new): the on-disk discovery
    engine mirroring SwiftPM's loader, verified against the SwiftPM 6.0
    snapshot sources (sparse-cloned during the session; facts cited
    inline): predefined roots (`Sources`/`Source`/`src`/`srcs`, `Tests`
    for test targets, `Plugins`), declared `path:`, `<root>/<name>`
    candidate, tools ≥ 5.9 whole-directory rule for a single common-root
    target, the `moduleNotFound` text on failure (A2); sorted walk with
    dot-file skip, `xcodeproj`/`playground`/`xcworkspace` skip,
    manifest-file skip at the package root, exact-path exclusion pruning,
    opaque directories as single resource entries (tools ≥ 5.3), `.lproj`
    localization parents; the rule tables (swift / clang / asm tools ≥ 5
    / modulemap / headers / resource extensions), declared `sources:`
    disabling only auto-compile matching; `.process`/`.copy` rules with
    descendant matching (A1); mixed-language fail closed (HM-43 fence).
  - `crates/hbr-swiftpm/src/lower.rs`: `LoweredPackage` +
    `lower_package_at` — the end-to-end seam: discovered sources/
    headers/resources into `hbr_model::Target`, `ResourceBundle`
    (`<Pkg>_<Target>` naming per SwiftPM `PackageBuilder:982`) with the
    synthesized hermetic `Bundle.module` accessor (A1), and the C target
    module maps via the `ModuleMapGenerator` rules + exact content shape
    (A3, golden `tests/golden/hm23_module_map.txt`); settings lowering
    maps the four arrays onto SwiftPM's assignment table
    (`GCC_PREPROCESSOR_DEFINITIONS` / `SWIFT_ACTIVE_COMPILATION_
    CONDITIONS` / `HEADER_SEARCH_PATHS` / `LINK_LIBRARIES` /
    `LINK_FRAMEWORKS` / `OTHER_*FLAGS` / `SWIFT_VERSION`) with the
    default `SWIFT_VERSION` from the tools version; `lower_package`
    (declaration-only, unchanged signature) now lowers settings too.
  - `crates/hbr-swiftpm/src/tools_version.rs` (new): `ToolsVersion`
    (numeric component order) + the member gate table per the versioned
    `PackageDescription` overlays: 5.0 (define/unsafeFlags/
    headerSearchPath/linkedLibrary/linkedFramework), 5.8
    (enableUpcomingFeature/enableExperimentalFeature), 5.9
    (interoperabilityMode), 6.0 (swiftLanguageMode, SE-0435) — A4: newer
    features fail closed `HBR-0514`, unmapped members fail closed
    `HBR-0515`.
  - `crates/hbr-swiftpm/src/manifest.rs`: settings arguments accept
    enum-case words (`.swiftLanguageMode(.v5)`); the args loop is
    extracted into `parse_setting_args` (was 101 lines over the pedantic
    cap).
  - `crates/hbr-swiftpm/src/error.rs`: `SourceDiscovery` (HBR-0513),
    `ToolsVersionGate` (0514), `SettingsMemberUnsupported` (0515),
    `ResourceRuleDuplicate` (0516) — every variant typed with
    `diagnostic()` and crate-origin context.
  - Registry: HBR-0513..0516 appended to the 05xx block; `cargo xtask
    codegen` → 134 constants; block order ascending.
  - `examples/spm_lower.rs`: new HM-23 section builds a real fixture
    tree under a temp dir and runs `lower_package_at` end-to-end.
- Pins A1–A4 verbatim in `tests/hm23_pins.rs` (12 tests on the real
  seams: real temp-dir file systems, the golden harness, typed
  diagnostics; the declaration-only contract `tests/lower.rs` stays
  green untouched).
- No bench added: HM-23 names no performance budget (DoD: benches where
  a budget exists).

## Architectural decisions made

- The full lowering returns `LoweredPackage` (targets + bundles + module
  maps) rather than mutating `hbr-model`: the model crate is untouched
  (HM-18 fence preserved), and the bundle/module-map records are the
  hand-off seams for HM-24 (compile), HM-29 (bundle) and HM-72
  (resources). No importer types leak past `hbr-model`.
- Hermeticity deltas vs SwiftPM, documented in `discover.rs` and the PR
  body: module-map and accessor paths are target-relative (SwiftPM uses
  absolute paths and embeds the absolute build path in the accessor
  probe); the accessor probes the name-derived candidates only.
- `.docc` ignored / `.xcprivacy` copied (Xcode-build choice) — flagged
  for HM-72.
- Conditional (`.when`) settings cannot reach the lowering today (the
  flat subset routes those manifests to the dump fallback, and the
  dumped JSON carries no settings) — reported as drift with the
  follow-up, not silently skipped.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over crates/ xtask/ tests/ benches/ examples/ = 0;
`cargo test --workspace --all-features` 663 passed / 0 failed;
`cargo test --workspace --benches` exit 0 (36 bench targets);
`cargo test -p hbr-cli --test cli r0` 1 passed;
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129; **G7 MSRV `cargo +1.90 check
--workspace --all-targets` exit 0** (toolchain installed this session).
**G4 `cargo deny` NOT run** (cargo-deny not installed in the sandbox;
this milestone adds no external dependency). All three hbr-swiftpm
examples run (exit 0). Build env: rustup/rustc 1.99.1 installed this
session; export `PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`.
Gotchas (new this session): (1) clippy `doc_markdown` also fires on
pin-quotes inside `///` docs — backtick `SwiftPM`/`hbr-model` inside the
verbatim quotes (same convention as `tests/lower.rs`); (2)
`clippy::format_push_string`/`write_with_newline` — build strings with
`writeln!` into `String`; (3) `clippy::unnecessary_wraps` on helpers
whose `Result` is never `Err` — return the plain value; (4) the
filesystem filled up mid-gate (9.9G root): `cargo clean` + removing the
old MSRV toolchain frees ~6 GB; a stray rust-lld `core` dump appeared at
the repo root once — delete it before zipping; (5) registry entries stay
globally ascending — 0513..0516 taken, next swiftpm codes start at 0517.

## Explicitly left undone (next milestones)

- **HM-24 (hbr-compile I: clang action factory, size L) is next and
  eligible** — depends HM-14+HM-17+HM-19+HM-09, all done in code. Read
  `milestones/HM-24.md` fully, then inventory `crates/hbr-compile/src/`
  (the v2-era factories) against its pins before writing the red tests.
- HM-25 (hbr-compile II: swiftc action factory) needs HM-24.
- The HM-23 drift items in the PR body (conditional settings reach the
  lowering, `.define("X", to: "V")` label form) are follow-ups, not
  blockers for HM-24.
- `cargo deny` not run this session (tool unavailable in sandbox).
- Milestone front-matter drift untouched per C.8: HM-07..HM-23 say
  `todo` but are implemented (this file is the evidence; a docs milestone
  or the human merge step marks them).
- The registry remediation text of `HBR-0503` predates v3 support
  (append-only; needs a docs milestone).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-24.md` fully, then `crates/hbr-compile/src/` —
   inventory what the current factories do vs HM-24's pins (quote each
   pin verbatim and mark done/partial/missing first). `LoweredPackage`
   (`crates/hbr-swiftpm/src/lower.rs`) is the importer hand-off to
   consume.
2. First micro-step (TDD red): create
   `crates/hbr-compile/tests/hm24_pins.rs` quoting HM-24's pins; the
   not-yet-implemented ones must fail before any change lands.
3. Registry: next swiftpm codes start at HBR-0517; hbr-compile owns the
   06xx block (verify with `grep -c '\[\[diag\]\]'
   crates/hbr-diag/registry.toml` = 134).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the
   `-D warnings` doc build, `cargo +1.90 check --workspace
   --all-targets`, `cargo xtask docs-check`, run every touched example
   once. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per
   dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file. Zip = full tracked tree +
   explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
