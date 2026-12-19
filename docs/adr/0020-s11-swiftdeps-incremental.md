# ADR-0020 — S11: hobereau delegates Swift file-granular incremental to swift-driver and does not parse `.swiftdeps` (HM-46)

Status: accepted (HM-46 spike S11 — "Swift incremental dependency data"). The
milestone's spike line: "Format and stability of .swiftdeps and swift-driver
incremental state; delegate vs orchestrate. Output: go/no-go ADR." The spike
protocol (ROADMAP C.6) requires this ADR to name the decision before
production code starts. Recorded fixture: `fixtures/swiftdeps/` (see its
PROVENANCE.md).

## Question

Can hobereau orchestrate file-granular Swift rebuilds itself — reading the
per-source `.swiftdeps` files from the prior build, computing the cascade,
and scheduling `swift-frontend -primary-file` jobs (the `primary-files`
mode of HM-46's `compile.swift.incremental` setting) — or must it delegate
the per-file decision to swift-driver (`-incremental` with a hermetic state
dir, the `driver` mode)?

## Method and evidence

Read the upstream documents and the swift-driver reader source; fetch one
real recorded `.swiftdeps` container and inspect its bytes
(`fixtures/swiftdeps/main.swiftdeps`, sha256
`4de36622535b453a47dadf278d705b4c804eeeb1ee8b073f9eeda96a32126084`).

1. **The format is officially unsupported.** swift's `docs/Driver.md` says,
   verbatim: "The format of the `swiftdeps` files used to track cross-file
   dependencies should be considered fragile and opaque; it is not
   guaranteed to remain stable across compiler versions." The same document
   states the delegation contract twice: "Performing an incremental build is
   easy; just pass `-incremental` and be sure to put `swift-dependencies`
   entries in your output file map", and "Only the `frontend` tasks are
   considered skippable; module-merging and linking always occurs."

2. **There is no task-report API to orchestrate against.** The same
   `docs/Driver.md`: "Currently Swift does not provide any way to report
   tasks to be compiled out to some other build system." An orchestrator
   would have to reconstruct the driver's whole cascade decision from the
   containers alone, with no oracle for its own reader except divergence.

3. **The container is binary, versioned, and churns.** The recorded fixture
   begins with the magic bytes `DEPS` followed by an LLVM-bitstream-style
   record stream, not text. swift-driver's reader
   (`Sources/SwiftDriver/IncrementalCompilation/SourceFileDependencyGraph.swift`)
   parses `majorVersion` / `minorVersion` / `compilerVersionString` records
   and enumerates fourteen malformed-container failure modes (`badMagic`,
   `noRecordBlock`, `unknownRecord`, `unknownKind`, …); its own doc comment
   warns: "if the serialization format changes, it will be necessary to
   regenerate the `swiftdeps` files in `TestInputs/SampleSwiftDeps`" — the
   upstream project regenerates its recorded fixtures every time the format
   moves. A first-party reader would carry that churn permanently, and
   every drift lands as a silent full-rebuild or, worse, a missed cascade.

4. **The container embeds recording-host state.** The fixture's bytes carry
   absolute paths of the recording host
   (`/Volumes/AS/repos/swift-driver/...`) and the driver maintains a path
   "reverser" to undo them
   (`IncrementalDependencyAndInputSetup.swift`: "Prefix mapping from the
   driver, used to reverse-map paths in .swiftdeps"). Graph-derived keys
   would leak host paths into preimages — exactly what ROADMAP C.3 forbids
   ("never use wall-clock, absolute paths, hostnames or usernames in
   anything keyed or cached") — unless hobereau reimplements the
   reverse-mapping too.

5. **The cross-file model is provides/depends over four kinds** (`top-level`,
   `nominal`, `member`, `dynamic-lookup`, swift `docs/DependencyAnalysis.md`),
   with the explicit caveat that the compiler currently folds `nominal` into
   `member` dependencies — model drift another first-party reader would
   have to track.

## Decision

**Delegate: GO. Orchestrate from parsed `.swiftdeps`: NO-GO.**

- `compile.swift.incremental = driver` is the shipped mode: the module's
  single driver invocation gains `-incremental`; the per-source
  `.swiftdeps` files the output file map already names
  (`build/<module>/<stem>.swiftdeps`) become declared outputs captured to
  the CAS payload, so the state dir is durable content and the per-file
  digest delta between builds is observable without reading the graph.
- hobereau verifies only the **container stamp** of prior state files (the
  `DEPS` magic, an existence-and-readability check); everything beyond the
  stamp — version records, the graph, the cascade — belongs to
  swift-driver. This is the fallback trigger A3 needs, not a format reader.
- `compile.swift.incremental = primary-files` is **refused with a typed
  diagnostic** (`HBR-0624` naming ADR-0020 and the delegate workaround) —
  never silently accepted and never silently downgraded (P2).
- `driver` mode composes with the existing compilation-mode catalog as the
  upstream document prescribes: `-incremental` "don't mix with whole-module
  builds" (`docs/Driver.md`), so a whole-module job plans WITHOUT
  `-incremental` and journals the fallback (`HBR-0626`, `Event::Fallback`)
  instead of emitting a flag pair the driver would ignore or contradict.

## Consequences

- A1's "at most that file's frontend job plus files the dependency graph
  names" bound is delegated to swiftc: hobereau schedules exactly one
  driver job per module (no `-primary-file` tokens — asserted by pin) and
  the named-cascade decision happens inside the tool the delegation trusts.
  The T2 evidence hobereau can and does produce: the state-dir plumbing
  (recorded-fixture bytes flow into the precheck, the argv, and the CAS
  capture) and the per-file digest-delta measure over captured outputs.
  The real-swiftc cascade bound stays a macOS T3 observation and is
  reported not-run, per ROADMAP C.7 honesty.
- A2 (equivalence) is provable at T2 without the graph: incremental and
  clean captures of the same post-edit sources must decode to identical
  per-entry digests through the real CAS payload seam.
- A3 (fallback on graph-read failure) is grounded in the container-stamp
  precheck: an existing prior state file that fails to read or fails the
  `DEPS` magic check downgrades the plan to a full-module rebuild and
  journals the reason (`HBR-0625`).
- Re-opening `primary-files` requires an upstream stability commitment or a
  task-report API (a new ADR); the scope closure rides this ADR and the
  HM-46 Progress log, per ROADMAP C.6/C.9 — the milestone file's Goal,
  Scope and Acceptance text is not edited.
