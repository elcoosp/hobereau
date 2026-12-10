# Provenance — fixtures/swiftdeps

`main.swiftdeps` is a **recorded** `.swiftdeps` file produced by a real
swift-driver incremental build. It is the upstream test fixture from the
swift-driver repository, checked in unchanged so hobereau's T2 suites can
exercise the real container bytes on Linux (the sandbox has no macOS
toolchain; the file stands in for the per-source state the driver writes
beside each object).

- Source: `https://raw.githubusercontent.com/swiftlang/swift-driver/main/TestInputs/SampleSwiftDeps/main.swiftdeps`
  (repository `swiftlang/swift-driver`, branch `main`, path
  `TestInputs/SampleSwiftDeps/main.swiftdeps`).
- Fetched: 2026-12-10 (HM-46 spike S11).
- Size / SHA-256: 29128 bytes /
  `4de36622535b453a47dadf278d705b4c804eeeb1ee8b073f9eeda96a32126084`.
- Container stamp (read by `hbr-compile`'s state precheck, nothing more):
  magic bytes `DEPS` at offset 0; the container carries the tool version
  record `Apple Swift version 5.5 (swiftlang-1300.0.24.7 clang-1300.0.23.1)`
  — the tool version stamp ROADMAP C.7 requires recorded fixtures to carry.
- The bytes embed absolute build paths of the recording host
  (`/Volumes/AS/repos/swift-driver/...`) and `Type@digest` dependency
  entries. They are data for the container-stamp test only; hobereau never
  interprets the graph (ADR-0020).
