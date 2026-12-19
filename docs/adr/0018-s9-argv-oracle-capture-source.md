# ADR-0018 — S9: the argv-oracle capture source is the llbuild build manifest inside the build description bundle (HM-40)

Status: accepted (HM-40 spike S9, the HM-40 half). ADR-0016 covered S9's
settings-expansion half and deferred this one: "recorded `xcodebuild` outputs
require macOS hardware and belong to HM-39 … This ADR covers only the
source-of-truth question". HM-40's scope names the spike: "Capture method
chosen by spike: xcodebuild -dry-run output vs xcactivitylog vs
build-description data", and the spike protocol (ROADMAP C.6) requires this
ADR to name the decision before production code starts.

## Question

Which recorded artifact carries what `xcodebuild` (or Swift Build) actually
invokes per translation unit — full tool `argv`, TU-identifiable — in the
most stable, parseable form, for the HM-40 argv conformance oracle?

## Method and evidence

Read from `swiftlang/swift-build` (Apache-2.0, the open-sourced XCBuild /
Swift Build engine) at commit `74f596481b6ee6de2e0c836a8b59d23b5c9a7dfe`
(main, shallow clone, 2026-12-08). Files read:

- `Sources/SWBTaskExecution/BuildDescription.swift` — the persistable build
  description: "The current build file schema version … primarily is in the
  form of a build file suitable for use with llbuild's BuildSystem library".
  The manifest is written at `manifestPath` = `packagePath.join("manifest.json")`
  where `packagePath` = `dir.join("\(signature.asString).xcbuilddata")`
  (`bundleExtension = "xcbuilddata"`). The writer's own comment pins the
  grammar: "This is a YAML file that we are building piecemeal. See:
  https://github.com/apple/swift-llbuild/blob/main/docs/buildsystem.rst"
  (written JSON-encoded here). Subprocess commands serialize as
  `tool = "shell"` with `$0["args"] = commandLine` — the full tool argv —
  plus `description` (the human task label, e.g. the per-TU "CompileSwift
  normal arm64 …" line), `inputs`, `outputs`, `working-directory`,
  `deps`/`deps-style`. Command definitions are emitted sorted by key
  ("We sort this to ensure deterministic output").
- `Sources/SWBCore/BuildRequestContext.swift` — the `XCBuildData` directory
  is the on-disk cache "used to cache build descriptions for a particular
  workspace and request, the manifest, and the `build.db` database for
  llbuild" (under the build intermediates/OBJROOT, i.e. DerivedData).
- Web-verified (2026-12-09): SwiftPM's `XcodeBuildSystem.swift`
  (swiftlang/swift-package-manager, `Sources/XCBuildSupport`) passes a
  parameters JSON via `--buildParametersFile` and states "XCBuild does not
  provide a build plan" — the plan is not on stdout; it is exactly the
  build description the tool writes to disk.
- `XCLogParser` (MobileNativeFoundation) `docs/Xcactivitylog Format.md` +
  its `IDEActivityModel.swift`: the `.xcactivitylog` is gzip + SLF0,
  position-only class layouts recovered by class-dumping private
  `IDEFoundation`, UTF-16 string counting, and the format version drifts
  per Xcode release (SLF 10 → 11 at Xcode 15.3 adding
  `IDEActivityLogSectionAttachment`, → 12 at 26.2 adding an unknown field;
  even embedded JSON payloads changed at 26.4). Command invocations exist
  there (`IDEActivityLogCommandInvocationSection`) but the layout contract
  is versioned per Xcode release and undocumented.

## Decision

1. **The capture source is the llbuild build manifest** — the JSON-encoded
   llbuild build-system file inside the build description bundle
   (`<derived-data>/XCBuildData/<signature>.xcbuilddata/manifest.json`),
   read through the documented llbuild buildsystem grammar. Every
   `tool = "shell"` command's `args` array is the recorded tool argv;
   `-module-name` identifies the TU for compiler commands (falling back to
   the `description` label when a command carries none). HM-40's
   `hbr-exec` seam ingests exactly this shape
   (`hbr_exec::manifest::parse_llbuild_manifest`).
2. **The fallback source is the xcactivitylog** (SLF0
   `IDEActivityLogCommandInvocationSection`, XCLogParser-prior-art
   parsing) — kept two per HM-40's risk mitigation ("spike S-argv picks the
   most stable source, keep two"), but not ingested in phase 1: the SLF0
   layouts are position-only, undocumented and per-version drifted, while
   the llbuild grammar is public and stable. Ingesting it is additive when
   a consumer appears.
3. **`xcodebuild -dry-run` stdout is rejected**: the build plan is not
   printed (SwiftPM: "XCBuild does not provide a build plan"); the plan is
   the build description written to disk. A `-dry-run` capture run remains
   the *trigger* that makes XCBuild construct the build description bundle
   before the manifest is read; if a `-dry-run` run does not persist the
   bundle on a given Xcode, the macOS capture falls back to a full build
   (the capture command, not the source, changes).
4. The plain-SwiftPM shape (`.build/<config>.yaml`, the same llbuild
   grammar written by the llbuild driver) is named, not ingested: phase 1
   reads only the JSON form (no YAML dependency is approved in
   ARCHITECTURE §3; adding one is a docs-milestone decision).
5. The capture records the three Xcode stamps (version, build, SDK — the
   HM-39 A3 contract), the absolute roots seen (`repo`, `derived`, `sdk`)
   for path mapping, and the per-command argv verbatim. Normalization
   happens at diff time, never at capture time: the recording stays the
   raw evidence.

## Consequences

- HM-40's T2 tier can encode every acceptance pin on Linux over scripted
  fixtures shaped exactly like real manifests; the real capture executes
  only on the macOS job (the HM-39 precedent: the checked-in captures land
  when the macOS artifacts are committed; the Linux gate never passes
  vacuously over zero captures).
- The manifest's `args` arrays are absolute-path-shaped on macOS; the
  normalizer maps them through the recorded roots (`@repo`, `@derived`,
  `@sdk`), so no absolute host path enters a comparison or a checked-in
  fixture (the no-absolute-paths convention, C.3).
- If Swift Build moves the manifest (a new bundle layout), the capture
  fails closed — a manifest-shaped file with no `commands` section is an
  error, never an empty capture — and the fallback stays available without
  re-deciding (decision 2).
