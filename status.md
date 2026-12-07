# STATUS.md — hobereau handoff (session of 2026-12-07, seventh session)

> Session seven summary: **HM-19 and HM-20 both shipped** (the plan-ordered
> pair, green end-to-end, tree left dirty, no commits). HM-19 = the
> settings-stack refactor (`settings.rs` 162-line v1 subset torn down →
> `settings/` module: recursive expansion engine with cycle guard, the
> Swift Build–pinned 12-modifier set, conditional settings with
> specificity + lexicographic tie-break, hermetic builtins under
> `.hobereau/build`, attributed settings catalog, `HBR-0413..0415`,
> spike S9 → ADR-0016). HM-20 = the layered configuration
> (`config.rs`: defaults < user < repo < local < env < CLI with per-key
> origins, unknown-key warnings with span + did-you-mean, reserved
> manifest tables, JSON Schema + drift test + golden,
> `schema_version` migration framework, `HBR-0416..0418`). Registry now
> 124 constants. Next milestone: **HM-21 (hbr-swiftpm I: Package.swift
> parser; depends HM-18+HM-16+HM-10, all done in code)** — different
> crate, no blockers. `ship validate` must be run on the dirty tree.

## What was completed this session

Two milestones, full TDD per pin, all gates green, tree dirty:

- **HM-19 — hbr-model II: settings stack and expansion** (was
  `needs-refactor`: v1 `settings.rs` had only `$(VAR)` + `identifier`,
  flat one-level expansion, no conditionals/builtins/catalog/cycles):
  - `crates/hbr-model/src/settings/mod.rs`: `SettingsStack` keeps the
    v1-compatible surface and adds `resolve`/`resolve_for`/`expand_for`;
    `layer_names` + `CANONICAL_LAYERS` pin the canonical order
    (platform-defaults, builtins, project, project-xcconfig, target,
    target-xcconfig, cli); `target_settings_stack(project, target,
    context, cli)` is the composition seam over the HM-18 IR fields.
  - `settings/expansion.rs`: `$(`/`${`, nested names innermost-first,
    `$$`→`$` escape, `$(inherited)` lower-layer walk, chain-based cycle
    detection (`A -> B -> A`, HBR-0414), depth cap 64 (HBR-0402),
    balanced `$`-subexpression scanning (bare parens literal).
  - `settings/modifiers.rs`: the 12 documented modifiers with Swift
    Build semantics — `quote` = backslash-escaping NOT quote-wrapping,
    `identifier` replaces a leading digit, `c99extidentifier` keeps it,
    `rfc1034identifier` maps periods AND underscores to `-`, `suffix` =
    `.ext`, `dir` = trailing slash, `default=` suppresses the
    unknown-variable error. Unknown modifier → HBR-0413 (A2).
  - `settings/condition.rs`: `KEY[sdk=pat][arch=pat]` parsing
    (HBR-0415 fail-closed), fnmatch subset (`*`,`?`), missing param
    matches only `*`, specificity = count, tie-break = lexicographic
    canonical `[arch=…][sdk=…]` string (A3).
  - `settings/builtins.rs`: `SettingsContext` (+`with_sdk`/`with_arch`)
    → hermetic builtin layer: `SRCROOT="."`, `SYMROOT=.hobereau/build`,
    `BUILD_DIR=.hobereau/build/<config>`, the xcspec chain
    `CONFIGURATION_BUILD_DIR=$(BUILD_DIR)`,
    `BUILT_PRODUCTS_DIR=$(CONFIGURATION_BUILD_DIR)`,
    `OBJROOT=$(BUILD_DIR)/obj`, `TEMP_DIR`, `DERIVED_FILE_DIR` (A4).
  - `settings/catalog.rs` + `settings_catalog.toml`: 16 attributed rows
    (types string/path/pathlist, defaults, builtin flag); the
    platform-defaults layer is seeded from it.
  - Pins A1–A5 verbatim in `tests/hm19_pins.rs` (29 tests incl. the
    golden `tests/golden/settings_expand_v1.json`); v1 contract tests
    re-pinned in `tests/settings.rs` (the two superseded v1 pins —
    one-level expansion and literal `$$` — replaced per ADR-0016).
  - Spike S9 executed first: Swift Build sources read
    (`SWBMacro/MacroEvaluationProgram.swift`,
    `MacroExpressionParsing.swift`, `SWBUtil/String.swift`,
    `SWBCore/Specs/CoreBuildSystem.xcspec`) at
    `d266bfc7940e3634e2411e308d5338aa885b0872`; ADR-0016 in
    `docs/adr/0016-s9-settings-expansion-semantics.md`. The oracle
    capture half needs macOS hardware → HM-39.
- **HM-20 — hbr-model III: layered configuration** (was `partial`:
  manifest loader only, no layers/origins/schema/migration):
  - `crates/hbr-model/src/config.rs`: `LayeredConfig`
    (`push_defaults_layer`/`push_text_layer`/`push_env_layer`/
    `push_cli_layer`) → `resolve()` → `ConfigResolution { effective,
    warnings }`; `EffectiveConfig`/`EffectiveEntry`/`ConfigOrigin`/
    `ConfigValue` with `render_origin()` (the future
    `config show --origin` seam); unknown keys/sections → `HBR-0416`
    warnings (severity Warning, span, Levenshtein did-you-mean ≤ 3);
    env/CLI coercion fails closed `HBR-0417`; env mapping table
    (`HBR_CACHE_DIR`, `HBR_CACHE_VERIFY`, `HBR_BUILD_JOBS`,
    `HBR_DEVELOPER_DIR`, `HBR_LINK_BACKEND`, `HBR_PGR`).
  - `manifest.rs`: reserved tables `[targets]`/`[destinations]`/
    `[signing]`/`[unstable]` (empty legal, content → `HBR-0417` naming
    the table); `Manifest::config_entries()` typed→flattened bridge;
    `LinkBackend::as_str`; `pub(crate) partial_entries` (partial
    documents for non-repo layers — a layer without `[project]` parses).
  - JSON Schema: `config_json_schema()` + `schema_config_keys()`; A4
    drift test pins schema ↔ golden
    (`tests/golden/config_schema_v1.json`) ↔ typed keys both ways.
  - Migration: `CONFIG_SCHEMA_VERSION = 1`, `migrate_config` (future
    version → `HBR-0418`), `MigrationStep`/`MigrationChange`/
    `MigrationReport::render_diff` (step registry empty — no historical
    versions; rendering pinned by test).
  - Pins A1–A4 verbatim in `tests/hm20_pins.rs` (14 tests).
  - Consumer re-pin: `hbr-cli/src/project.rs` Manifest literal gained
    the 4 reserved fields.
- Registry: HBR-0413..0415 (HM-19) + HBR-0416..0418 (HM-20); `cargo
  xtask codegen` → 124 constants; block order kept ascending.

## Architectural decisions made

- Semantics are pinned to the open-source Swift Build sources, not
  invented (ADR-0016): the ADR names the exact files/behaviors and the
  phase-1 subset that fails closed.
- Self-reference without `$(inherited)` is a typed cycle here (Swift
  Build resolves it to the inherited value) — explicit `$(inherited)` is
  the sanctioned form; drift recorded in ADR-0016 decision 3 and the PR.
- Builtins are **layers**, not hidden context: `target_settings_stack`
  bakes the context into a `builtins` layer so context-free `expand()`
  still resolves builtins, and only conditional matching needs the
  `sdk`/`arch` values at resolve time.
- Text layers parse **partial documents** (`partial_entries`): the user/
  local layers have no `[project]`; only the full `Manifest`
  (`from_toml_str`) keeps the required-project contract.
- Reserved tables fail closed on content but are observable on the
  manifest (`manifest.signing.is_some()`) so HM-38/HM-70/HM-80 can detect
  authored intent.
- The settings catalog is manually ingested (reviewed TOML), not an
  automated Swift Build spec importer (ADR-0016 decision 6).

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over crates/ xtask/ tests/ benches/ examples/ = 0;
`cargo test --workspace --all-features` 605 passed / 0 failed;
`cargo test --workspace --benches` 195 targets ok;
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129. Bench: `model_settings/expand_4_refs_4_layers`
≈ 1.2 µs; `model_settings_hm19/resolve_conditional_inherited_chain` ≈
8.4 µs; `expand_builtin_macro_chain` ≈ 8.5 µs. **G4 `cargo deny` NOT run**
(cargo-deny not installed; no new external dependencies — the catalog and
ADR are first-party files). Both new examples run. Build env: rustup/rustc
1.99.1 freshly installed this session; export
`PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`.
Gotchas: (1) `${VAR}` inside a Rust **format string** is a named-arg
placeholder — use `${{VAR}}`; (2) clippy pedantic wants `BTreeSet` not
`BTreeMap<_, ()>` and backticks around `SwiftPM`/`BUILT_PRODUCTS_DIR`
in doc comments; (3) `LayeredConfig::push_text_layer` layer names must be
the canonical constants; (4) golden updates only with
`HBR_UPDATE_GOLDENS=1`; (5) registry entries must stay globally
ascending — 0413..0418 are taken, next model codes start at 0419
(the model block reserves 0409..0419).

## Explicitly left undone (next milestones)

- **HM-21 (hbr-swiftpm I: Package.swift parser + dump-package fallback,
  size L) is next and eligible** — depends on HM-18+HM-16+HM-10, all done
  in code. It touches a different crate (hbr-swiftpm); read
  `milestones/HM-21.md` then inventory the v1-era
  `crates/hbr-swiftpm/src/` (parser exists from v1; expect
  needs-refactor like HM-19).
- HM-23 (lowering) and HM-24 (compile factories) now both have their
  HM-19 dependency satisfied (settings stack); HM-23 also needs HM-20
  (done) and HM-22.
- HM-34 (xcconfig) fills the `project-xcconfig`/`target-xcconfig` layer
  slots; until then callers push those layers themselves.
- HM-30 (CLI) surfaces `config show --origin` via
  `EffectiveEntry::render_origin`; the real `HBR_*` env source and a
  disk-space source for the doctor also land there.
- The pbxproj/swiftpm importers still construct `provenance: None` and
  empty `headers`/`phases` (HM-18 FENCE; HM-35+ own spans).
- Milestone front matter drift untouched per C.8: HM-07..HM-10 say
  `todo` but are implemented; HM-19/HM-20 still say `todo` (this
  session's work is the evidence — mark them in the plan docs only via a
  docs milestone or the human merge step).
- `cargo deny` not run this session (tool unavailable in sandbox).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-21.md` fully, then `crates/hbr-swiftpm/src/` (parser,
   lower, dump) and its tests — inventory what the v1-era parser does vs
   HM-21's pins before writing the red tests (quote each pin verbatim
   and mark done/partial/missing first).
2. First micro-step (TDD red): create
   `crates/hbr-swiftpm/tests/hm21_pins.rs` quoting HM-21's pins; the
   not-yet-implemented ones must fail before any change lands.
3. Registry: hbr-swiftpm owns 05xx; codes currently end at HBR-0506
   (verify with `grep -c '\[\[diag\]\]' crates/hbr-diag/registry.toml`);
   append inside the block and run `cargo xtask codegen`.
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the
   `-D warnings` doc build, `cargo xtask docs-check`, run every touched
   example once. Leave the tree dirty; refresh `ship.toml` (one
   [[commit]] per dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file. Zip = full tracked tree +
   explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
