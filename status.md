# STATUS.md — hobereau handoff (session of 2026-12-07, sixth session)

> Session six summary: **HM-17 and HM-18 both shipped** (the plan-ordered
> pair, green end-to-end, tree left dirty). HM-17 = the v2 SDK model
> (`src/sdk.rs`, `src/plist.rs`) + the nine-check doctor rewrite over a
> data-driven `DoctorContext` (legacy v1 four-check doctor torn down) +
> HBR-0309..0313 + `fake_sdk` fixture builder + `doctor_fake` example +
> the 682 ns/3.3 ms fingerprint bench. HM-18 = the canonical IR refactor
> (`Workspace`/`Project`/typed `Dependency`/phases/`ImportProvenance`,
> nine-kind `non_exhaustive` `Product`, validation with cycle paths
> HBR-0409..0412, deterministic `dump_json` golden) + consumer re-pins
> across pbxproj/swiftpm/compile/bundle/cli/sign. A pre-existing flaky
> hbr-cas gc test was fixed (test bug, over-asserted a thread
> interleaving). `milestones/HM-17.md` and `milestones/HM-18.md` are
> done. **Next milestone: HM-19 (hbr-model II: BuildSettings stack and
> expansion, size L)** — HM-18 just rewrote `hbr-model`, so HM-19 starts
> exactly there; no registry or DAG blockers. `ship validate` exits 0
> (54 commit blocks).

## What was completed this session

Two milestones, full TDD per pin, all gates green:

- **HM-17 — hbr-toolchain II: SDK model and doctor** (was
  `missing + needs-refactor`: SDKSettings was never parsed anywhere —
  grep matched only opaque fixture bytes — and the doctor was the v1
  four-check `§12 HM-06` implementation):
  - `crates/hbr-toolchain/src/sdk.rs`: `SdkSettings` (five modeled
    fields + `ignored_keys` observability), `SdkValue`, `discover_sdks`
    over `Platforms/*.platform/Developer/SDKs` (all platforms, sorted),
    `Sdk::open` (JSON preferred, XML plist fallback, fail-closed),
    `sdk_fingerprint` (domain-separated BLAKE3 over canonical settings
    bytes; `SdkFingerprintDepth::Deep` adds the sorted rel-path+content
    tree hash). Shallow ≈682 ns (stat-free), deep ≈3.26 ms over a
    256-header SDK (`toolchain_sdk_hm17` bench group).
  - `crates/hbr-toolchain/src/plist.rs`: minimal XML plist reader
    (dict/array/string/integer/real/bool; binary plists and data/date
    fail closed with `HBR-0309`).
  - `crates/hbr-toolchain/src/doctor.rs`: full rewrite. Nine checks in
    fixed order — `xcode`, `license`, `first_launch`, `sdk`, `clt`,
    `disk_space`, `cache_dir`, `reflink`, `peregrine` — over
    `DoctorContext { env, driver, tmp_dir, cache_dir, free_bytes,
    min_free_bytes, volumes }` with `DoctorContext::minimal`. Probe
    failure still fails every check with the probe diagnostic (HM-16 A3
    kept verbatim). `render_json` carries
    `"schema": "hbr-doctor-report/v1"` (A3 golden).
  - Registry: HBR-0309 sdk_settings_invalid, 0310 license_not_accepted,
    0311 first_launch_incomplete, 0312 disk_space_low, 0313
    cache_dir_unwritable → codegen 114 (later 118 with HM-18).
  - Pins A1-A3 verbatim in `crates/hbr-toolchain/tests/hm17_pins.rs`
    (5 tests); committed golden `tests/goldens/doctor_report_v1.json`
    (path-normalized scratch roots, injected reflink so the golden is
    host-FS-independent).
  - Fixtures: `fake_sdk(developer_dir, platform, sdk_name,
    settings_json)` + `fake_toolchain` now writes a valid
    `SDKSettings.json` into the stub SDK.
  - Example `examples/doctor_fake.rs` rewritten (v1 HM-06 header gone);
    `hbr-cli` `pipeline::doctor` and its test re-pinned to the
    nine-check contract.
- **HM-18 — hbr-model I: canonical IR** (was `missing + needs-refactor`:
  no Workspace/Project/DependencyKind/phases/ImportProvenance/
  schema_version anywhere; legacy `Target` single-platform with
  `deps: Vec<String>`; closed 7-variant `Product` citing v1 "§5.6"):
  - New modules: `workspace.rs` (`Workspace::validate` + `dump_json` +
    `WORKSPACE_SCHEMA = "hbr-model-workspace/v1"`), `project.rs`
    (`Project`), `dependency.rs` (`Dependency` + six `DependencyKind`s),
    `provenance.rs` (`Importer`/`Span`/`ImportProvenance`).
  - `target.rs` rewritten: `{name, product, platforms: Vec<Platform>,
    min_os, sources, resources, headers, deps: Vec<Dependency>,
    settings, phases: Vec<BuildPhase>, provenance}` + `Target::new`
    (phase-1 macOS defaults) + `primary_platform()`.
  - `product.rs`: `#[non_exhaustive]`, nine kinds (+ `CommandLineTool`,
    `XCFramework`), `ALL.len() == 9`.
  - Validation (HM-18 scope, each with its own code): duplicate names
    HBR-0410 (projects across workspace, targets per project), missing
    sources HBR-0411, unknown target-kind edge HBR-0412, dependency
    cycle HBR-0409 with the full path in the message
    (`App -> Lib -> Tool -> App`) via module-level DFS (`visit`).
  - Dump determinism: projects/targets name-sorted; sources/resources/
    headers/deps/phases keep importer order (semantic); no absolute
    paths; committed golden `tests/golden/model_dump_v1.json`.
  - **Manifest section rename**: `manifest::Project` →
    `manifest::ProjectSection` (no consumer imported the type by name);
    the IR `Project` now owns the root export. `Manifest.project` field
    unchanged in name/type-shape.
  - Registry: HBR-0409..0412 appended for hbr-model; block table
    amended — model blocks 0401-0404 + 0409-0419, pbxproj 0405-0408 +
    0420-0499 (A.5 row "HBR-04xx+30xx"); no code renumbered; codegen 118
    constants.
  - Consumers re-pinned (compile-only, no behavior change beyond the new
    fields): pbxproj `import.rs` (typed target edges, platforms vec),
    swiftpm `lower.rs` (`validate_dependency` now returns typed
    `Dependency` — Target vs Product resolved by name sets), bundle
    `plan.rs` (wildcard product arms → `ProductNotBundle` for the two
    new kinds; `primary_platform()`), compile `target.rs`, cli
    `project.rs`/`pipeline.rs`, sign example/bench/common, all affected
    examples/tests/benches.
  - Pins A1-A4 verbatim in `crates/hbr-model/tests/hm18_pins.rs`
    (7 tests); example `examples/model_dump.rs`.
- **Flaky hbr-cas test fixed** (micro-debt, test bug): 
  `crates/hbr-cas/tests/action_cache.rs::gc_takes_the_advisory_lock...`
  asserted one lucky thread interleaving (`removed_blobs == 1` AND "the
  concurrent put survives") while HM-10 A2 ("GC keeps reachable blobs
  and removes unreachable ones") is ordering-agnostic. Rewritten to pin
  A2 verbatim + the lock's real contract (kept blob always Hit, dropped
  blob always Miss, concurrently-put blob observed whole or cleanly
  absent). Failed 3/3 on this host before; 5/5 green after.

## Architectural decisions made

- The doctor's host-y signals are **data-driven, not invented**:
  license = scripted `xcodebuild -checkFirstLaunchStatus`, first-launch
  = installed `Platforms/*.platform` layer, xcode = the
  `<dd>/usr/bin/xcodebuild` marker, peregrine = scripted `pgr --version`
  (absent → warn, `auto` falls back to ld64), disk space = caller
  supplied `free_bytes: Option<u64>` (None → warn; a real statvfs source
  is HM-30 CLI work), reflink = `VolumeCache` (HM-05 seam, injectable so
  the golden is host-independent).
- The SDK fingerprint hashes **the model, not the install**:
  `ignored_keys` are excluded from the canonical bytes by construction,
  so a new Apple top-level key never moves the digest; deep mode
  composes shallow + tree so both depths ignore mtimes/paths (A2).
- The IR `Project` takes the plan's name at the crate root; the
  manifest's `[project]` section is `ProjectSection` (B.2 names the IR,
  and no consumer imported the section type).
- Validation is **opt-in** via `Workspace::validate`; importers still
  produce targets directly, so the v0.1 pipeline path is untouched.
  Provenance stays unpopulated by importers (HM-18 FENCE: no importer
  work) — HM-35+ owns spans.
- SwiftPM executable → `Application` mapping **kept** from v1; now that
  `CommandLineTool` exists, HM-23 should revisit (the bundle stage owns
  the `.app` wrapper decision).

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace
--all-targets --all-features -- -D warnings -W clippy::pedantic` 0
errors; allow/expect grep over crates/ xtask/ tests/ benches/ examples/
= 0; `cargo test --workspace --all-features` 93 targets ok, 0 failed;
`cargo test --workspace --benches` 20 targets ok;
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129; bench numbers above; both examples
run. **G4 `cargo deny` NOT run** (cargo-deny not installed in this
sandbox; the only dependency delta is `serde_json` moving from
hbr-model's dev-deps to regular deps — already workspace-approved and
used in production by hbr-toolchain). Build env: rustup/rustc 1.99.1
freshly installed this session; export `PATH="$HOME/.cargo/bin:$PATH"
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`. Gotchas: (1) the stat
cache racy window (1 s) is settled at record time — sleep BEFORE the
first hash of a file (the HM-17 A2 deep test does exactly that); (2)
`cargo install --git https://github.com/elcoosp/ship` needs
`$HOME/.cargo/bin` on PATH; (3) registry entries must stay globally
ascending — insert new codes at the right position, not at the top;
(4) clippy pedantic `doc_markdown` fires on Apple-ish CamelCase in doc
comments — backtick them (`SDKSettings`, `SwiftPM`, field names); (5)
`Product` is `#[non_exhaustive]` — new matches outside hbr-model need a
wildcard arm, inside hbr-model they must be exhaustive.

## Explicitly left undone (next milestones)

- **HM-19 (hbr-model II: BuildSettings stack and expansion, size L) is
  next and eligible** (HM-18 done in code). Read
  `milestones/HM-19.md` first, then `crates/hbr-model/src/settings.rs`
  (the existing `SettingsStack` + `$(VAR)`/`$(VAR:identifier)` expansion
  from v1 HM-07 A2) and `crates/hbr-model/src/manifest.rs` — HM-19's
  pins must be checked against what already exists there before writing
  the red tests (the settings stack may be partially done; expect
  needs-refactor rather than missing).
- HM-20 (hobereau.toml + layered config) depends on HM-19; HM-21
  (swiftpm parser) depends on HM-18 (now done) + HM-16 + HM-10 —
  eligible in parallel but touches a different crate.
- The pbxproj/swiftpm importers still construct
  `provenance: None`, empty `headers`/`phases` (HM-18 FENCE); HM-23
  (lowering) and HM-35+ own populating them and migrating SwiftPM
  executables off the `Application` mapping.
- HM-07..HM-10 front matter still says `todo` (code done) — stale-plan
  drift, reported in the PR body, untouched per C.8.
- HM-24's hbr-compile still carries the v1 depfile normalizer
  (`crates/hbr-compile/src/depfile.rs`) — needs-refactor for HM-24.
- CLI `--paranoid` flag, SDK/toolchain root wiring and a real disk-space
  source land with HM-30 (`DoctorContext` already models the inputs).
- Binary-plist SDKSettings fail closed (HBR-0309) — grow a `bplist00`
  branch only if a corpus SDK needs it.
- `cargo deny` not run this session (see above).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-19.md` fully, then
   `crates/hbr-model/src/settings.rs` + `manifest.rs` and the settings
   pins in `crates/hbr-model/tests/settings.rs` — inventory what the v1
   settings stack already does vs HM-19's pins (expect: some pins are
   already green; quote each pin verbatim and mark done/partial/missing
   before writing code).
2. First micro-step (TDD red): create
   `crates/hbr-model/tests/hm19_pins.rs` quoting HM-19's pins; the
   not-yet-implemented ones must fail before any change lands. HM-19's
   "build settings stack" likely composes `SettingsStack` with the new
   IR `Target.settings`/`Project.settings` layers (HM-18 fields) — the
   composition seam is the milestone's real new work.
3. Registry: next hbr-model codes continue at HBR-0413+ (the block
   table now reserves 0409-0419 for the model); run
   `cargo xtask codegen` after any append; keep entries globally
   ascending in `crates/hbr-diag/registry.toml`.
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep,
   `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`,
   `cargo xtask docs-check`, run every touched example once. Leave the
   tree dirty; refresh `ship.toml` (one [[commit]] per dirty file,
   `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
   this file. Zip = full tracked tree + explicit untracked enumeration
   (never `git ls-files --others --exclude-standard` alone).
