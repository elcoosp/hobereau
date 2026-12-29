# Changelog

All notable changes to hobereau are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The workspace version is `0.1.0` (`[workspace.package] version` in `Cargo.toml`)
and no release tag exists yet. This entry summarises the v0.1 "Hermetic Hello"
milestone set (HM-01..HM-33) that [`docs/release-checklist.md`](docs/release-checklist.md)
names for the first tag, derived from the Conventional Commits history and the
milestone records. Later roadmap work is present on `main` but is not released.

## [Unreleased]

### Added

- Stable `HBR-xxxx` diagnostic codes, typed diagnostics and human/JSON rendering
  (`hbr-diag`, HM-01, HM-06).
- Hermetic filesystem layer: `PathToken`, the `Digest` newtype, a racy-safe
  persistent `StatCache`, atomic writes, in-process reflink copy and streaming
  sorted walks (`hbr-fs`, HM-02, HM-04, HM-05).
- The single process-spawn seam: `ToolDriver`, `RealDriver` with process groups
  and timeouts, the `EnvPolicy` whitelist and `RecordingDriver` (`hbr-exec`,
  HM-07).
- Deterministic Mach-O/plist/pbxproj fixture builders, `FakeDriver` and the
  golden harness (`hbr-fixtures`, HM-08).
- Content-addressed store with BLAKE3 keys, the domain-separated `ActionKey v1`
  canonical encoding, blob store, action cache, clone-out, mark-sweep GC and
  verify (`hbr-cas`, HM-09, HM-10).
- Versioned event model, NDJSON journal, redactor and Perfetto export
  (`hbr-events`, HM-11).
- Action trait, DAG validation and deterministic plan dump, the scheduler with
  cache short-circuit, cancellation and jobserver, two-level keys with discovered
  inputs, early cutoff, persistent state and rebuild reasons (`hbr-graph`,
  HM-12..HM-15).
- Xcode/CLT probe, toolchain and SDK fingerprints, the SDK model and the
  `doctor` report (`hbr-toolchain`, HM-16, HM-17).
- Canonical build IR (`Workspace`/`Project`/`Target`), the build-settings stack
  and expansion, and layered configuration from `hobereau.toml`
  (`hbr-model`, HM-18..HM-20).
- `SwiftPM` manifest parser with `dump-package` fallback, `Package.resolved`
  pins, fetch and lock policy, and lowering into the model (`hbr-swiftpm`,
  HM-21..HM-23).
- `clang` and `swiftc` compile action factories, `.d` normalization and the
  explicit-module scan graph (`hbr-compile`, HM-24, HM-25).
- Linker trait with typed flags, `Ld64Linker`, `PeregrineLinker` over the `pgr`
  CLI with journaled fallbacks and double-link verify, deterministic BSD
  archives and fat containers (`hbr-link`, HM-26..HM-28).
- Deterministic `.app` assembly: `Info.plist` synthesis/merge, reflink-preferred
  resource copies and the sorted-walk bundle state digest (`hbr-bundle`, HM-29).
- The `hobereau` binary: `doctor | plan | build | clean | cache | verify | why |
  graph | diff | explain`, the A.11 exit codes and one-final-JSON contract
  (`hbr-cli`, HM-30, HM-31).
- The `--version --json` release metadata report carrying the crate version, the
  baked git sha and the schema versions (`hbr-cli`, HM-32).
- Release engineering: the four-target release workflow with locked, remapped,
  `SOURCE_DATE_EPOCH`-pinned builds, `SHA256SUMS`, the deterministic CycloneDX
  1.5 SBOM, build-provenance attestations, the checksum-gating installer
  (`install.sh`), the double-build reproducibility check and the Homebrew tap
  template (`xtask`, `.github/workflows/release.yml`, `packaging/`, HM-32).
- The macOS CI job for the pinned corpus and T3 tier (HM-33).

### Fixed

- The plist multi-byte whitespace panic found by the `hbr-bundle` fuzz target
  (`crates/hbr-bundle/src/plist.rs`, pinned by `plist_utf8.rs`).

### Performance

Recorded numbers from [`docs/CLAIMS.md`](docs/CLAIMS.md) (medians on the
session-51 Linux x86_64 sandbox, rustc 1.99.1, sample_size 10):

- CAS pack append of 100k small blobs: 268 ms vs 30.3 s for the loose store
  (113x); pack random-access read: 235 ms vs 525 ms (2.2x)
  (`crates/hbr-cas/benches/pack.rs`, ledger rows `cas-pack-append-100k-wall-ms`,
  `cas-loose-put-100k-wall-ms`, `cas-pack-get-100k-wall-ms`,
  `cas-loose-get-100k-wall-ms`, `cas-pack-vs-loose-append-speedup`,
  `cas-pack-vs-loose-get-speedup`).
- Daemon no-change fast path: 504 ns warm daemon hit, 84.8 us cold CLI hit
  (`crates/hbr-daemon/benches/noop.rs`, ledger rows `noop-warm-daemon-hit-wall-ns`,
  `noop-cold-cli-hit-wall-ns`).
- Head-to-head build scenarios (median of 5 interleaved runs,
  `bench/compare/run_matrix.py`): body-edit 0.57 s vs `swift` 0.86 s and
  `xcodebuild` 2.78 s; clean 12.36 s vs 10.55 s vs 15.47 s; interface-edit
  0.73 s vs 1.06 s vs 3.40 s; link-only 0.03 s vs 0.71 s vs 1.64 s; no-op
  0.03 s vs 0.78 s vs 2.71 s.

### Documentation

- Architecture v2 (`docs/ARCHITECTURE.md`), the roadmap and milestone files, and
  the diagnostic registry (`crates/hbr-diag/registry.toml`).
