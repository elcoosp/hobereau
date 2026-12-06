# hobereau — Architecture v2

Status: **plan of record**, adopted by HM-03. This document is the normative
Architecture v2: it is the text of `ROADMAP.md` **Part A** (sections A.1-A.13),
restored to `docs/ARCHITECTURE.md` so the code comments, CI and the registry
have a stable section to cite. The superseded v1 document is preserved
verbatim at [`docs/archive/ARCHITECTURE-v1.md`](archive/ARCHITECTURE-v1.md);
decisions D1-D14 have one-paragraph ADRs under [`docs/adr/`](adr/).

Plan and milestones live in [`ROADMAP.md`](../ROADMAP.md) and
[`milestones/`](../milestones/). When this document and the code disagree,
report drift in the PR body — never silently reconcile (ROADMAP C.8).

---

## A.1 Product thesis and positioning

**One sentence.** hobereau is a hermetic, content-addressed, Rust-native build
orchestrator for Apple platforms: it plans and runs the real Apple compilers,
links with peregrine (or ld64), assembles, signs, archives, tests and ships,
and can *prove* its builds are byte-reproducible.

**The landscape changed during 2025-2026, and the plan must reflect it:**

- Apple open-sourced **Swift Build** (the Xcode build engine) in February 2025
  and has been adopting it as SwiftPM's single cross-platform engine; reporting
  from September 2026 says it became the default engine with Swift 6.4. The
  open build engine is now the incumbent; hobereau must not compete on "a
  build engine exists".
- **Xcode 26 compilation caching** is built on LLVM's content-addressable
  store with a plugin/remote-service interface; third parties (Tuist, Bitrise,
  Depot) already provide cache backends, and SE-0547 proposes SwiftPM support.
- **SourceKit-LSP** talks to third-party build systems through the Build
  Server Protocol; a native BSP server is a real DX opening.
- **peregrine** (the sibling linker) is already v0.22 with a verifier, resident
  daemon, incremental relinks and a rich CLI. It is far ahead of what v1 of
  this plan assumed.

**Therefore hobereau's differentiation is not speed-of-planning alone. It is:**

1. **Provable hermeticity and determinism** (R0 and `verify`): same inputs,
   any checkout path, any host, same bytes.
2. **Cross-host reach**: Linux CI and Linux-only shipping paths using a
   user-supplied SDK; remote execution on macOS workers for the closed Apple
   tools.
3. **Whole-pipeline caching**: one action graph from sources through linking,
   resources, signing and archive, with local and remote tiers, early cutoff
   and exact explanations of every miss (`why`).
4. **Developer experience**: a daemon with a no-op fast path, TUI, BSP/editors,
   `xcodebuild` shim, import report, MCP interface for coding agents.
5. **Interop, not replacement**: import `.xcodeproj`/SwiftPM, export
   `.xcodeproj`, serve Xcode's own compile cache (`casproxy`), and continuously
   test against `xcodebuild`/Swift Build as oracles.

**Non-goals for 1.0:** no IDE, no own language server, no Swift compiler
reimplementation, no telemetry (no network I/O except explicitly requested
fetch/upload/notarize/remote-cache), no storyboard/asset *editors*, no App
Store metadata management, no bitcode, no DriverKit/kext product types
(rejected with typed diagnostics).

## A.2 Audit of the repository at adoption time

The v2 adoption audit (ROADMAP A.2, snapshot 2026-12-06 at `babfcb4`) found
F1-F16; each is fixed by the milestone named in the `Fixed by` column of
[ROADMAP.md](../ROADMAP.md#part-a--architecture-v2). Two findings were already
stale at adoption and are recorded here to keep the audit honest:

- F2 (hbr-fs bench fixture missing `src/lib`) was fixed by `99268d1`
  ("fix(fs): create src/lib dir in the bench fixture") before the ROADMAP
  merged; HM-03 additionally pins the fixture builder with a test.
- F13's "README and CI spell the clippy flags differently" half was already
  converged; both spell `-W clippy::pedantic`.

Strengths worth keeping (do not "improve" these away): append-only registry
and stable codes; golden-stable JSON; sorted-everything determinism;
injectable seams for tests (probe/runner closures); quoting acceptance lines
in tests; pedantic lints with a no-suppression rule; benches in the gate;
small atomic commits.

## A.3 Principles

- **P1 Hermetic by construction.** Types make non-hermetic inputs
  unrepresentable (no absolute-path argv, no timestamp in keys). Hermeticity
  is enforced at four levels: L0 env scrub, L1 post-hoc input audit
  (depfiles/scan), L2 sandbox (opt-in, mandatory for scripts/plugins), L3
  remote execution.
- **P2 Never silently skip.** Unsupported input is a typed diagnostic naming
  the HBR code, the workaround and the milestone that fixes it. Unknown flags
  are refused with a fix, never dropped.
- **P3 Every fast path is gated by an equivalence test.** Cached, incremental,
  resident, remote and native-engine outputs must be byte-identical to the
  slow path in `verify` mode.
- **P4 Disk is the source of truth.** Daemons, watchers and in-memory graphs
  are caches; every doubt re-validates.
- **P5 One model, many importers.** Importers lower into `hbr-model`; nothing
  downstream sees importer types.
- **P6 Oracles over opinions.** Behavior parity with Xcode is measured against
  recorded `xcodebuild`/Swift Build outputs with ratchets that can only
  improve.
- **P7 Observability is an API.** One event model feeds journal, `--json`,
  TUI, BSP, CI annotations, traces and the MCP server.
- **P8 Safe Rust first-party.** `unsafe_code = forbid` stays for first-party
  code; vetted leaf dependencies may contain unsafe and are audited
  (cargo-vet).
- **P9 Honest claims.** Performance claims require a ledger row produced by a
  script on pinned hardware.
- **P10 Agent-first ergonomics.** Stable machine interfaces, stable error
  codes, small milestones with quotable acceptance lines.

## A.4 Decisions that change v1

| ID | Decision | Replaces / fixes |
|---|---|---|
| D1 | `ToolDriver`, `RealDriver`, process-group control and `EnvPolicy` live in new production crate `hbr-exec`; `hbr-fixtures` (FakeDriver, builders) is dev-dependency only | F11; v1 DAG |
| D2 | `ActionKey` preimage is a tagged binary TLV with typed `ArgToken`s; JSON exists only as the `explain` rendering | F14; v1 5.2 |
| D3 | Two-level keys (declared pre-key to discovered-input manifest), constructive-trace keys with early cutoff, dynamic graph expansion, resource-aware critical-path scheduling | F12; v1 5.3 |
| D4 | `Digest` newtype; `StatCache` is racy-safe, concurrent and persistent | F3, F4 |
| D5 | First-party unsafe stays forbidden; reflink via `reflink-copy`, sockets via `rustix`, compression via `zstd`, file watching via `notify` are allowed as audited leaf dependencies | F6; v1 4 never-FFI rule |
| D6 | Diagnostics registry is data-driven with blocks; constants generated; severities, spans, SARIF/LSP renderers | F9, F10 |
| D7 | `hbr-events` is the single observability seam; the journal is its NDJSON sink | v1 9 |
| D8 | Platform model is first-class (iOS/tvOS/watchOS/visionOS/Catalyst, simulator/device); macOS-only fence lifts at v0.4 | F16 |
| D9 | Resident daemon + watcher + persisted state for the no-op and inner-loop paths | new |
| D10 | Remote via REAPI (cache first, execution second) with BLAKE3/SHA-256 negotiation; `casproxy` serves Xcode's own compile cache | v1 HM-17 |
| D11 | Trust model: scripts/plugins/macros are deny by default, then sandboxed-declared, then trusted-by-digest | resolves v1 script fence |
| D12 | Differential oracles (settings, argv) with ratchets; equivalence gates for every fast path | new |
| D13 | peregrine firewall v2: consume the CLI features listed in A.9; pgrd client by independent codec pinned to a release tag; never patch peregrine | F15 |
| D14 | Agent-first interfaces: MCP server, schema-versioned JSON everywhere, stable HBR codes as handles | new |

## A.5 Workspace and crates

Crates are created by the milestone that first needs them. Never create empty
placeholders. All `publish = false` until API freeze.

| Crate | Role | Diag block | First milestone |
|---|---|---|---|
| `hbr-diag` | diagnostics, registry | HBR-00xx | HM-01 |
| `hbr-fs` | paths, digests, stat cache, io | HBR-00xx | HM-02 |
| `hbr-cas` | content-addressed store, ActionKey | HBR-01xx | HM-09 |
| `hbr-graph` | action graph, scheduler, state | HBR-02xx | HM-12 |
| `hbr-toolchain` | Xcode/SDK probe, doctor | HBR-03xx | HM-16 |
| `hbr-model` | canonical IR, settings, config | HBR-04xx | HM-18 |
| `hbr-pbxproj` | pbxproj/workspace/scheme importer | HBR-04xx+30xx | HM-35 |
| `hbr-swiftpm` | SwiftPM importer/resolver | HBR-05xx | HM-21 |
| `hbr-compile` | compile action factories | HBR-06xx+31xx | HM-24 |
| `hbr-link` | linkers, archives, lipo, dsym | HBR-07xx | HM-26 |
| `hbr-bundle` | bundle assembly | HBR-08xx | HM-29 |
| `hbr-cli` | the hobereau binary | HBR-09xx | HM-30 |
| `hbr-exec` | ToolDriver, RealDriver, process control | HBR-10xx | HM-07 |
| `hbr-events` | event model, journal, trace export | HBR-11xx | HM-11 |
| `hbr-xcconfig` | xcconfig parser | HBR-12xx | HM-34 |
| `hbr-resources` | resource compilers | HBR-13xx | HM-72 |
| `hbr-sign` | code signing | HBR-14xx | HM-78 |
| `hbr-dist` | archive, export, notarize, upload, validate | HBR-15xx | HM-81 |
| `hbr-device` | simulator/device orchestration | HBR-16xx | HM-88 |
| `hbr-test` | test runners, coverage, results | HBR-17xx | HM-91 |
| `hbr-daemon` | daemon, watcher | HBR-18xx | HM-56 |
| `hbr-remote` | REAPI client, remote exec | HBR-19xx | HM-97 |
| `hbr-casproxy` | LLVM CAS proxy, cache server | HBR-20xx | HM-62 |
| `hbr-bsp` | Build Server Protocol | HBR-21xx | HM-106 |
| `hbr-plugin` | plugin host and SDK | HBR-22xx | HM-112 |
| `hbr-tui` | TUI and diagnostics UX | HBR-23xx | HM-104 |
| `hbr-mcp` | MCP server | HBR-24xx | HM-108 |
| `hbr-xcodegen` | xcodeproj export, shim | HBR-25xx | HM-110 |
| `hbr-sdk` | Linux SDK import | HBR-26xx | HM-101 |
| `hbr-bench` | bench ledger | HBR-27xx | HM-65 |
| `hbr-trust` | sandbox and trust model | HBR-28xx | HM-52 |
| `hbr-import` | legacy ecosystem importers | HBR-29xx | HM-54 |
| `hbr-fixtures` | test support (never a production dependency) | - | HM-08 |
| `xtask` | repo automation | - | HM-03 |
| `editors/vscode` | VS Code extension (TypeScript) | - | HM-107 |

**Diagnostic block note (HM-03 drift record).** The legacy v1 registry
allocated `00xx`-`09xx` before A.5 existed, and the repo-automation crate
`xtask` needed codes when HM-03 added it: the registry carries a provisional
`10xx` xtask block until HM-06 re-declares blocks as data (see the registry
header comment).

### Dependency rules (v2; adding an edge not listed requires a docs milestone)

```
hbr-diag      <- everything
hbr-fs        <- diag
hbr-events    <- diag
hbr-exec      <- diag, fs
hbr-cas       <- diag, fs
hbr-graph     <- diag, fs, cas, events, exec
hbr-toolchain <- diag, fs, exec            (NOT fixtures)
hbr-model     <- diag, events
hbr-xcconfig  <- diag, model
hbr-pbxproj   <- diag, model, xcconfig
hbr-swiftpm   <- diag, model, toolchain, cas, exec
hbr-trust     <- diag, exec, model
hbr-compile   <- diag, fs, cas, graph, model, toolchain, exec
hbr-link      <- diag, fs, cas, graph, toolchain, exec
hbr-resources <- diag, fs, cas, graph, model, toolchain
hbr-bundle    <- diag, fs, cas, model
hbr-sign      <- diag, fs, model                 (secrets types live in model)
hbr-dist      <- diag, fs, sign, model, events   (+ network deps)
hbr-device    <- diag, exec, model, events
hbr-test      <- diag, events, device, model
hbr-daemon    <- diag, graph, model, events
hbr-remote    <- diag, cas, exec, events
hbr-casproxy  <- diag, cas, remote
hbr-bsp / hbr-mcp / hbr-tui <- diag, events, daemon (client side), model
hbr-plugin    <- diag, trust, graph
hbr-cli       <- all of the above
hbr-fixtures  <- dev-dependency only, never a normal dependency of any crate
```

## A.6 Core contracts (v2)

**Digests and paths (`hbr-fs`).** `Digest` is a 32-byte BLAKE3 newtype.
`PathToken` renders `@repo/<rel>`, `@cas/<digest>`, `@sdk/<rel>`,
`@toolchain/<rel>`; it never contains an absolute path or `..`. `StatCache`
keys by token and skips re-hash only when `(mtime, ctime, size, inode, dev)` is
unchanged *and* the entry is outside the racy window. mtime never enters a
key. All iteration is sorted.

**ActionKey (`hbr-cas`).** `hbr:v1:<domain>:<blake3-hex>` over a tagged binary
preimage: domain, schema version, toolchain fingerprint, SDK fingerprint, argv
as typed tokens (`Lit | Path | Cas | OutputSlot`), sorted `(PathToken, Digest)`
inputs, sorted key-affecting settings. Excluded by construction: absolute
paths, mtimes, env outside the whitelist, hostname, user, wall clock,
randomness, map iteration order. `explain` renders the preimage as JSON and
diffs two keys.

**Graph (`hbr-graph`).** Actions declare inputs (files, CAS blobs, outputs of
other actions) and output slots. Keys of dependents are built from the *output
digests* of their dependencies (constructive traces), so **early cutoff**
holds by construction. Lookup is **two-level**: a pre-key over declared inputs
finds a manifest of discovered inputs (from depfiles) which is verified by
re-hashing. Actions may **expand** into further actions after running (module
scan). The scheduler is a ready-queue with bounded jobs, a GNU jobserver,
memory/cpu weights, critical-path priority from recorded costs, cancellation
that kills process groups, and `--keep-going`. Per-repo state
(`.hobereau/state`) records output digests and the `Reason` each action ran.

**Tools (`hbr-exec`).** All process spawns go through `ToolDriver`;
`RealDriver` uses process groups, timeouts, output caps and the `EnvPolicy`
whitelist (`PATH` constructed, `DEVELOPER_DIR`, `SDKROOT`, `TMPDIR` under the
cache, `LANG=C`, `ZERO_AR_DATE=1`). `RecordingDriver` logs invocations
deterministically. A remote runner (v0.7) is just another `ToolDriver`.

**Model (`hbr-model`).** `Workspace/Project/Target/Product/Platform/
SettingsStack/BuildPhase`. Settings expansion implements `$(inherited)`,
nested macros, the documented modifiers and conditional settings; builtin
directory settings are hermetic. Product types are data (`ProductTypeSpec`).

**Linkers (`hbr-link`).** `Linker` trait with `Ld64Linker` and
`PeregrineLinker`; typed `LinkFlags`; policy `auto|peregrine|ld64` with
journaled fallback reasons; `verify` double-link; archive and fat writers in
Rust; dSYM as a cached action.

**Events (`hbr-events`).** One schema (append-only, versioned, unknown fields
preserved) consumed by journal, `--json`, TUI, BSP progress, annotations,
Perfetto export, MCP.

**Resources (`hbr-resources`).** `ResourceRule` registry; native compilers for
plists/strings/string catalogs; delegated, cached, hermetic wrappers for
`actool`, `ibtool`, `metal`, `momc`; native `.car` only behind a go/no-go
spike.

**Signing and distribution (`hbr-sign`, `hbr-dist`).** Signer abstraction
(ad-hoc, file identity, Keychain delegate, remote); deep signing in dependency
order with component-level caching; archive/export with exportOptions
semantics; preflight rules as data; notarization and ASC upload dry-run by
default and requiring `--allow-writes`.

**Remote (`hbr-remote`).** REAPI cache and execution; content verification of
every fetched blob; poisoning defense by writer signatures; namespaces by
toolchain fingerprint; metadata audit.

## A.7 Reproducibility levels

| Level | Claim | Gate |
|---|---|---|
| R0 | Same sources at two checkout roots on one host produce identical final binaries | G5 `r0_*`, `hobereau verify` |
| R1 | Two runs on one host and root are identical | included in R0 tests |
| R2 | Incremental/cached/resident/remote outputs equal clean outputs | `verify --clean-equivalence` |
| R3 | macOS host and Linux host produce identical pre-signature binaries | cross-host job (HM-102) |
| R4 | Signed artifacts differ only in documented signature regions | diff tool (HM-80) |

## A.8 Performance architecture

Strategy: **do not do the work** (cache, cutoff, no-op fast path, resident
processes, incremental relink), then **do the work fast** (parallel hashing,
reflinks, arena IDs, zero-copy where safe). Budgets are intent until measured
and recorded in the claims ledger (HM-65, HM-121); nothing is advertised
without a row.

## A.9 Peregrine contract v2

Consume via CLI: `-dependency_info` (discovered inputs), `--time-json` and
`--trace` (events), `-map`, `-verify`/`-verify-checks`,
`-why_export/-why_load/-why_live` (surfaced by `hobereau why`), `-cache`,
`-sectcreate`, platform and fixup knobs. Resident linking through `pgrd` by an
independent frame codec tested against recorded frames, hard-gated on
`PROTO_VERSION` and a pinned release tag in `peregrine.lock` (HM-59). Known
upstream gaps are recorded as typed diagnostics plus PR-body drift notes;
hobereau never patches peregrine.

## A.10 Diagnostics

`HBR-0001..9999`, append-only registry in `crates/hbr-diag/registry.toml`;
blocks are declared in the registry itself (HM-06). Codes are never reused or
renumbered. Each crate's errors implement `diagnostic()`; constants and
templates are generated. Every diagnostic has code, severity, message,
remediation, context, optional spans/notes/fix-its. Renderers: human, JSON v1,
SARIF 2.1.0, LSP/BSP. `hobereau explain HBR-xxxx` prints long-form text.

## A.11 Configuration, state, CLI

Layers: defaults < user config < `hobereau.toml` < `hobereau.local.toml` <
`HBR_*` env < CLI, with per-key provenance. Per-repo state `.hobereau/`
(gitignored); global cache
`~/.cache/hobereau/{cas,journals,tmp,toolchain-meta,llvmcas,repos,sdks}`.
Exit codes: `0` ok, `1` failure, `2` usage, `130` interrupted. `--json` emits
exactly one final JSON object on stdout; diagnostics go to stderr.

Command surface by release (additive only): v0.1
`doctor plan build clean cache verify why graph diff explain`; v0.2
`list show-settings init import-report resolve`; v0.3 `daemon profile`; v0.4
`xcframework`; v0.5 `archive export validate notarize upload codesign`; v0.6
`run debug dap test hot`; v0.7 `sdk ci cache(remote)`; v0.8
`tui bsp compdb mcp generate xcodebuild plugin fmt lint doc`; v0.9
`doctor --bundle unstable`.

## A.12 Test tiers and gates

- **T1** unit; **T2** fake-tool integration with goldens (the contract that
  all behavior is provable on Linux without Xcode); **T3** real-toolchain
  corpus on macOS CI (`#[cfg(feature = "corpus")] #[ignore]`, never a session
  gate); **T4** simulator/device/credentialed jobs on self-hosted or scheduled
  runners; **T5** performance on pinned Apple Silicon.
- Gates: G0 fmt; G1 clippy pedantic, no suppressions; G2 tests; G3 benches
  (compile and quick run); G4 `cargo deny` (licenses, bans, advisories); G5
  reproducibility `r0_*`; G6 docs warnings-as-errors; G7 MSRV; G8 public-API/
  semver (after HM-125); G9 fuzz smoke on touched parsers (after HM-118); G10
  generated-docs and link check (after HM-117); G11 macOS corpus (non-blocking
  until HM-55, then blocking); G12 perf regression (after HM-65).
- Oracles: settings parity (HM-39) and argv conformance (HM-40) with ratchet
  files that can only improve.

`cargo xtask gates` runs G0-G7 locally in CI order and stops at the first
failure (HM-03 A2).

## A.13 Security model (summary)

Untrusted inputs: repo contents (pbxproj, manifests, scripts, plugins,
macros), remote cache entries, downloaded binaries, network API responses,
environment. Controls: typed parsers with limits and fuzzing; deny-by-default
execution with sandbox and digest trust; verified fetches (checksums, content
digests); writer-signed cache entries; safe archive extraction; secrets as
non-printable types with global redaction; no telemetry; dry-run-by-default
for every write to external services. Full threat model: HM-123.
