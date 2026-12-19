# hobereau — Roadmap and Architecture v2

> Plan of record for building **hobereau** into a finished, polished, best-in-class Apple build orchestrator, executed milestone by milestone by AI agents.
> Snapshot: 2026-12-06, repository `elcoosp/hobereau` at commit `babfcb4` (HM-01 and HM-02 shipped). Companion files: `milestones/HM-NN.md` (one per milestone, machine-readable front matter).

**What this document is.** Part A is Architecture v2 (the improved architecture, with an audit of the current code and the decisions that change the v1 plan). Part B is the multi-year plan: 129 milestones in 11 releases, a dependency-correct order, spike and risk registers. Part C is the operating manual an agent follows every session.

**Honesty notes.** (1) The audit of `hbr-diag` and `hbr-fs` was done by reading the code and tests; no Rust toolchain was available in the analysis sandbox, so nothing was compiled or run, and findings are labelled accordingly. (2) Ecosystem facts were checked against public sources listed in Appendix B on 2026-12-06; Apple-internal details that could not be verified are turned into time-boxed research spikes (Part B.5) instead of being asserted. (3) Effort and calendar figures are planning estimates, not commitments.


---

# Part A — Architecture v2

## A.1 Product thesis and positioning

**One sentence.** hobereau is a hermetic, content-addressed, Rust-native build orchestrator for Apple platforms: it plans and runs the real Apple compilers, links with peregrine (or ld64), assembles, signs, archives, tests and ships, and can *prove* its builds are byte-reproducible.

**The landscape changed during 2025-2026, and the plan must reflect it:**

- Apple open-sourced **Swift Build** (the Xcode build engine) in February 2025 and has been adopting it as SwiftPM's single cross-platform engine; reporting from September 2026 says it became the default engine with Swift 6.4. The open build engine is now the incumbent; hobereau must not compete on "a build engine exists".
- **Xcode 26 compilation caching** is built on LLVM's content-addressable store with a plugin/remote-service interface; third parties (Tuist, Bitrise, Depot) already provide cache backends, and SE-0547 proposes SwiftPM support. Reported limits: absolute paths still leak into some artifacts, module-cache directories must match between machines, and macro plugins can cause false misses. This validates the CAS model and exposes the gap hobereau fills.
- **SourceKit-LSP** talks to third-party build systems through the Build Server Protocol (with SourceKit-specific extensions); Xcode-project users rely on community shims. A native BSP server is a real DX opening.
- **peregrine** (the sibling linker) is already v0.22 with a verifier, resident daemon, incremental relinks and a rich CLI (`-dependency_info`, `--time-json`, `--trace`, `-verify`, `-map`, `-why_*`). It is far ahead of what v1 of this plan assumed.

**Therefore hobereau's differentiation is not speed-of-planning alone. It is:**

1. **Provable hermeticity and determinism** (R0 and `verify`): same inputs, any checkout path, any host, same bytes. Apple's tools do not offer this proof.
2. **Cross-host reach**: Linux CI and Linux-only shipping paths using a user-supplied SDK; remote execution on macOS workers for the closed Apple tools.
3. **Whole-pipeline caching**: one action graph from sources through linking, resources, signing and archive, with local and remote tiers, early cutoff and exact explanations of every miss (`why`).
4. **Developer experience**: a daemon with a no-op fast path, TUI, BSP/editors, `xcodebuild` shim, import report that tells you what is unsupported *and which milestone fixes it*, and an MCP interface so coding agents are first-class users.
5. **Interop, not replacement**: import `.xcodeproj`/SwiftPM, export `.xcodeproj`, serve Xcode's own compile cache (`casproxy`), and continuously test against `xcodebuild`/Swift Build as oracles.

**Non-goals for 1.0 (unchanged spirit of v1):** no IDE, no own language server, no Swift compiler reimplementation, no telemetry (no network I/O except explicitly requested fetch/upload/notarize/remote-cache), no storyboard/asset *editors*, no App Store metadata management, no bitcode, no DriverKit/kext product types (rejected with typed diagnostics).

## A.2 Audit of the current repository (2026-12-06)

State: 39 commits, 2 crates (`hbr-diag`, `hbr-fs`; ~2.4k LOC incl. tests/benches), CI gates G0-G3 and G6, pedantic clippy, `unsafe_code = forbid`, TDD-style history (pin test, then feature). The discipline is excellent and is preserved. Findings:

| # | Severity | Finding (evidence) | Basis | Fixed by |
|---|---|---|---|---|
| F1 | low | `hbr-fs/src/lib.rs` crate docs are copy-pasted from `hbr-diag` | read | HM-03 |
| F2 | medium | `hbr-fs/benches/fs.rs::fixture_root` creates `src/app` but writes `src/lib/util.swift` (no `src/lib`), so `cargo test --benches` (gate G3) should fail with ENOENT | static reading, not executed | HM-03 |
| F3 | high | `StatCache` has the racy-timestamp hole: an in-place write inside one timestamp tick with equal size and inode is served stale (git's racy-index problem); ctime unused | read | HM-04 |
| F4 | medium | `StatCache::digest(&mut self)` returns a hex `String`, is single-threaded (BTreeMap) and not persistent: blocks the scheduler and the no-op path | read | HM-04 |
| F5 | low | hashing reads 64 KiB chunks single-threaded; no policy for large files | read | HM-04 |
| F6 | medium | every reflink copy spawns `/bin/cp -c`; the probe runs once per process on a predictably named temp dir, not on the actual source/destination volumes | read | HM-05 |
| F7 | medium | `write_atomic` always `sync_all`s the file but never the parent directory and has no durability policy (too slow for scratch, not durable enough for state) | read | HM-05 |
| F8 | medium | `PathToken` has no `@cas/` variant (specified in v1 5.1), no case-fold collision handling (APFS is case-insensitive by default), implicit non-UTF-8 rejection, no symlink policy; `walk_sorted` is eager and has no ignore rules | read | HM-05 |
| F9 | medium | the crate-to-range table is hard-coded in `hbr-diag/registry.rs`, so every new crate edits `hbr-diag`; message and remediation text is duplicated between `registry.toml` and `error.rs` with no parity test | read | HM-06 |
| F10 | medium | `Diagnostic` has no severity, spans, notes, fix-its or `Deserialize`; doctor (ok/warn/fail), parser errors and journals cannot be expressed | read | HM-06 |
| F11 | high (structural) | v1 DAG makes production crate `hbr-toolchain` depend on `hbr-fixtures` because `ToolDriver` lives there: production depends on test support | v1 doc | HM-07, HM-08 |
| F12 | high (structural) | v1 acceptance "a header edit invalidates exactly the dependent TUs" needs discovered-input (depfile) keys, early cutoff and dynamic graphs (explicit-module scan decides the actions); v1 has only static topological waves | v1 doc | HM-14, HM-15, HM-41 |
| F13 | low | CI/doc drift: gate G4 (`cargo deny`) is specified but absent from CI; README and CI spell the clippy flags differently; `rust-version = 1.90` vs pinned `1.99.1` with no MSRV job | read | HM-03 |
| F14 | medium | ActionKey preimage as canonical JSON is slow and fragile (float/unicode/ordering pitfalls) | v1 doc | HM-09 |
| F15 | medium | v1's peregrine firewall predates peregrine's maturity; hobereau can consume far more of the CLI today | peregrine repo | HM-27, HM-59 |
| F16 | planned | macOS-arm64-only assumption baked into v1 model and fences | v1 doc | HM-66, HM-67 |


Strengths worth keeping (do not "improve" these away): append-only registry and stable codes; golden-stable JSON; sorted-everything determinism; injectable seams for tests (probe/runner closures); quoting acceptance lines in tests; pedantic lints with a no-suppression rule; benches in the gate; small atomic commits.

## A.3 Principles

- **P1 Hermetic by construction.** Types make non-hermetic inputs unrepresentable (no absolute-path argv, no timestamp in keys). Hermeticity is enforced at four levels: L0 env scrub, L1 post-hoc input audit (depfiles/scan), L2 sandbox (opt-in, mandatory for scripts/plugins), L3 remote execution.
- **P2 Never silently skip.** Unsupported input is a typed diagnostic naming the HBR code, the workaround and the milestone that fixes it. Unknown flags are refused with a fix, never dropped.
- **P3 Every fast path is gated by an equivalence test.** Cached, incremental, resident, remote and native-engine outputs must be byte-identical to the slow path in `verify` mode (peregrine's culture; adopted wholesale).
- **P4 Disk is the source of truth.** Daemons, watchers and in-memory graphs are caches; every doubt re-validates.
- **P5 One model, many importers.** Importers lower into `hbr-model`; nothing downstream sees importer types.
- **P6 Oracles over opinions.** Behavior parity with Xcode is measured against recorded `xcodebuild`/Swift Build outputs with ratchets that can only improve.
- **P7 Observability is an API.** One event model feeds journal, `--json`, TUI, BSP, CI annotations, traces and the MCP server.
- **P8 Safe Rust first-party.** `unsafe_code = forbid` stays for first-party code; vetted leaf dependencies may contain unsafe and are audited (cargo-vet).
- **P9 Honest claims.** Performance claims require a ledger row produced by a script on pinned hardware.
- **P10 Agent-first ergonomics.** Stable machine interfaces, stable error codes, small milestones with quotable acceptance lines.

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

Crates are created by the milestone that first needs them. Never create empty placeholders. All `publish = false` until API freeze.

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

**Digests and paths (`hbr-fs`).** `Digest` is a 32-byte BLAKE3 newtype. `PathToken` renders `@repo/<rel>`, `@cas/<digest>`, `@sdk/<rel>`, `@toolchain/<rel>`; it never contains an absolute path or `..`. `StatCache` keys by token and skips re-hash only when `(mtime, ctime, size, inode, dev)` is unchanged *and* the entry is outside the racy window. mtime never enters a key. All iteration is sorted.

**ActionKey (`hbr-cas`).** `hbr:v1:<domain>:<blake3-hex>` over a tagged binary preimage: domain, schema version, toolchain fingerprint, SDK fingerprint, argv as typed tokens (`Lit | Path | Cas | OutputSlot`), sorted `(PathToken, Digest)` inputs, sorted key-affecting settings. Excluded by construction: absolute paths, mtimes, env outside the whitelist, hostname, user, wall clock, randomness, map iteration order. `explain` renders the preimage as JSON and diffs two keys.

**Graph (`hbr-graph`).** Actions declare inputs (files, CAS blobs, outputs of other actions) and output slots. Keys of dependents are built from the *output digests* of their dependencies (constructive traces), so **early cutoff** holds by construction. Lookup is **two-level**: a pre-key over declared inputs finds a manifest of discovered inputs (from depfiles) which is verified by re-hashing. Actions may **expand** into further actions after running (module scan). The scheduler is a ready-queue with bounded jobs, a GNU jobserver, memory/cpu weights, critical-path priority from recorded costs, cancellation that kills process groups, and `--keep-going`. Per-repo state (`.hobereau/state`) records output digests and the `Reason` each action ran.

**Tools (`hbr-exec`).** All process spawns go through `ToolDriver`; `RealDriver` uses process groups, timeouts, output caps and the `EnvPolicy` whitelist (`PATH` constructed, `DEVELOPER_DIR`, `SDKROOT`, `TMPDIR` under the cache, `LANG=C`, `ZERO_AR_DATE=1`). `RecordingDriver` logs invocations deterministically. A remote runner (v0.7) is just another `ToolDriver`.

**Model (`hbr-model`).** `Workspace/Project/Target/Product/Platform/SettingsStack/BuildPhase`. Settings expansion implements `$(inherited)`, nested macros, the documented modifiers and conditional settings; builtin directory settings are hermetic (not DerivedData-with-path-hash). Product types are data (`ProductTypeSpec`).

**Linkers (`hbr-link`).** `Linker` trait with `Ld64Linker` and `PeregrineLinker`; typed `LinkFlags`; policy `auto|peregrine|ld64` with journaled fallback reasons; `verify` double-link; archive and fat writers in Rust; dSYM as a cached action.

**Events (`hbr-events`).** One schema (append-only, versioned, unknown fields preserved) consumed by journal, `--json`, TUI, BSP progress, annotations, Perfetto export, MCP.

**Resources (`hbr-resources`).** `ResourceRule` registry; native compilers for plists/strings/string catalogs; delegated, cached, hermetic wrappers for `actool`, `ibtool`, `metal`, `momc`; native `.car` only behind a go/no-go spike.

**Signing and distribution (`hbr-sign`, `hbr-dist`).** Signer abstraction (ad-hoc, file identity, Keychain delegate, remote); deep signing in dependency order with component-level caching; archive/export with exportOptions semantics; preflight rules as data; notarization and ASC upload dry-run by default and requiring `--allow-writes`.

**Remote (`hbr-remote`).** REAPI cache and execution; content verification of every fetched blob; poisoning defense by writer signatures; namespaces by toolchain fingerprint; metadata audit.

## A.7 Reproducibility levels

| Level | Claim | Gate |
|---|---|---|
| R0 | Same sources at two checkout roots on one host produce identical final binaries | G5 `r0_*`, `hobereau verify` |
| R1 | Two runs on one host and root are identical | included in R0 tests |
| R2 | Incremental/cached/resident/remote outputs equal clean outputs | `verify --clean-equivalence` |
| R3 | macOS host and Linux host produce identical pre-signature binaries | cross-host job (HM-102) |
| R4 | Signed artifacts differ only in documented signature regions | diff tool (HM-80) |

## A.8 Performance architecture

Strategy: **do not do the work** (cache, cutoff, no-op fast path, resident processes, incremental relink), then **do the work fast** (parallel hashing, reflinks, arena IDs, zero-copy where safe). Budgets are intent until measured and recorded in the claims ledger (HM-65, HM-121); nothing is advertised without a row. Targets to validate: no-op rebuild (cold CLI and warm daemon), one-file debug edit latency, clean build vs `xcodebuild`, remote-cache clean build, CLI startup, memory at 1M actions.

## A.9 Peregrine contract v2

Consume via CLI: `-dependency_info` (discovered inputs), `--time-json` and `--trace` (events), `-map`, `-verify`/`-verify-checks`, `-why_export/-why_load/-why_live` (surfaced by `hobereau why`), `-cache`, `-sectcreate`, platform and fixup knobs. Resident linking through `pgrd` by an independent frame codec tested against recorded frames, hard-gated on `PROTO_VERSION` and a pinned release tag in `peregrine.lock` (HM-59). Known upstream gaps (LTO rejected, `-interposable`, partial x86_64 coverage) are recorded as typed diagnostics plus PR-body drift notes; hobereau never patches peregrine.

## A.10 Diagnostics

`HBR-0001..9999`, append-only registry in `crates/hbr-diag/registry.toml`; blocks are declared in the registry itself (HM-06). Codes are never reused or renumbered. Each crate's errors implement `diagnostic()`; constants and templates are generated. Every diagnostic has code, severity, message, remediation, context, optional spans/notes/fix-its. Renderers: human, JSON v1, SARIF 2.1.0, LSP/BSP. `hobereau explain HBR-xxxx` prints long-form text.

## A.11 Configuration, state, CLI

Layers: defaults < user config < `hobereau.toml` < `hobereau.local.toml` < `HBR_*` env < CLI, with per-key provenance. Per-repo state `.hobereau/` (gitignored); global cache `~/.cache/hobereau/{cas,journals,tmp,toolchain-meta,llvmcas,repos,sdks}`. Exit codes: `0` ok, `1` failure, `2` usage, `130` interrupted (append-only addition). `--json` emits exactly one final JSON object on stdout; diagnostics go to stderr.

Command surface by release (additive only): v0.1 `doctor plan build clean cache verify why graph diff explain`; v0.2 `list show-settings init import-report resolve`; v0.3 `daemon profile`; v0.4 `xcframework`; v0.5 `archive export validate notarize upload codesign`; v0.6 `run debug dap test hot`; v0.7 `sdk ci cache(remote)`; v0.8 `tui bsp compdb mcp generate xcodebuild plugin fmt lint doc`; v0.9 `doctor --bundle unstable`.

## A.12 Test tiers and gates

- **T1** unit; **T2** fake-tool integration with goldens (the contract that all behavior is provable on Linux without Xcode); **T3** real-toolchain corpus on macOS CI (`#[cfg(feature = "corpus")] #[ignore]`, never a session gate); **T4** simulator/device/credentialed jobs on self-hosted or scheduled runners; **T5** performance on pinned Apple Silicon.
- Gates: G0 fmt; G1 clippy pedantic, no suppressions; G2 tests; G3 benches (compile and quick run); G4 `cargo deny` (licenses, bans, advisories); G5 reproducibility `r0_*`; G6 docs warnings-as-errors; G7 MSRV; G8 public-API/semver (after HM-125); G9 fuzz smoke on touched parsers (after HM-118); G10 generated-docs and link check (after HM-117); G11 macOS corpus (non-blocking until HM-55, then blocking); G12 perf regression (after HM-65).
- Oracles: settings parity (HM-39) and argv conformance (HM-40) with ratchet files that can only improve.

## A.13 Security model (summary)

Untrusted inputs: repo contents (pbxproj, manifests, scripts, plugins, macros), remote cache entries, downloaded binaries, network API responses, environment. Controls: typed parsers with limits and fuzzing; deny-by-default execution with sandbox and digest trust; verified fetches (checksums, content digests); writer-signed cache entries; safe archive extraction; secrets as non-printable types with global redaction; no telemetry; dry-run-by-default for every write to external services. Full threat model: HM-123.


---

# Part B — The plan

## B.1 Release train

Milestones are numbered in **execution order**: every dependency has a lower ID, so "lowest eligible ID first" is always valid. Effort uses S=1, M=2.5, L=5, XL=9 agent sessions as a planning weight.

| Release | Name | Milestones | Count | Est. sessions | Theme |
|---|---|---|---|---|---|
| v0.1 | Hermetic Hello | HM-01..HM-33 | 33 | 106 | A hermetic, byte-reproducible macOS build of a SwiftPM app: model, compile, link (peregrine/ld64), bundle, CLI, release pipeline, macOS corpus job. |
| v0.2 | Real Projects | HM-34..HM-55 | 22 | 96 | Real-world inputs: xcconfig, pbxproj, workspaces/schemes, explicit modules, mixed-language, macros, script trust model, SwiftPM plugins, oracles against xcodebuild. |
| v0.3 | Instant | HM-56..HM-65 | 10 | 40 | Performance engine: daemon, file watching, no-op fast path, resident linker, compiler-level cache, CAS packs, profiling, claims ledger. |
| v0.4 | Every Platform | HM-66..HM-77 | 12 | 44 | iOS/tvOS/watchOS/visionOS/Catalyst, app extensions, XCFrameworks, resource compilers (strings, assets, IB, Metal, CoreData/Intents). |
| v0.5 | Sign & Ship | HM-78..HM-87 | 10 | 45 | Code signing (ad-hoc, CMS, deep), provisioning, secrets, archive/IPA, preflight validation, notarization, packaging, App Store Connect. |
| v0.6 | Run, Test, Debug | HM-88..HM-96 | 9 | 35 | Simulator and device run, debugging (lldb/DAP), XCTest and Swift Testing, coverage, sanitizers, results, profiling, hot reload. |
| v0.7 | Everywhere | HM-97..HM-103 | 7 | 44 | Remote cache and execution (REAPI), reference cache server, Linux host with user-supplied SDK, Linux-only ship path, CI integrations. |
| v0.8 | Delight | HM-104..HM-117 | 14 | 56 | TUI, diagnostics UX, BSP server and editors, MCP/agent interface, why/explain, Xcode export, xcodebuild shim, plugins, legacy imports, docs site. |
| v0.9 | Armor | HM-118..HM-125 | 8 | 31 | Fuzzing, deterministic simulation, corpus expansion, hardware perf gates, monorepo scale, security audit, support tooling, API freeze. |
| v1.0 | General Availability | HM-126..HM-126 | 1 | 2 | The 1.0 release gate. |
| v1.x | Long Game | HM-127..HM-129 | 3 | 14 | Annual Xcode compatibility, canary tracking, build farm. |

Totals: **129 milestones** (2 done, 127 remaining), about **509 agent-sessions** remaining. By size: S=2, M=62, L=57, XL=8. By kind: docs=5, feature=105, hardening=3, infra=11, research=5.

**Calendar (indicative).** Assume one agent lane merges ~15-20 sessions a month after human review. One lane: ~25-34 months. Three parallel lanes (see B.3) compress the schedule by roughly 2x but not below the critical path of 28 sequential milestones. Hardware-gated and spike-gated items (T3/T4/T5, S-numbered spikes) add calendar time, not sessions. A realistic reading: **Year 1** reaches v0.4, **Year 2** v0.5-v0.8, **Year 3** v0.9 and the 1.0 gate; v1.x is the long game. Re-plan at every release.

## B.2 Milestone index

| ID | Title | Release | Size | Lane | Depends on |
|---|---|---|---|---|---|
| [HM-01](milestones/HM-01.md) | hbr-diag: stable diagnostics (DONE) | v0.1 | M ✔ | Core engine | - |
| [HM-02](milestones/HM-02.md) | hbr-fs: PathToken, StatCache, atomic write, copy, walk (DONE) | v0.1 | M ✔ | Core engine | HM-01 |
| [HM-03](milestones/HM-03.md) | Adopt Architecture v2 and repair repo hygiene | v0.1 | S | Quality & release | HM-02 |
| [HM-04](milestones/HM-04.md) | hbr-fs II: Digest type, racy-safe concurrent persistent StatCache | v0.1 | M | Core engine | HM-03 |
| [HM-05](milestones/HM-05.md) | hbr-fs III: in-process reflink, per-volume capabilities, durability, streaming walk | v0.1 | M | Core engine | HM-04 |
| [HM-06](milestones/HM-06.md) | hbr-diag II: severities, spans, SARIF, data-driven registry | v0.1 | M | Core engine | HM-03 |
| [HM-07](milestones/HM-07.md) | hbr-exec: ToolDriver, RealDriver, process groups, env policy | v0.1 | M | Core engine | HM-06 |
| [HM-08](milestones/HM-08.md) | hbr-fixtures: FakeDriver, deterministic builders, goldens | v0.1 | M | Quality & release | HM-07, HM-05 |
| [HM-09](milestones/HM-09.md) | hbr-cas I: ActionKey v1 binary canonical encoding | v0.1 | M | Core engine | HM-04, HM-06 |
| [HM-10](milestones/HM-10.md) | hbr-cas II: blob store, action cache, GC, verify | v0.1 | L | Core engine | HM-09, HM-05 |
| [HM-11](milestones/HM-11.md) | hbr-events: event model, journal, Perfetto export | v0.1 | M | Core engine | HM-06 |
| [HM-12](milestones/HM-12.md) | hbr-graph I: Action, DAG validation, plan dump | v0.1 | M | Core engine | HM-11, HM-09 |
| [HM-13](milestones/HM-13.md) | hbr-graph II: scheduler, cache short-circuit, cancellation, jobserver | v0.1 | L | Core engine | HM-12, HM-10, HM-07, HM-11 |
| [HM-14](milestones/HM-14.md) | hbr-graph III: two-level keys and discovered inputs | v0.1 | M | Core engine | HM-13, HM-10, HM-04 |
| [HM-15](milestones/HM-15.md) | hbr-graph IV: early cutoff, persistent state, rebuild reasons | v0.1 | M | Core engine | HM-14 |
| [HM-16](milestones/HM-16.md) | hbr-toolchain I: Xcode/CLT probe and fingerprint | v0.1 | M | Compile & link | HM-07, HM-08, HM-04 |
| [HM-17](milestones/HM-17.md) | hbr-toolchain II: SDK model and doctor | v0.1 | M | Compile & link | HM-16 |
| [HM-18](milestones/HM-18.md) | hbr-model I: canonical IR | v0.1 | M | Importers & model | HM-06 |
| [HM-19](milestones/HM-19.md) | hbr-model II: BuildSettings stack and expansion | v0.1 | L | Importers & model | HM-18 |
| [HM-20](milestones/HM-20.md) | hbr-model III: hobereau.toml and layered configuration | v0.1 | M | Importers & model | HM-18, HM-06 |
| [HM-21](milestones/HM-21.md) | hbr-swiftpm I: Package.swift parser and dump-package fallback | v0.1 | L | Importers & model | HM-18, HM-16, HM-10 |
| [HM-22](milestones/HM-22.md) | hbr-swiftpm II: Package.resolved, fetch, lock policy | v0.1 | M | Importers & model | HM-21, HM-07, HM-10 |
| [HM-23](milestones/HM-23.md) | hbr-swiftpm III: lowering into the model | v0.1 | L | Importers & model | HM-22, HM-19, HM-20 |
| [HM-24](milestones/HM-24.md) | hbr-compile I: clang action factory | v0.1 | L | Compile & link | HM-14, HM-17, HM-19, HM-09 |
| [HM-25](milestones/HM-25.md) | hbr-compile II: swiftc action factory | v0.1 | L | Compile & link | HM-24 |
| [HM-26](milestones/HM-26.md) | hbr-link I: Linker trait, Ld64Linker, typed flags | v0.1 | M | Compile & link | HM-13, HM-17, HM-19, HM-09 |
| [HM-27](milestones/HM-27.md) | hbr-link II: PeregrineLinker via pgr CLI | v0.1 | L | Compile & link | HM-26 |
| [HM-28](milestones/HM-28.md) | hbr-link III: deterministic ar writer and lipo | v0.1 | M | Compile & link | HM-26 |
| [HM-29](milestones/HM-29.md) | hbr-bundle I: deterministic .app assembly | v0.1 | L | Packaging & signing | HM-10, HM-19, HM-17 |
| [HM-30](milestones/HM-30.md) | hbr-cli I: the hobereau binary | v0.1 | L | Developer experience | HM-23, HM-25, HM-27, HM-29, HM-28, HM-15, HM-20 |
| [HM-31](milestones/HM-31.md) | hbr-cli II: verify, why, graph, diff (R0) | v0.1 | M | Quality & release | HM-30 |
| [HM-32](milestones/HM-32.md) | Release engineering: signed, reproducible, attested artifacts | v0.1 | M | Quality & release | HM-30 |
| [HM-33](milestones/HM-33.md) | macOS CI: pinned corpus and T3 job | v0.1 | M | Quality & release | HM-31 |
| [HM-34](milestones/HM-34.md) | hbr-xcconfig: xcconfig parser | v0.2 | M | Importers & model | HM-19, HM-06 |
| [HM-35](milestones/HM-35.md) | hbr-pbxproj I: lossless OpenStep plist parser | v0.2 | M | Importers & model | HM-06, HM-08 |
| [HM-36](milestones/HM-36.md) | hbr-pbxproj II: object graph and lowering | v0.2 | L | Importers & model | HM-35, HM-18, HM-34, HM-23 |
| [HM-37](milestones/HM-37.md) | hbr-pbxproj III: build phases lowering | v0.2 | L | Importers & model | HM-36 |
| [HM-38](milestones/HM-38.md) | hbr-pbxproj IV: workspaces, schemes, destinations | v0.2 | M | Importers & model | HM-36 |
| [HM-39](milestones/HM-39.md) | Differential oracle I: build settings parity with xcodebuild | v0.2 | M | Quality & release | HM-36, HM-19, HM-33 |
| [HM-40](milestones/HM-40.md) | Differential oracle II: planned tool argv conformance | v0.2 | L | Quality & release | HM-37, HM-25, HM-26, HM-33, HM-07 |
| [HM-41](milestones/HM-41.md) | hbr-graph V: dynamic expansion and resource-aware scheduling | v0.2 | L | Core engine | HM-15 |
| [HM-42](milestones/HM-42.md) | hbr-compile III: explicit module builds | v0.2 | XL | Compile & link | HM-41, HM-25 |
| [HM-43](milestones/HM-43.md) | hbr-compile IV: mixed ObjC/Swift, module maps, VFS overlays, C++ interop | v0.2 | L | Compile & link | HM-42, HM-24 |
| [HM-44](milestones/HM-44.md) | hbr-compile V: Swift macros and compiler plugins | v0.2 | L | Compile & link | HM-42, HM-23 |
| [HM-45](milestones/HM-45.md) | hbr-compile VI: settings-to-flags catalog parity | v0.2 | L | Compile & link | HM-43, HM-39 |
| [HM-46](milestones/HM-46.md) | hbr-compile VII: file-granular incremental Swift | v0.2 | XL | Compile & link | HM-42, HM-15 |
| [HM-47](milestones/HM-47.md) | hbr-bundle II: frameworks, embedding, plug-ins | v0.2 | L | Packaging & signing | HM-29, HM-27 |
| [HM-48](milestones/HM-48.md) | hbr-link IV: dSYM, strip, debug-info policy | v0.2 | M | Compile & link | HM-27, HM-28 |
| [HM-49](milestones/HM-49.md) | hbr-link V: autolink, link order, static-lib propagation | v0.2 | M | Compile & link | HM-27, HM-43 |
| [HM-50](milestones/HM-50.md) | hbr-swiftpm IV: binary targets, XCFramework consumption, traits | v0.2 | M | Importers & model | HM-23, HM-10 |
| [HM-51](milestones/HM-51.md) | hbr-swiftpm V: version resolution, registries, mirrors | v0.2 | L | Importers & model | HM-50 |
| [HM-52](milestones/HM-52.md) | hbr-trust: sandbox and trust model for scripts and plugins | v0.2 | L | Packaging & signing | HM-07, HM-18, HM-13 |
| [HM-53](milestones/HM-53.md) | hbr-swiftpm VI: build-tool and command plugins | v0.2 | L | Importers & model | HM-52, HM-51, HM-42 |
| [HM-54](milestones/HM-54.md) | hobereau init and import report | v0.2 | M | Developer experience | HM-37, HM-38, HM-20, HM-23 |
| [HM-55](milestones/HM-55.md) | hbr-cli III: real-project commands (v0.2.0) | v0.2 | M | Developer experience | HM-38, HM-39, HM-40, HM-47, HM-45, HM-54, HM-48, HM-49, HM-46, HM-44, HM-53 |
| [HM-56](milestones/HM-56.md) | hbr-daemon I: resident hobereaud | v0.3 | L | Core engine | HM-55, HM-15 |
| [HM-57](milestones/HM-57.md) | hbr-daemon II: file watching and invalidation | v0.3 | M | Core engine | HM-56, HM-04 |
| [HM-58](milestones/HM-58.md) | No-change rebuild fast path | v0.3 | M | Core engine | HM-57, HM-15 |
| [HM-59](milestones/HM-59.md) | hbr-link VI: resident linker via pgrd | v0.3 | L | Compile & link | HM-56, HM-27 |
| [HM-60](milestones/HM-60.md) | Inner-loop profile and latency budget | v0.3 | M | Core engine | HM-58, HM-59, HM-46 |
| [HM-61](milestones/HM-61.md) | hbr-compile VIII: compiler-level compile caching | v0.3 | L | Compile & link | HM-42, HM-45 |
| [HM-62](milestones/HM-62.md) | hbr-casproxy: cache service for Xcode and swift build | v0.3 | L | Remote & hosts | HM-61, HM-10 |
| [HM-63](milestones/HM-63.md) | hbr-cas III: pack files, compression, chunking | v0.3 | L | Core engine | HM-10 |
| [HM-64](milestones/HM-64.md) | hobereau profile: critical path, cache effectiveness, attribution | v0.3 | M | Developer experience | HM-11, HM-15, HM-25 |
| [HM-65](milestones/HM-65.md) | hbr-bench: benchmark matrix, claims ledger, regression gates | v0.3 | L | Quality & release | HM-64, HM-58, HM-63 |
| [HM-66](milestones/HM-66.md) | Platform model: iOS, tvOS, watchOS, visionOS, Catalyst | v0.4 | L | Importers & model | HM-55, HM-17 |
| [HM-67](milestones/HM-67.md) | iOS-family device and simulator builds | v0.4 | L | Packaging & signing | HM-66, HM-47, HM-49 |
| [HM-68](milestones/HM-68.md) | App extensions, widgets, watch apps, App Clips | v0.4 | M | Packaging & signing | HM-67 |
| [HM-69](milestones/HM-69.md) | XCFramework creation and library evolution | v0.4 | M | Packaging & signing | HM-67, HM-50, HM-28 |
| [HM-70](milestones/HM-70.md) | ProductTypeSpec registry: tools, libraries, bundles, XPC | v0.4 | M | Packaging & signing | HM-66, HM-47 |
| [HM-71](milestones/HM-71.md) | Mac Catalyst and multi-platform targets | v0.4 | M | Packaging & signing | HM-67 |
| [HM-72](milestones/HM-72.md) | hbr-resources I: resource framework, plists, strings, string catalogs | v0.4 | L | Packaging & signing | HM-29, HM-66 |
| [HM-73](milestones/HM-73.md) | hbr-resources II: asset catalogs via actool | v0.4 | M | Packaging & signing | HM-72, HM-67 |
| [HM-74](milestones/HM-74.md) | hbr-resources III: native .car writer (research, go/no-go) | v0.4 | XL | Packaging & signing | HM-73 |
| [HM-75](milestones/HM-75.md) | hbr-resources IV: storyboards and xibs | v0.4 | M | Packaging & signing | HM-73 |
| [HM-76](milestones/HM-76.md) | hbr-resources V: Metal shaders | v0.4 | M | Packaging & signing | HM-72, HM-67 |
| [HM-77](milestones/HM-77.md) | hbr-resources VI: Core Data, Intents, App Intents, privacy manifests | v0.4 | M | Packaging & signing | HM-72, HM-42 |
| [HM-78](milestones/HM-78.md) | hbr-sign I: code-signature blobs and ad-hoc sealing | v0.5 | L | Packaging & signing | HM-47, HM-27 |
| [HM-79](milestones/HM-79.md) | Secrets: credential types, redaction, audit | v0.5 | M | Packaging & signing | HM-20, HM-11 |
| [HM-80](milestones/HM-80.md) | hbr-sign II: identity signing, requirements, entitlements, timestamps | v0.5 | L | Packaging & signing | HM-78, HM-79 |
| [HM-81](milestones/HM-81.md) | Provisioning profiles and App Store Connect client foundation | v0.5 | L | Packaging & signing | HM-80, HM-66, HM-79 |
| [HM-82](milestones/HM-82.md) | hbr-sign III: deep signing of bundles | v0.5 | L | Packaging & signing | HM-80, HM-47, HM-68 |
| [HM-83](milestones/HM-83.md) | hbr-dist I: archive and export (xcarchive, IPA) | v0.5 | L | Packaging & signing | HM-82, HM-81, HM-48 |
| [HM-84](milestones/HM-84.md) | hbr-dist II: preflight validation | v0.5 | M | Packaging & signing | HM-83 |
| [HM-85](milestones/HM-85.md) | hbr-dist III: Developer ID and notarization | v0.5 | L | Packaging & signing | HM-82, HM-79, HM-83 |
| [HM-86](milestones/HM-86.md) | hbr-dist IV: zip, pkg and dmg | v0.5 | L | Packaging & signing | HM-82, HM-85 |
| [HM-87](milestones/HM-87.md) | hbr-dist V: App Store Connect and TestFlight upload | v0.5 | L | Packaging & signing | HM-83, HM-81, HM-79, HM-84 |
| [HM-88](milestones/HM-88.md) | hbr-device I: simulator orchestration and run | v0.6 | L | Run/test/debug | HM-67, HM-55 |
| [HM-89](milestones/HM-89.md) | hbr-device II: physical devices | v0.6 | L | Run/test/debug | HM-88, HM-82, HM-81 |
| [HM-90](milestones/HM-90.md) | Debugging: lldb integration and DAP adapter | v0.6 | L | Run/test/debug | HM-88, HM-48 |
| [HM-91](milestones/HM-91.md) | hbr-test I: XCTest bundles, xctestrun, UI runner | v0.6 | L | Run/test/debug | HM-88, HM-45, HM-47 |
| [HM-92](milestones/HM-92.md) | hbr-test II: Swift Testing, discovery, sharding, flakiness | v0.6 | M | Run/test/debug | HM-91, HM-44 |
| [HM-93](milestones/HM-93.md) | hbr-test III: coverage and sanitizers | v0.6 | M | Run/test/debug | HM-91 |
| [HM-94](milestones/HM-94.md) | hbr-test IV: reports, JUnit, annotations, history | v0.6 | M | Run/test/debug | HM-92, HM-93, HM-11 |
| [HM-95](milestones/HM-95.md) | Profiling: xctrace wrapper and speedscope export | v0.6 | M | Run/test/debug | HM-88, HM-48 |
| [HM-96](milestones/HM-96.md) | Debug-dylib layout and experimental hot reload | v0.6 | L | Run/test/debug | HM-60, HM-88 |
| [HM-97](milestones/HM-97.md) | hbr-remote I: REAPI cache client | v0.7 | XL | Remote & hosts | HM-10, HM-11, HM-79, HM-63 |
| [HM-98](milestones/HM-98.md) | hbr-remote II: policies, auth, poisoning defense | v0.7 | L | Remote & hosts | HM-97, HM-79 |
| [HM-99](milestones/HM-99.md) | hbr-remote III: remote execution | v0.7 | XL | Remote & hosts | HM-98, HM-07 |
| [HM-100](milestones/HM-100.md) | hbr-casproxy II: reference cache server | v0.7 | L | Remote & hosts | HM-97, HM-63 |
| [HM-101](milestones/HM-101.md) | hbr-sdk: Linux hosts with a user-supplied SDK | v0.7 | XL | Remote & hosts | HM-17, HM-67, HM-99 |
| [HM-102](milestones/HM-102.md) | Linux-only ship path and cross-host identity | v0.7 | L | Remote & hosts | HM-101, HM-82, HM-83, HM-84, HM-87, HM-73 |
| [HM-103](milestones/HM-103.md) | CI integrations and --ci mode | v0.7 | M | Developer experience | HM-98, HM-94, HM-55 |
| [HM-104](milestones/HM-104.md) | hbr-tui I: terminal dashboard | v0.8 | M | Developer experience | HM-11, HM-55 |
| [HM-105](milestones/HM-105.md) | hbr-tui II: compiler diagnostics UX | v0.8 | L | Developer experience | HM-06, HM-25, HM-24, HM-26, HM-73 |
| [HM-106](milestones/HM-106.md) | hbr-bsp: Build Server Protocol server | v0.8 | XL | Developer experience | HM-56, HM-42, HM-105 |
| [HM-107](milestones/HM-107.md) | Editor integrations: VS Code, Zed, Neovim | v0.8 | L | Developer experience | HM-106, HM-90, HM-94 |
| [HM-108](milestones/HM-108.md) | hbr-mcp: MCP server for AI agents | v0.8 | L | Developer experience | HM-56, HM-94, HM-11 |
| [HM-109](milestones/HM-109.md) | hobereau why II: causal explain and cache-miss diagnosis | v0.8 | M | Developer experience | HM-15, HM-09, HM-11 |
| [HM-110](milestones/HM-110.md) | hbr-xcodegen: generate and edit .xcodeproj | v0.8 | L | Developer experience | HM-35, HM-36 |
| [HM-111](milestones/HM-111.md) | xcodebuild compatibility shim | v0.8 | M | Developer experience | HM-55, HM-39 |
| [HM-112](milestones/HM-112.md) | hbr-plugin: out-of-process rule providers and SDK | v0.8 | L | Developer experience | HM-52, HM-13, HM-20 |
| [HM-113](milestones/HM-113.md) | hbr-import: CocoaPods, Carthage, XcodeGen, Tuist output | v0.8 | L | Importers & model | HM-37, HM-34, HM-52 |
| [HM-114](milestones/HM-114.md) | DocC documentation actions | v0.8 | M | Developer experience | HM-42 |
| [HM-115](milestones/HM-115.md) | Lint and format as cached actions | v0.8 | M | Developer experience | HM-112, HM-105 |
| [HM-116](milestones/HM-116.md) | CLI polish: completions, help, explain, doctor --fix | v0.8 | M | Developer experience | HM-104, HM-105, HM-111 |
| [HM-117](milestones/HM-117.md) | Documentation site generated from code | v0.8 | M | Quality & release | HM-116, HM-20 |
| [HM-118](milestones/HM-118.md) | Fuzzing program | v0.9 | L | Quality & release | HM-35, HM-34, HM-21, HM-14, HM-56, HM-78, HM-97, HM-108, HM-106 |
| [HM-119](milestones/HM-119.md) | Deterministic simulation and mutation testing | v0.9 | L | Quality & release | HM-13, HM-10, HM-56, HM-97, HM-57 |
| [HM-120](milestones/HM-120.md) | Corpus expansion and compatibility scoreboard | v0.9 | L | Quality & release | HM-55, HM-67, HM-75, HM-113, HM-44, HM-68 |
| [HM-121](milestones/HM-121.md) | Hardware performance gates and SLOs | v0.9 | M | Quality & release | HM-65, HM-120 |
| [HM-122](milestones/HM-122.md) | Scale: monorepos with 10k targets | v0.9 | L | Core engine | HM-65, HM-41 |
| [HM-123](milestones/HM-123.md) | Security audit and hardening | v0.9 | L | Quality & release | HM-118, HM-98, HM-52, HM-112, HM-101 |
| [HM-124](milestones/HM-124.md) | Support bundle and crash reports | v0.9 | S | Developer experience | HM-79, HM-11, HM-116 |
| [HM-125](milestones/HM-125.md) | API and schema stability | v0.9 | M | Quality & release | HM-117, HM-108, HM-106, HM-112, HM-124 |
| [HM-126](milestones/HM-126.md) | v1.0.0 general availability | v1.0 | M | Quality & release | HM-125, HM-123, HM-121, HM-120, HM-122, HM-119, HM-117, HM-102, HM-103 |
| [HM-127](milestones/HM-127.md) | Xcode beta canary and drift reports | v1.x | M | Quality & release | HM-126, HM-39, HM-40 |
| [HM-128](milestones/HM-128.md) | Annual platform adoption playbook | v1.x | M | Quality & release | HM-127 |
| [HM-129](milestones/HM-129.md) | Build farm: reference worker and autoscaling | v1.x | XL | Remote & hosts | HM-126, HM-99 |

## B.3 Dependency structure and parallel lanes

**Critical path** (28 milestones, each requires the previous): HM-01 → HM-02 → HM-03 → HM-06 → HM-07 → HM-08 → HM-16 → HM-21 → HM-22 → HM-23 → HM-30 → HM-31 → HM-33 → HM-39 → HM-45 → HM-55 → HM-66 → HM-67 → HM-88 → HM-91 → HM-92 → HM-94 → HM-108 → HM-118 → HM-123 → HM-126 → HM-127 → HM-128.

Lanes (the `lane` front-matter field) let several agents work concurrently once their prerequisites merged. Counts: Core engine=20, Quality & release=18, Compile & link=16, Importers & model=16, Packaging & signing=24, Developer experience=18, Remote & hosts=8, Run/test/debug=9.

Natural parallelism points:
- After HM-13 (graph executes): importers (`import` lane: HM-18..HM-23) and toolchain work (HM-16, HM-17) are independent of compile/link internals.
- After HM-31 (CLI core and verify): oracles (HM-39, HM-40), `xcconfig`/`pbxproj` (HM-34..HM-37) and release engineering (HM-32) can proceed in parallel.
- After HM-55 (v0.2): performance lane (HM-56..HM-65), platform lane (HM-66..HM-71), signing/distribution (HM-78..HM-87) are largely independent; resources (HM-72..HM-77) depend only on the platform model.
- Remote (HM-97..HM-103) needs only CAS, events, secrets: it can start as soon as HM-79 lands.
- Quality infrastructure (HM-118 fuzz, HM-119 simulation) should start early on already-landed crates, not wait for v0.9.

**Rule:** parallel agents never touch the same crate in one session; if two milestones list the same crate, the lower ID goes first.


## B.4 Mapping from the v1 plan (HM-01..HM-20 in `docs/ARCHITECTURE.md`)

v1 IDs are superseded from HM-03 onward (HM-01 and HM-02 are unchanged and shipped). No commit in the repository references v1 IDs above HM-02.

| v1 | Subject | v2 milestones |
|---|---|---|
| HM-03 | hbr-cas | HM-09, HM-10 |
| HM-04 | hbr-graph | HM-12, HM-13, HM-14, HM-15, HM-41 |
| HM-05 | fixtures + ToolDriver | HM-07 (ToolDriver), HM-08 |
| HM-06 | toolchain | HM-16, HM-17 |
| HM-07 | model + pbxproj | HM-18, HM-19, HM-20, HM-34, HM-35, HM-36, HM-37 |
| HM-08 | swiftpm | HM-21, HM-22, HM-23 (+ HM-50..HM-53) |
| HM-09 | compile | HM-24, HM-25, HM-42..HM-46 |
| HM-10 | link | HM-26, HM-27, HM-28 |
| HM-11 | bundle | HM-29, HM-47 |
| HM-12 | cli v0.1 | HM-30, HM-31 |
| HM-13 | sign ad-hoc | HM-78 |
| HM-14 | CMS + provisioning | HM-80, HM-81 |
| HM-15 | run | HM-88 |
| HM-16 | hot loop | HM-56, HM-57, HM-59, HM-60 |
| HM-17 | remote CAS | HM-97, HM-98 |
| HM-18 | notarize + ASC | HM-85, HM-87 |
| HM-19 | Linux cross-ship | HM-101, HM-102 |
| HM-20 | bench ledger | HM-65, HM-121 |

## B.5 Research spike register

Spikes are time-boxed (one session), produce an ADR plus recorded fixtures, and gate the production scope of their owner milestone. A no-go closes the scope with the ADR.

| ID | Topic | Question and output |
|---|---|---|
| S1 | LLVM CAS compile caching | Confirm compiler flags (-cache-compile-job, -cas-path, -cas-plugin-path, -Rcache-compile-job), the explicit-modules requirement, path-prefix portability, and macro-plugin key stability on the current toolchain. Output: ADR plus fixtures. Owner: HM-61, HM-62. |
| S2 | Apple SDK on a Linux host | Can a Linux swift.org toolchain plus clang plus pgr build device binaries against a user-supplied Apple SDK (swiftinterface compatibility, Swift/SDK version pairing)? Prior art: xtool, osxcross. Output: go/no-go ADR and supported matrix. Owner: HM-101. |
| S3 | Native asset catalog (.car) writer | Reverse-engineer the CAR/BOM container with assetutil dumps; estimate subset coverage and maintenance cost. Output: go/no-go ADR. Owner: HM-74. |
| S4 | App Store Connect upload path | ASC build-upload API vs iTMSTransporter delegation: availability, auth, resumability, error model. Output: ADR and recorded fixtures. Owner: HM-87. |
| S5 | Hot reload viability | Dynamic replacement thunks with an injected agent vs Apple previews; linker interposable support; supported Swift constructs. Output: ADR. Owner: HM-96. |
| S6 | Physical devices from Linux | usbmux, lockdown, installation_proxy and the iOS 17+ CoreDevice/DDI requirements. Output: go/no-go ADR. Owner: HM-89. |
| S7 | Sandbox technology for scripts and plugins | sandbox-exec profiles (deprecated CLI) vs alternatives; violation reporting. Output: ADR and a profile generator prototype. Owner: HM-52. |
| S8 | REAPI digest functions | BLAKE3 support across bazel-remote, Buildbarn, BuildBuddy, NativeLink; fallback cost of dual hashing. Output: capability table. Owner: HM-97. |
| S9 | Oracle capture and Swift Build knowledge | Best stable source for tool argv capture (xcodebuild -dry-run, activity logs, build descriptions) and ingestion of Swift Build spec data (Apache-2.0) for the settings catalog and modifiers. Owners: HM-19, HM-40. |
| S10 | pgrd protocol churn | How fast PROTO_VERSION moves; what a stable client contract needs from peregrine. Output: contract doc. Owner: HM-59. |
| S11 | Swift incremental dependency data | Format and stability of .swiftdeps and swift-driver incremental state; delegate vs orchestrate. Output: go/no-go ADR. Owner: HM-46. |
| S12 | Metal toolchain availability | How Xcode 26 distributes the Metal toolchain component and how to probe it. Owner: HM-76. |
| S13 | pbxproj object versions | Differences across objectVersion 46-77 incl. synchronized folders and exception sets. Owner: HM-36. |
| S14 | Macro plugin determinism | Why macro executables produce unstable digests and how to make host tools reproducible. Owner: HM-44. |
| S15 | Linux clang/Swift cross-compilation legalities | Redistribution constraints for Apple SDK content; user-supplied-only workflow. Owner: HM-101. |
| S16 | Reuse of apple-codesign | Evaluate the apple-codesign crates (MPL-2.0) for signing and notarization: license policy, API stability, determinism, dependency weight. Output: ADR. Owners: HM-78, HM-85. |

## B.6 Risk register (top risks)

| # | Risk | Likelihood / impact | Mitigation | Milestones |
|---|---|---|---|---|
| 1 | Apple shifts internal tool behavior each Xcode release (flags, plists, outputs) | high / high | oracles with ratchets, capability probes, canary job, version-gating table, annual playbook | HM-39, HM-40, HM-127, HM-128 |
| 2 | Swift Build as default engine reduces demand for a competing engine | medium / high | differentiate on proof of hermeticity, cross-host, remote, DX; interop (`casproxy`, `xcodeproj_export`, `xcodebuild` shim) | HM-62, HM-110, HM-111 |
| 3 | Closed resource tools (actool, ibtool, Metal) block Linux shipping | high / medium | delegate + cache + remote macOS exec; native `.car` behind go/no-go; typed rejection | HM-73, HM-74, HM-75, HM-101 |
| 4 | Swift incremental/dependency data undocumented | medium / high | spike with go/no-go; delegate-to-driver safe path; equivalence gate | HM-46 |
| 5 | Remote cache poisoning or secret leakage | low / critical | verified fetch, writer signatures, metadata audit, redaction, dry-run defaults | HM-98, HM-79, HM-123 |
| 6 | peregrine contract churn | high / medium | pinned tags, independent codec with recorded frames, fallback ladder, gap register | HM-27, HM-59 |
| 7 | R0 regressions from toolchain nondeterminism (dsymutil, actool, CMS, macros) | medium / high | scan tests, normalized-signature identity, host-tool R0, documented residuals | HM-48, HM-80, HM-44, HM-73 |
| 8 | Sandboxing technology is deprecated on macOS | medium / medium | trait isolation, ADR, alternatives tracked | HM-52 |
| 9 | License constraints (MPL apple-codesign, Apple SDK redistribution, AGPL corpus apps) | medium / medium | ADRs before adoption, user-supplied SDK only, no redistribution of corpus sources | HM-78, HM-101, HM-120 |
| 10 | Scope explosion before a usable release | high / high | v0.1 deliberately narrow; releases cut on green gates; optional milestones flagged for ADR cut (HM-74, HM-100, HM-129) | all |
| 11 | Agent drift from the plan | medium / medium | acceptance lines quoted in tests, docs-check, PR drift section, one milestone per session | Part C |
| 12 | CI cost and flakiness of T3-T5 | medium / medium | non-blocking until stable, retry policy recorded, dedicated runners | HM-33, HM-121 |


## B.7 Fences (what a release must not contain early)

Anything in a milestone's *Out of scope (FENCE)* section is a defect if implemented early. Release-level fences: before v0.4 no non-macOS platforms; before v0.5 no signing or credential handling; before v0.6 no simulator/device interaction; before v0.7 no network I/O except explicit SwiftPM fetch and binary-target download; before the trust model (HM-52) script phases and plugins fail closed; no telemetry at any version.


---

# Part C — Agent operating manual

## C.1 Session protocol

1. Read `docs/ARCHITECTURE.md` (v2) and this ROADMAP once per session; read the target milestone file fully, including front matter.
2. **Select** the lowest-ID milestone with `status: todo` (or `partial`) whose `depends_on` milestones are all `done` *in code* (verify by looking at the repository, not by trusting the status field). Skip milestones marked `needs-hardware` or `needs-spike` whose prerequisite is unmet and take the next eligible one.
3. **Spike first** if the milestone has a research spike (C.6).
4. **TDD order**: for each acceptance pin, commit a failing test quoting the pin verbatim in a comment, then the implementation. Small atomic Conventional Commits (`test(fs): pin ... (HM-04 A1)`, `feat(fs): ...`).
5. Implement trait/impl, wiring, public API, rustdoc, runnable example, benches (if a budget exists), registry entries.
6. Run `cargo xtask gates` (G0-G7 and any later gate that exists). Never merge red.
7. Update the milestone file: `status`, check off nothing silently — append one line to **Progress log** (date, slice, PR, notes). Do not edit other milestone files or this ROADMAP except for the docs milestones that own them.
8. PR body: summary, acceptance-pin checklist with test names, gate output, benchmark numbers recorded, **Drift** section (plan vs code differences), upstream-gap notes (peregrine or Apple), follow-ups.

## C.2 Eligibility and ordering rules

IDs are execution order. A milestone is eligible when all dependencies are done in code. Two milestones touching the same crate are never worked in parallel. `missing` is preferred over `partial`. Never invent milestones, crates, features or commands; propose them in the PR body as drift.

## C.3 Conventions

- Conventional Commits; scopes are crate names without the `hbr-` prefix.
- Diagnostic codes: append to the registry inside your crate's block; never renumber or reuse; every error enum implements `diagnostic()`; remediation text starts with a lowercase verb and never contains absolute paths.
- Tests: T1/T2 mandatory; T3/T4/T5 as `#[ignore]` + feature gates, never required for a session.
- Goldens update only with `HBR_UPDATE_GOLDENS=1`.
- No `#[allow]`, `#[expect]`, `cfg_attr(allow)` outside `[lints.clippy]` with a rationale comment. No first-party `unsafe`.
- Third-party dependencies: only the approved list plus those a milestone names; every addition is justified in the PR body and passes `cargo deny`.
- Never use wall-clock, absolute paths, hostnames or usernames in anything keyed or cached.

## C.4 Slicing

Size S fits one session. M/L/XL milestones are sliced into `a/b/c...` along acceptance pins (each slice leaves the tree green and shippable). Record slices in the Progress log. If a slice reveals the milestone is larger than its size label, stop and report in the PR body rather than skipping pins.

## C.5 Standard Definition of Done

Gates green; every acceptance pin has a test quoting it; rustdoc on all public items (`-D warnings`); a runnable example (where the milestone names one); benches for budgets; registry updated; JSON/schema changes are additive and versioned; milestone Progress log updated; PR Drift section present; no TODO/`todo!()` for future milestones.

## C.6 Research spike protocol

One session, time-boxed. Deliverables: `docs/adr/NNNN-<topic>.md` with question, method, evidence, decision (go / no-go / defer), consequences; recorded fixtures under `fixtures/`; no production code. If no-go, mark the dependent scope closed in the milestone's Progress log and keep the remaining pins.

## C.7 Hardware- or credential-gated work

Complete everything provable under T2 first and mark the milestone `status: partial` with the exact T3/T4/T5 pins still open. Never fake a real-tool result; recorded fixtures must carry tool version stamps.

## C.8 Drift and decision records

The plan changes only through a docs milestone or an ADR merged by a human. When code and plan disagree, report in the PR **Drift** section; do not silently reconcile. Append-only contracts: diagnostic registry, journal/event schema, manifest schema, CLI surface, JSON schemas once frozen.

## C.9 Stop conditions

Stop and report (do not guess) when: a pin is untestable as written; two pins conflict; a dependency is missing in code; a spike returns no-go; an upstream (peregrine/Apple) behavior contradicts the plan; the milestone needs a crate or dependency not named. Prefer a precise question in the PR body over speculative code.

## C.10 Milestone file format

Each `milestones/HM-NN.md` starts with YAML front matter (`id, key, title, release, kind, size, status, lane, depends_on, crates, tiers`) followed by: Goal, Scope, Out of scope (FENCE), Acceptance pins (A1..An, quoted verbatim in tests), Deliverables, Performance, Risks and mitigations, Research spike (if any), Definition of done, Progress log. `xtask docs-check` (from HM-03) validates front matter against the index in B.2.

---

## Appendix A — Glossary

**Action**: unit of work with declared inputs/outputs. **ActionKey**: content-derived cache identity. **CAS**: content-addressed store. **Constructive trace / early cutoff**: dependents keyed by dependency output digests so unchanged outputs stop propagation. **Discovered inputs**: inputs learned after running (depfiles). **Oracle**: recorded output of the real Apple tool used as ground truth. **R0**: cross-checkout-root byte identity. **REAPI**: Remote Execution API. **BSP**: Build Server Protocol. **HBR-xxxx**: stable diagnostic code. **Ratchet**: checked-in file whose set of known gaps may only shrink.

## Appendix B — Sources consulted (2026-12-06)

- hobereau repository `elcoosp/hobereau` (code, `docs/ARCHITECTURE.md`, CI, history) and peregrine repository `elcoosp/peregrine` (v0.22.0 README, `docs/COMPAT.md`, performance roadmap, CHANGELOG).
- Swift Build open-sourcing: swift.org blog "The Next Chapter in Swift Build Technologies"; Swift forums "Evolving SwiftPM Builds with Swift Build" and "SwiftPM on Swift Build - October Update"; swift.org "What's new in Swift: March 2026"; The Register, 2026-09-17, on Swift 6.4 making Swift Build the default SwiftPM engine.
- Compilation caching: Swift forums "Pitch: Compilation Caching Support in SwiftPM", SE-0547 review thread (Aug 2026), "Compilation caching integration with toolchain-cas-plugin", "About Swift shared cache across machines", "Compile-cache key instability from non-deterministic macro plugin binaries"; Bitrise, Depot and Tuist documentation of Xcode 26 compilation caching.
- Build Server Protocol and SourceKit-LSP: Swift forums "Extending functionality of Build Server Protocol with SourceKit-LSP" and "SourceKit-LSP for other build systems"; community BSP servers (xcode-build-server, Bazel BSP).
- Items not independently verified and therefore routed to spikes: Notary/ASC upload endpoints, LLVM CAS remote-service wire protocol, `.car` format, devicectl/CoreDevice tunnels on Linux, REAPI BLAKE3 support, `originHash` algorithm, stapler ticket location, sandbox alternatives.

