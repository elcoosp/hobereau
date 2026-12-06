# hobereau — Architecture & Plan of Record

Status: pre-1.0, v0.1 target. This document is the **single plan of record**.
Rules for agents working this repo:

- Read this document fully before touching code. Milestones are picked ONLY
  from §12 (HM-01…HM-20), in ID order, per the session template's eligibility
  rules. Never invent milestones, crates, features, or commands.
- Do not edit this document unless the milestone's deliverable IS this
  document. Report plan↔code drift in the PR body instead.
- Diagnostic codes (§8) and JSON schemas (§9) are append-only contracts.
- "MUST", "NEVER", "MAY" are normative. Anything marked **FENCE** is
  out-of-scope for the current phase; implementing it early is a defect.
- Session vocabulary: the template's "M1"/"M2" are session slots. Plan
  milestones are `HM-xx`. Session M1 = lowest-ID HM with verdict
  `missing|partial`; session M2 = next eligible HM.

## 1. Vision

hobereau is a Rust-native build orchestrator for Apple platforms: it replaces
`xcodebuild`/XCBuild with a hermetic, content-addressed action graph, drives
Apple's open-source compilers (`swiftc`, `clang`) directly, and links through
**peregrine** (github.com/elcoosp/peregrine) — a deterministic, verifier-first
Mach-O linker — with Apple `ld64` as an explicit, journaled fallback.

The month-1 product (HM-01…HM-12): `hobereau build` compiles a real SwiftPM
macOS app on macOS without invoking xcodebuild, links it with peregrine,
proves byte-identical reproducibility across two different checkout paths,
and does zero work on a no-change rebuild. The entire test suite runs on
Linux without Xcode (§10).

### Non-goals (phase 1 — FENCE)

- No IDE, no LSP, no debugger integration.
- No simulator/device commands (`run`, `hot`, `sim`) — phase 2.
- No CMS/distribution signing, notarization, App Store upload — phase 2.
- No iOS/iPadOS/watchOS/tvOS/visionOS targets — macOS arm64 only in phase 1.
- No x86_64. No storyboard/xib/asset-catalog compilation (delegate or reject
  with a typed diagnostic; never silently skip).
- No Swift compiler reimplementation. swiftc/clang are hermetic backends.
- No telemetry. No network I/O except explicit SwiftPM package fetch (HM-08).
- No PBXShellScriptBuildPhase execution: script phases fail closed with
  HBR-04xx until a trust model exists (phase 2).

## 2. Relationship to peregrine (parallel-workstream firewall)

A separate agent is actively developing peregrine. To keep the two
workstreams from colliding:

- hobereau MUST NOT depend on any `pgr-*` crate (no git dep, no path dep,
  no vendored code) during phase 1. peregrine is `publish = false` and its
  internals are in flux.
- The ONLY integration contract in phase 1 is the `pgr` **CLI subprocess**,
  which exposes an ld64-shaped driver: unsupported flags refuse with a fix,
  never silently drop. hobereau builds ld64-style argv and hands it to `pgr`.
- The `pgrd` daemon wire protocol is versioned by `PROTO_VERSION` in
  peregrine's `crates/pgr-daemon/src/protocol.rs`. Speaking that protocol is
  **FENCE** until HM-16, which must pin a peregrine release tag first.
- Mach-O inspection inside hobereau uses the `object` crate, not pgr-format.
- If `pgr` lacks a flag hobereau needs: record the gap as a diagnostic +
  PR-body drift note ("upstream peregrine gap: …"), keep the ld64 backend
  green, and move on. NEVER patch peregrine from a hobereau session.
- CI may build `pgr` from a pinned peregrine tag in an OPTIONAL,
  non-blocking job (§11, job `corpus`). Core gates never require peregrine.

## 3. Workspace layout

Monorepo, one Cargo workspace. Crates are created by the milestone that
first implements them (§12). **NEVER create empty placeholder crates,
stub modules, or `todo!()` scaffolding for future milestones.**

| Crate                  | Created by | Role                                                                                                   |
| ---------------------- | ---------- | ------------------------------------------------------------------------------------------------------ |
| `crates/hbr-diag`      | HM-01      | Stable HBR-xxxx codes, typed diagnostics, human+JSON rendering, append-only registry                   |
| `crates/hbr-fs`        | HM-02      | PathToken (repo-relative tokens), stat-hash cache, atomic writes, reflink copy, sorted walks           |
| `crates/hbr-cas`       | HM-03      | Content-addressed store: BLAKE3 keys, domain-separated ActionKey, blob store, clone-out, GC            |
| `crates/hbr-graph`     | HM-04      | Action trait, DAG scheduler (tokio), cache short-circuit, cancellation, NDJSON journal, plan dump      |
| `crates/hbr-fixtures`  | HM-05      | Deterministic Mach-O/plist/pbxproj fixture builders; `ToolDriver` trait + `FakeDriver`; golden harness |
| `crates/hbr-toolchain` | HM-06      | Xcode/CLT probe, toolchain+SDK fingerprint, env whitelist, `RealDriver`, doctor report                 |
| `crates/hbr-model`     | HM-07      | Canonical IR: Target, Product, Platform, Config, BuildSettings stack; `hobereau.toml` manifest         |
| `crates/hbr-pbxproj`   | HM-07      | OpenStep plist parser → hbr-model importer                                                             |
| `crates/hbr-swiftpm`   | HM-08      | Package.swift declarative parser + dump-package fallback, Package.resolved, lowering to model          |
| `crates/hbr-compile`   | HM-09      | swiftc/clang action factories, .d normalization, output-file-map, explicit module scan graph           |
| `crates/hbr-link`      | HM-10      | `Linker` trait; `Ld64Linker`; `PeregrineLinker` (pgr subprocess); double-link verify                   |
| `crates/hbr-bundle`    | HM-11      | Deterministic .app assembly, Info.plist synthesis, bundle state digest                                 |
| `crates/hbr-cli`       | HM-12      | The `hobereau` binary: doctor/plan/build/link/verify/clean                                             |
| `crates/hbr-sign`      | HM-13      | (phase 2) ad-hoc CS blob re-sign, then CMS                                                             |

Binary name: `hobereau`. Crate prefix: `hbr-`. All crates `publish = false`
until launch; consumed via workspace path deps.

### Dependency DAG (strict; adding an edge not listed here requires a docs milestone)

```
hbr-diag      ← (everything)
hbr-fs        ← diag
hbr-cas       ← diag, fs
hbr-graph     ← diag, fs, cas
hbr-fixtures  ← diag                      (defines ToolDriver; NO dep on toolchain)
hbr-toolchain ← diag, fs, fixtures        (RealDriver impls fixtures::ToolDriver)
hbr-model     ← diag
hbr-pbxproj   ← diag, model
hbr-swiftpm   ← diag, model, toolchain
hbr-compile   ← diag, fs, cas, graph, model, toolchain
hbr-link      ← diag, fs, cas, graph, toolchain
hbr-bundle    ← diag, fs, cas, model
hbr-cli       ← all of the above
```

Third-party deps (approved list; additions need justification in PR body):
`serde`, `serde_json`, `thiserror`, `blake3`, `sha2` (only where Apple formats
require SHA), `tokio` (rt-multi-thread, process, fs, macros), `clap` (derive),
`tracing`, `tracing-subscriber` (env-filter, json), `object` (read-only Mach-O),
`plist`, `criterion` (benches), `walkdir`. No `anyhow` in libraries; the CLI
uses `hbr_diag::Report`. No async-trait; use sync traits + tokio::task.

## 4. Toolchain, lints, license

- `rust-toolchain.toml`: channel `1.99.1`, components rustfmt/clippy, profile minimal.
- Workspace `rust-version = "1.90"`, edition 2024.
- `[workspace.lints.rust] unsafe_code = "forbid"` — workspace-wide, zero
  exceptions. Consequence: APFS `clonefile(2)` is reached via subprocess
  `/bin/cp -c` (macOS cp forces clonefile), probed once, with `std::fs::copy`
  fallback. NEVER add libc FFI for this.
- `[workspace.lints.clippy] pedantic = "deny"` (via `-W pedantic -D warnings`
  in CI). Zero `#[allow]/#![allow]/#[expect]/cfg_attr(allow)` outside
  `[lints.clippy]` with a rationale comment. Dependency-internal unsafe
  (e.g. blake3 SIMD) is out of scope of our lint.
- License: MIT OR Apache-2.0 (dual). Fully OSI open source — this is a
  deliberate differentiator; do not add FSL/source-available terms.
- `.gitignore` (initial commit) MUST contain: `/target`, `ship.toml`,
  `.github/pr-body.md`, `.hobereau/`, `*.zip`.

## 5. Core contracts

### 5.1 PathToken & hermetic inputs (hbr-fs)

- `PathToken` is a repo-relative, `/`-separated, normalized path rendered as
  `@repo/<rel>` (or `@cas/<hash>` for CAS-materialized inputs). It MUST NOT
  contain absolute paths, `..`, or the worktree root.
- `StatCache`: key = PathToken; skip re-hash iff (mtime, size, inode)
  unchanged; otherwise BLAKE3 re-hash. mtime is a cache heuristic ONLY —
  it NEVER enters an ActionKey.
- All directory iteration is sorted (`walkdir` + sort_by) before use.

### 5.2 ActionKey & CAS (hbr-cas)

- Key format: `hbr:v1:<domain>:<blake3-hex>`, domain ∈
  `scan | module | swiftc | clang | link | bundle | resource | sign`.
- Key preimage (canonical JSON, sorted keys): domain, toolchain fingerprint,
  SDK fingerprint, normalized argv (absolute paths rewritten to tokens via
  prefix maps), sorted `(PathToken, digest)` inputs, key-affecting settings.
- MUST NOT include: absolute paths, mtimes, env outside the whitelist,
  hostname, username, wall-clock, random values, hash-map iteration order.
- Store layout: `<cache>/cas/v1/<hash[0..2]>/<hash>` blobs + `<hash>.meta`
  (producer domain, cost_ms, created_at — metadata is observational, never
  keyed). Materialization prefers reflink (`cp -c`), falls back to copy.
- `--verify-cas`: re-execute a sampled fraction of cache-hit actions and
  compare output digests; mismatch = hard error + quarantine the blob.

### 5.3 Action graph (hbr-graph)

```rust
pub trait Action: Send + Sync {
    fn id(&self) -> ActionId;              // stable, human-readable (e.g. "swiftc:App/Foo.swift")
    fn key(&self) -> ActionKey;
    fn deps(&self) -> &[ActionId];
    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic>;
}
```

- Scheduler: topological waves, tokio, bounded concurrency (`--jobs`,
  default num_cpus). A cache hit MUST short-circuit before `run()` is called.
- Failure: cancel downstream actions, kill child process groups, journal the
  diagnostic; independent branches may finish. Exit code 1.
- `plan --dry-run` emits the full DAG as deterministic sorted JSON.
- Journal: one NDJSON file per build at `<cache>/journals/<build-id>.ndjson`
  (§9 schema). The journal is the evidence source for gates and benches.

### 5.4 ToolDriver (hbr-fixtures) — the testability seam

```rust
pub trait ToolDriver: Send + Sync {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic>;
}
pub struct ToolRequest { pub argv: Vec<String>, pub env: BTreeMap<String,String>, pub cwd: PathBuf }
pub struct ToolResponse { pub exit: i32, pub stdout: Vec<u8>, pub stderr: Vec<u8> }
```

- `RealDriver` (hbr-toolchain) spawns processes with a scrubbed env (§6).
- `FakeDriver` (hbr-fixtures) matches argv patterns against a script and
  emits recorded stdout/stderr/created-files/exit. Unmatched argv = test
  failure with an argv diff. ALL tool invocations in ALL crates go through
  `ToolDriver`. No crate calls `std::process::Command` directly except
  RealDriver and the `cp -c` reflink helper in hbr-fs.

### 5.5 Linker (hbr-link)

```rust
pub trait Linker: Send + Sync {
    fn id(&self) -> LinkerId;                    // "ld64" | "peregrine"
    fn probe(&self, fx: &FixtureSet) -> Result<LinkerCaps, Diagnostic>;
    fn link(&self, req: &LinkRequest) -> Result<LinkOutput, Diagnostic>;
}
```

- `LinkRequest`: objects/archives (PathTokens+digests), dylib/tbd refs, SDK,
  platform+minos, output kind (`MH_EXECUTE | MH_DYLIB | MH_BUNDLE | -r`),
  typed `LinkFlags`. Unknown flags: refuse with a fix string (peregrine's
  convention), NEVER silently drop.
- `PeregrineLinker`: locate `pgr` via `[link].peregrine` config → `HBR_PGR`
  env → PATH. Probe = version read + fixture link + `object`-crate parse of
  the result. Invoked as a subprocess with ld64-shaped argv.
- `Ld64Linker`: `<DEVELOPER_DIR>/Toolchains/XcodeDefault.xctoolchain/usr/bin/ld`.
- Policy: `backend = "auto"` → peregrine if probe green, else ld64 with a
  journaled `fallback` event carrying the reason. `backend = "peregrine"` →
  fail closed on probe failure; NEVER fall back. Every link journals backend.
- `LinkOutput { path, digest, byte_identity: Option<bool>, dur_ms }`.
  `verify` mode links twice into distinct paths and compares digests.
- Debug info phase 1: DWARF stays in .o + linker debug map. dSYM generation
  and peregrine's stabs gap (D3) are owned by the peregrine workstream —
  FENCE here. Ad-hoc signatures: both linkers already emit them; hobereau
  does not re-sign in phase 1.

### 5.6 Canonical model (hbr-model)

- `Target { name, product: Product, platform, min_os, sources, deps, settings }`,
  `Product ∈ { Application, Framework, StaticLib, DynamicLib, Bundle, AppExtension, TestBundle }`.
- `BuildSettings`: ordered stack (project → target → config → CLI overrides)
  with `$(VAR)` / `$(VAR:identifier)` expansion subset; unknown modifiers →
  typed diagnostic. Unknown product types → diagnostic, never silent skip.
- Importers (pbxproj, swiftpm, hobereau.toml) lower INTO this model; the
  graph/compile/link/bundle crates consume ONLY the model. No importer
  types leak past hbr-model.

## 6. Hermeticity & reproducibility rules

1. Env whitelist for tool children: `PATH` (minimal, constructed),
   `DEVELOPER_DIR`, `SDKROOT`, `TMPDIR` (redirected under `<cache>/tmp`),
   `LANG=C`, `ZERO_AR_DATE=1`. Everything else is stripped.
2. Path rewriting flags on every compile: `-fdebug-prefix-map=<root>=@repo`
   (clang), `-file-prefix-map` / `-debug-prefix-map` (swift), `-MD -MF` deps
   post-normalized to PathTokens.
3. No wall-clock, no absolute paths, no user identity in any keyed artifact.
4. Reproducibility gate R0 (tested at HM-10 and HM-12): building the same
   fixture app from two different checkout roots yields identical final
   binary digest. This is the product's core claim; treat a regression as
   a stop-ship bug.
5. `hobereau verify` re-runs the build into a scratch root and diffs output
   digests; report JSON `{reproducible: bool, differing: [targets]}`.

## 7. Configuration, state, CLI

- Manifest `hobereau.toml` (phase-1 schema; additive changes only):
```toml
[project]
name = "HelloApp"
platforms = ["macos"]
min_os = "13.0"

[toolchain]
developer_dir = "/Applications/Xcode.app/Contents/Developer" # optional

[link]
backend = "auto"          # auto | peregrine | ld64
peregrine = ""            # optional path to pgr; HBR_PGR overrides

[cache]
dir = "~/.cache/hobereau" # HBR_CACHE_DIR overrides
verify = false

[build]
jobs = 0                  # 0 = num_cpus
```

- State: per-repo `.hobereau/` (gitignored; plans, incremental state);
  global `~/.cache/hobereau/{cas,journals,tmp,toolchain-meta}`.
- Env: `HBR_CACHE_DIR`, `HBR_DEVELOPER_DIR`, `HBR_PGR`, `HBR_LOG`,
  `HBR_UPDATE_GOLDENS=1` (golden refresh, explicit only).
- CLI (phase 1, exact surface — nothing else):
  `hobereau doctor | plan | build | link | verify | clean`
  Global flags: `--repo <path>`, `--json`, `--dry-run`, `--jobs <n>`,
  `--linker <auto|peregrine|ld64>`, `--verify-cas`.
- Exit codes: `0` ok, `1` failure, `2` usage error. `--json` on every
  command emits one final JSON object; diagnostics go to stderr.

## 8. Diagnostics & observability conventions

- Codes `HBR-0001`…`HBR-9999`, append-only registry in
  `crates/hbr-diag/registry.toml` (code → crate → message template →
  remediation). Ranges: 00xx diag/fs, 01xx cas, 02xx graph, 03xx toolchain,
  04xx model/pbxproj, 05xx swiftpm, 06xx compile, 07xx link, 08xx
  bundle/sign, 09xx cli. NEVER reuse or renumber a code.
- Every crate error is a `thiserror` enum implementing
  `fn diagnostic(&self) -> Diagnostic` (code + context + remediation).
- `tracing` span per action: fields `action_id, domain, key, cache=hit|miss,
  dur_ms`. Human logs to stderr; `--json` switches to the NDJSON schema.

## 9. Journal / JSON event schema (append-only)

```json
{
	"ts_ms": 0,
	"build_id": "",
	"event": "action_start|action_end|cache_hit|cache_miss|fallback|diagnostic",
	"action_id": "",
	"domain": "",
	"key": "",
	"dur_ms": 0,
	"backend": "",
	"reason": "",
	"code": ""
}
```
`ts_ms` is observational only and MUST NOT influence keys or outputs.

## 10. Testing tiers (the sandbox contract)

The development sandbox is Linux, ~2 cores, 4 GB RAM, NO macOS, NO Xcode,
NO peregrine binary. Therefore:

- **T1 — unit**: pure logic, no tools, no network. Runs everywhere.
- **T2 — fake-tool integration**: FakeDriver + hbr-fixtures corpus + golden
  JSON. Runs everywhere. This is where compile/link/bundle/CLI behavior is
  proven. Goldens update ONLY with `HBR_UPDATE_GOLDENS=1`.
- **T3 — real-toolchain corpus**: `#[cfg(feature = "corpus")]` +
  `#[ignore]` by default; macOS CI job only; pins public repos by SHA
  (apple/sample-food-truck first). NEVER required for session gates.

Every milestone ships T1+T2 tests that encode its acceptance lines verbatim
(quote the line in a comment above the test). Benches: criterion,
`sample_size(10)`; gates run `cargo test --benches` (compile + quick run).

## 11. CI gates

- G0 `cargo fmt --all --check`
- G1 `cargo clippy --workspace --all-targets --all-features -- -D warnings -W pedantic`
  - the allow/expect grep gate from the session template returns empty.
- G2 `cargo test --workspace --all-features` (T1+T2; corpus ignored)
- G3 `cargo test --workspace --benches`
- G4 `cargo deny check licenses bans` (approved licenses: MIT, Apache-2.0,
  BSD-2/3, ISC, Unicode-3.0, Zlib; additions need PR-body justification)
- G5 reproducibility: the R0 fixture test (part of G2, named `r0_*`)
- G6 `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
- Optional non-blocking job `corpus` (macOS): builds pinned `pgr` from a
  peregrine release tag, runs T3. Never a merge gate in phase 1.

## 12. Milestone plan — phase 1 (HM-01…HM-12)

Selection: lowest ID first; `missing` preferred over `partial`; dependencies
must exist in code. Each milestone = trait/impl + wire-up + public API +
tests + rustdocs + a runnable `examples/` demo. Acceptance lines below are
the TDD pins — quote them in tests.

### HM-01 — diag + workspace root (deps: none)

Create workspace Cargo.toml (§4 lints), rust-toolchain.toml, .gitignore,
CI workflow (G0–G3, G6), `hbr-diag` with registry, Diagnostic, Report,
human+JSON renderers.
Acceptance:

- A1: "Diagnostic codes are HBR-4-digit, registered in an append-only registry; codes are never reused or renumbered."
- A2: "Every diagnostic renders to both human text and a golden-stable JSON object containing code, message, remediation."
  Example: `examples/diag_render.rs`. FENCE: no other crates.

### HM-02 — hbr-fs (deps: HM-01)

PathToken, StatCache, atomic write (temp+rename), reflink probe (`cp -c`)
with copy fallback, sorted walk.
Acceptance:

- A1: "A PathToken never contains an absolute path or '..'; the same file at two different worktree roots yields identical tokens."
- A2: "StatCache skips re-hash iff (mtime,size,inode) unchanged and re-hashes otherwise."
- A3: "Reflink uses `cp -c` when the probe succeeds and std::fs::copy otherwise; both paths are tested with a faked probe."
  Example: `examples/fs_tokens.rs`.

### HM-03 — hbr-cas (deps: HM-02)

ActionKey (§5.2), blob store, put/get/contains, clone-out, mark-sweep GC.
Acceptance:

- A1: "ActionKey format is hbr:v1:<domain>:<blake3-hex> and excludes absolute paths, mtimes, and non-whitelisted env."
- A2: "Identical inputs from two different roots produce equal keys; a one-byte input change changes the key."
- A3: "GC keeps reachable blobs and removes unreachable ones; get on a missing key returns Miss, never panics."
  Example: `examples/cas_roundtrip.rs`.

### HM-04 — hbr-graph (deps: HM-03)

Action trait (§5.3), DAG scheduler, cache short-circuit, cancellation,
NDJSON journal, deterministic plan dump.
Acceptance:

- A1: "A cached action's run() is never called (invocation-counter test)."
- A2: "A diamond DAG executes each action exactly once, deps before dependents; a failed action cancels downstream and emits an HBR-coded diagnostic."
- A3: "plan --dry-run emits deterministic sorted JSON, stable across runs."
  Example: `examples/graph_diamond.rs`.

### HM-05 — hbr-fixtures + FakeDriver (deps: HM-01)

Deterministic fixture builders (tiny Mach-O objects/archives, plists,
pbxproj docs), ToolDriver trait (§5.4), FakeDriver, golden harness.
Acceptance:

- A1: "Two runs of any fixture builder produce byte-identical output."
- A2: "FakeDriver drives a scripted multi-tool compile with zero real tool invocations; unmatched argv fails the test with an argv diff."
- A3: "Goldens update only when HBR_UPDATE_GOLDENS=1."
  Example: `examples/fake_compile.rs`. FENCE: no real-tool probing here.

### HM-06 — hbr-toolchain (deps: HM-02, HM-05)

Probe via DEVELOPER_DIR/xcode-select, toolchain+SDK fingerprints, env
whitelist scrubber, RealDriver, DoctorReport.
Acceptance:

- A1: "When DEVELOPER_DIR is set, the probe reads it directly and never spawns xcrun (FakeDriver asserts zero xcrun calls)."
- A2: "The toolchain fingerprint is stable across probes of an identical fake layout and changes when any tool binary digest changes."
- A3: "doctor emits per-check ok|warn|fail with HBR codes and remediation; a missing SDK yields fail, not panic."
  Example: `examples/doctor_fake.rs`.

### HM-07 — hbr-model + hbr-pbxproj (deps: HM-01)

Canonical IR (§5.6), hobereau.toml loader, OpenStep parser, settings stack.
Acceptance:

- A1: "The OpenStep parser handles comments, nested dicts/arrays, quoted strings and data blobs, matching golden AST JSON for the fixture corpus."
- A2: "Settings expansion supports $(VAR) and $(VAR:identifier); an unsupported modifier produces a typed HBR diagnostic, never a panic."
- A3: "Unknown product types produce a diagnostic, never a silent skip."
  Example: `examples/pbxproj_dump.rs`. FENCE: no xcconfig include chains,
  no CocoaPods/Tuist/XcodeGen (phase 2).

### HM-08 — hbr-swiftpm (deps: HM-06, HM-07)

Declarative Package.swift subset parser; `swift package dump-package`
fallback via ToolDriver (CAS-cached by manifest digest); Package.resolved.
Acceptance:

- A1: "Declarative manifests parse with zero subprocess calls; imperative manifests fall back to dump-package through ToolDriver."
- A2: "Package.resolved pins are honored; an unpinned remote dependency fails closed with an HBR diagnostic in phase 1."
- A3: "The SwiftPM target graph lowers into hbr-model including testTarget and resource bundles."
  Example: `examples/spm_lower.rs`.

### HM-09 — hbr-compile (deps: HM-04, HM-06, HM-07)

swiftc/clang action factories, output-file-map, .d normalization,
explicit-module scan graph (`swift-frontend -frontend -scan-dependencies`
JSON → topological waves → `-explicit-swift-module-map-file`,
`-Xcc -fmodule-file=`).
Acceptance:

- A1: "A header edit invalidates exactly the dependent translation units' keys and no others (fake-tool test)."
- A2: "The module scan graph is topologically scheduled; a dependency cycle yields an HBR diagnostic."
- A3: "Compile keys include toolchain fingerprint, normalized argv, and sorted input digests; a body-only edit changes only that file's compile key."
  Example: `examples/compile_fake_app.rs`. FENCE: Swift ABI-boundary pruning,
  .swiftdeps tier-2 keying, per-file cross-module pruning (phase 2).

### HM-10 — hbr-link (deps: HM-04, HM-06, HM-05)

Linker trait + Ld64Linker + PeregrineLinker per §5.5, double-link verify.
Acceptance:

- A1: "Explicit backend=peregrine never falls back to ld64; probe failure fails closed with remediation."
- A2: "backend=auto journals the chosen backend and, on fallback, an explicit reason event."
- A3: "verify mode double-links and compares digests; mismatch is an HBR error, equality sets byte_identity=true."
- A4: "Unknown linker flags are refused with a fix string, never silently dropped."
  Example: `examples/link_double.rs` (FakeDriver pgr; real pgr only in corpus job).

### HM-11 — hbr-bundle (deps: HM-03, HM-07)

Deterministic .app assembly, Info.plist synthesis/merge, bundle digest.
Acceptance:

- A1: "Identical inputs produce an identical bundle-tree digest (sorted walk, canonical plist serialization)."
- A2: "Missing required Info.plist keys produce one diagnostic listing all of them."
- A3: "A resource-only edit re-assembles the bundle without re-linking (fake-tool invocation log proves it)."
  Example: `examples/bundle_hello.rs`. FENCE: codesign re-seal, entitlements,
  xcassets/actool, localization.

### HM-12 — hbr-cli v0.1, end-to-end (deps: HM-08…HM-11)

Wire doctor/plan/build/link/verify/clean; examples/hello-macos demo app.
Acceptance:

- A1: "hobereau build completes the fixture hello app on Linux via FakeDriver with zero real tool invocations."
- A2: "A no-change rebuild performs zero tool invocations (journal proves it)."
- A3: "hobereau verify proves cross-root byte identity of the final binary (R0)."
- A4: "Exit codes are 0/1/2 and every command supports --json with one final JSON object."
  Example: `examples/hello-macos/` + README quickstart. On macOS (T3, ignored
  by default) the same example builds with the real toolchain and pgr.

## 13. Phase 2 outline (HM-13…HM-20) — ordered, not yet session-eligible

Phase-2 milestones become eligible only after HM-12 is green. Each carries
its acceptance pin now so ordering is never ambiguous; full specs land via
a docs milestone before implementation.

- HM-13 hbr-sign: ad-hoc CS_SuperBlob re-seal after bundle mutation. Pin: "a mutated bundle re-seals to a blob that `codesign --verify --strict` accepts (T3) and matches golden blob structure (T2)."
- HM-14 CMS signing + provisioning matching (RustCrypto cms/der/x509; Linux-capable). Pin: "signature verifies against the embedded cert chain without Keychain access."
- HM-15 `hobereau run`: simctl orchestration + log capture. Pin: "run installs and launches the built app in a booted simulator and streams its os_log (T3); fake simctl drives T2."
- HM-16 hot loop: file watch + single-file recompile + pgrd resident client. Pin: "the daemon client refuses to speak when PROTO_VERSION mismatches the pinned peregrine tag." Prereq: pin peregrine release; cross-repo contract doc.
- HM-17 remote CAS L2 (S3/R2). Pin: "a fetched blob is content-verified before use; a hash mismatch quarantines and falls back to local execution."
- HM-18 notarization + App Store Connect client. Pin: "uploads are dry-run by default and require --allow-writes."
- HM-19 Linux cross-ship with user-supplied SDK root. Pin: "a device binary built on Linux passes the same R0 identity check as a macOS build."
- HM-20 corpus bench ledger: pinned six-app matrix + claims ledger. Pin: "every published number has a runnable script and a recorded row."

## 14. Prior art & credits

Ideas and public benchmarks only — no code copying (xcloom is FSL-licensed;
its license forbids derivative commercial use): xcloom (direct engine,
explicit modules, fallback-with-reason UX, claims ledger), Apple Swift
Build (open-sourced XCBuild), xtool + libimobiledevice (cross-platform
signing/device prior art), apple-platform-rs (Rust signing precedent),
peregrine (determinism + verifier-first culture).

## 15. Doc governance

- This file changes only via a milestone whose deliverable is documentation.
- Registry (§8), journal schema (§9), manifest schema (§7), CLI surface (§7)
  are append-only within a major version.
- Drift between this plan and code is reported in the PR body, never
  silently reconciled by editing this file.
