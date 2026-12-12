# ADR-0023 — S1: LLVM-CAS compile caching rides the explicit-module graph; the capability probe gates on toolchain support AND explicit modules (HM-61)

Status: accepted (HM-61 spike S1 — "LLVM CAS compile caching"). HM-61's spike
line (`milestones/HM-61.md`): "Confirm compiler flags (`-cache-compile-job`,
`-cas-path`, `-cas-plugin-path`, `-Rcache-compile-job`), the explicit-modules
requirement, path-prefix portability, and macro-plugin key stability on the
current toolchain." The spike protocol (ROADMAP C.6) requires this ADR to name
the decision before production code starts.

## Question

How does hobereau use the compilers' own CAS-based compile caching for
file-granular hits inside module-granular actions, without faking a real
toolchain result and without breaking the R0 (cross-checkout-root byte
identity) contract — and what is the smallest honest noun the first slice
lands?

## Method and evidence

The sandbox has no macOS toolchain, so this spike is **secondary research**
over the public sources ROADMAP Appendix B names for "Compilation caching".
Primary on-toolchain confirmation (running `swift-frontend -help` against the
pinned toolchain, recording a real `-Rcache-compile-job` remark stream) is the
T3 follow-up this ADR explicitly defers (C.7: complete everything provable
under T2 first, record the rest). The evidence chain:

- The Swift evolution pitch "Compilation Caching Support in SwiftPM"
  (`https://forums.swift.org/t/pitch-compilation-caching-support-in-swiftpm/`,
  referenced in ROADMAP Appendix B) describes the user-facing SwiftPM layer:
  SwiftPM gains `--enable-build-caching`, `--build-cache-path`,
  `--build-cache-plugin-path` and `--build-cache-remote-service-path`; "the
  LLVM on-disk CAS implementation will be used" when no plugin is specified;
  "dependency scanning computes a content-based cache key derived from its
  inputs (sources, compiler command lines, imported modules, etc.)". The
  implementation PR `https://github.com/swiftlang/swift-package-manager/pull/10246`
  maps those to Swift Build settings (`COMPILATION_CACHE_PLUGIN_PATH`,
  `COMPILATION_CACHE_REMOTE_SERVICE_PATH`) which the build system lowers to
  the compiler/frontend CAS flags.
- The compiler/frontend flags the milestone scope names
  (`-cache-compile-job`, `-cas-path`, `-cas-plugin-path`,
  `-Rcache-compile-job`) are the swift-frontend/clang layer those Swift Build
  settings lower to; the LLVM CAS plugin API they ride lives at
  `https://github.com/swiftlang/llvm-project/tree/next/llvm/include/llvm-c/CAS`
  (`PluginAPI_functions.h`, `PluginAPI_types.h`). The flag-level confirmation
  on a real toolchain is the deferred T3 primary (the `corpus`-feature-gated,
  `#[ignore]`d test that rides `.github/workflows/macos.yml`).
- **The explicit-modules requirement is confirmed by the reviewer link**, not
  assumed: on PR #10246 the reviewer `cachemeifyoucan` wrote "I don't mind
  just set explicit module by default in caching so there won't be a
  dependency on swift-build change" — i.e. compilation caching rides the
  dependency-scanned, content-keyed **explicit module graph** (HM-42's
  `module_actions` / `target_module_inputs` seam), because the per-file cache
  key is derived from the scanned module inputs. Implicit modules cannot be
  content-keyed this way, so caching is gated on explicit modules being on.
- **Path-prefix portability** is confirmed by the same PR requiring
  `CLANG_ENABLE_PREFIX_MAPPING` / `SWIFT_ENABLE_PREFIX_MAPPING` for the cache
  to be shareable across checkout roots — exactly hobereau's R0 contract
  (`-file-prefix-map=<root>=@repo`, `-debug-prefix-map=<root>=@repo`,
  ADR-0019). Cross-root sharing is A4 (T3).
- **Macro-plugin key stability** is ADR-0019's settled decision: hobereau
  keys macro identity (the action key), never the plugin binary's bytes, so
  the `LC_UUID`/ad-hoc-signature drift the Swift forums thread reports cannot
  poison compile-cache keys. HM-61 inherits that; no new macro work here.

## Decision

**Go** — proceed with the HM-61 design, sliced vertically. The first slice
(A1) lands the **capability probe**, the decision noun the whole feature
gates on; the second slice (A3) lands the **remark parser**, the observability
noun that turns compiler remarks into journaled per-file hit/miss events.

1. **The capability probe gates on BOTH toolchain support AND explicit
   modules.** A1: "Capability probe enables caching only when the toolchain
   supports it and explicit modules are on; otherwise a journaled reason
   explains why not." The probe (`crates/hbr-compile/src/compile_cache.rs`)
   is a pure decision function over a `CompileCacheProbeInput` (the typed
   toolchain capability `CompileCacheCaps`, the plan's `explicit_modules`
   flag, the cache root and the toolchain fingerprint); it returns
   `CompileCacheVerdict::Enable { cas_path }` only when
   `caps.supported && explicit_modules`, else `Disable { reason }` where
   `CompileCacheReason::as_reason()` is the lowercase-verb, no-absolute-path
   `Event::Fallback` string (the §8 convention, mirroring HM-60's
   `FastPathReason`). The `<cache>/llvmcas/<toolchain-fp>` path is the layout
   ROADMAP §"Global cache layout" and `docs/ARCHITECTURE.md` already name.
2. **The toolchain-capability consultation is an injectable probe closure**
   (`CompileCacheProbeFn = Arc<dyn Fn(&str) -> CompileCacheCaps + Send +
   Sync>`), the same pattern `hbr-fs::VolumeCache`/`ProbeFn` established
   (HM-05): the real probe consults the toolchain; tests inject a closure
   returning known caps. The **default probe is honest default-off**
   (`CompileCacheCaps { supported: false }`) — without a real toolchain
   consultation hobereau never *claims* support it did not verify; the real
   on-toolchain probe is the deferred T3 `corpus`-feature-gated seam. This is
   the "simulation is gate evidence attached to a real noun" posture: the
   probe noun is real, the FakeDriver/injected closure is its T2 evidence.
3. **The remark parser (A3) turns `-Rcache-compile-job` remarks into
   journaled per-file hit/miss.** LLVM remarks are the
   `--- !<Passed>`/`--- !<Missed>` YAML records over `Pass: cache-compile-job`
   with a `DebugLoc: { File: '...' }`; the parser extracts the per-file
   verdict and the wiring emits the existing `Event::CacheHit` /
   `Event::CacheMiss` (tier `"llvm-cas"`) — no new event variant. The remark
   fixture under `fixtures/llvmcas/` is a representative sample
   (PROVENANCE.md carries its secondary-source provenance and the
   "not a primary recording" honesty note C.7 requires).
4. **The action cache stays authoritative** (HM-61 FENCE). The compiler CAS
   is a file-granular hit *inside* a module-granular action; hobereau's
   `ActionKey`/`ActionCache` (HM-10) remains the constructive-trace root. A
   compile-cache hit short-circuits the frontend invocation, not the action.
5. **Macro-plugin keys inherit ADR-0019 unchanged** — no binary hashing, so
   the forums-reported key instability does not reach HM-61.
6. **Cross-root sharing (A4) and byte-identical sampled verify (A2) are later
   slices / T3** — A2 needs the real cache write/read plumbed through the
   action; A4 is the T3 macOS-only cross-root trace. Neither is in this
   session's slices.

## Consequences

- HM-61 slice a (A1) and slice b (A3) are T2-provable on Linux: the probe is
  a pure decision over injected caps; the remark parser is a pure parser over
  a recorded fixture. Both exercise real seams (the `ToolDriver`/toolchain
  capability consultation, the `EventSink` journal).
- The capability probe is the gate every later HM-61 slice (and HM-62's
  `hbr-casproxy`) consults before touching the compiler CAS — a `Disable`
  verdict is the journaled reason the full compile runs instead.
- The deferred T3 primary (real `swift-frontend -cache-compile-job` on the
  pinned toolchain, real remark stream, real cross-root A4) rides the
  `corpus` feature + `.github/workflows/macos.yml`, `#[ignore]`d, never a
  session gate — recorded here, not silently reconciled.
- One new diagnostic: `HBR-0629 compile_cache_unavailable` for the
  requested-but-refused case (the pipeline demands caching, the probe says
  `Disable`); the normal disable path is the soft `Event::Fallback` reason,
  not a diagnostic — mirroring HM-60's split (`HBR-0628` hard refusal vs.
  `FastPathReason` soft fallback).
