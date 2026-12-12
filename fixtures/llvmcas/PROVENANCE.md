# Provenance — fixtures/llvmcas

`remarks.yaml` is a **representative** `-Rcache-compile-job` remark stream, NOT
a primary recording. The sandbox has no macOS toolchain, so hobereau cannot
record a real `swift-frontend -Rcache-compile-job` output here (ROADMAP C.7:
"Never fake a real-tool result; recorded fixtures must carry tool version
stamps"). This fixture stands in for the remark bytes the T2 parser suite
exercises on Linux; the real recording is the deferred T3 primary (ADR-0023).

- Constructed: 2026-12-12 (HM-61 spike S1) to mirror the LLVM remark YAML
  shape the SwiftPM compilation-caching pitch and the `swift-frontend` CAS
  work describe (`--- !<Passed>`/`--- !<Missed>` records over
  `Pass: cache-compile-job`, `DebugLoc: { File: '...' }`).
- Secondary sources (ROADMAP Appendix B, "Compilation caching"):
  - `https://forums.swift.org/t/pitch-compilation-caching-support-in-swiftpm/`
    (SE-0547 pitch — "dependency scanning computes a content-based cache key
    derived from its inputs (sources, compiler command lines, imported
    modules, etc.)"; "the LLVM on-disk CAS implementation will be used").
  - `https://github.com/swiftlang/swift-package-manager/pull/10246`
    (implementation PR — reviewer `cachemeifyoucan`: "set explicit module by
    default in caching"; requires `CLANG_ENABLE_PREFIX_MAPPING` /
    `SWIFT_ENABLE_PREFIX_MAPPING` for cross-root sharing).
  - `https://github.com/swiftlang/llvm-project/tree/next/llvm/include/llvm-c/CAS`
    (`PluginAPI_functions.h`, `PluginAPI_types.h` — the LLVM CAS plugin API
    the `-cas-plugin-path` flag loads).
- Tool version stamp: **none — this is a representative sample, not a
  recording from a pinned toolchain.** The real tool version stamp lands with
  the T3 macOS corpus recording (the `corpus`-feature-gated,
  `#[ignore]`d test that rides `.github/workflows/macos.yml`).
- The `File:` paths are repo-relative (`Sources/...`) — the prefix-mapped R0
  shape ADR-0019 / ADR-0023 require; no absolute host paths, no wall-clock.
- `cache_miss.yaml` is the same shape with a `--- !<Missed>` record, for the
  A3 miss-count pin.
