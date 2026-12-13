# ADR-0025 — S12: the Metal toolchain availability probe is a scripted `metal --version` through the ToolDriver seam, and the missing-component fix is `xcodebuild -downloadComponent metalToolchain` (HM-76)

Status: accepted (HM-76 spike S12). HM-76's scope names the spike: "Doctor
check for the Metal toolchain component (spike S12: Xcode 26 ships it as a
downloadable component); Linux typed rejection", and the spike protocol
(ROADMAP C.6) requires this ADR to name the decision before production code
starts.

## Question

How does Xcode 26 distribute the Metal toolchain (the `metal` compiler and
its friends), and what does a hobereau doctor check probe so that a missing
component surfaces as a doctor failure with the fix command — not a crash
and not a silently skipped shader compile?

## Method and evidence

Web evidence, gathered 2026-12-13 (no macOS host was available for a live
probe; the recorded fixtures ride the macOS CI `corpus` lane per C.7 and
the ADR's consequences section):

- Apple, "Downloading and installing additional Xcode components"
  (developer.apple.com/documentation/xcode/downloading-and-installing-additional-xcode-components):
  since Xcode 26 the Metal toolchain is a separately downloadable component;
  the documented install command is
  `xcodebuild -downloadComponent metalToolchain` (the page also documents
  exporting the downloaded component with `-exportPath` for offline
  installs).
- GitHub `actions/runner-images` issue 13080 ("Xcode 26 Metal toolchain
  missing", 2025-09-24): CI images ship without the component and builds
  fail until it is installed; the component download is roughly 700 MB.
- Stack Overflow 79660070 ("Xcode 26 Metal compiler error MetalToolChain"):
  with the component missing, builds report
  `cannot execute tool 'metal' due to missing … MetalToolchain` — the
  failure surfaces as a tool-resolution failure, i.e. a `metal` invocation
  that cannot spawn or exits non-zero, not as a distinctive structured
  document.
- openradar FB20390263: the component mounts per-user (x86-64) or inside
  Xcode.app — the `metal` binary is resolvable through the developer-dir
  environment either way, so a PATH/`DEVELOPER_DIR`-driven probe covers both
  layouts.
- Apple TN3133 "Packaging a Metal renderer": Swift Package Manager compiles
  Metal source to a `.metallib` and stores it in the target's resource
  bundle (HM-76 A3's documented behavior).
- Apple's documented precompile pipeline ("Building a shader library by
  precompiling source files") and its community documentation (dpogue.ca,
  "Teaching CMake to Compile Apple Metal Shaders"): `metal` compiles
  `.metal` → `.air` and — as Xcode itself drives it — links `.air` inputs
  directly into a `.metallib` ("Xcode just uses metal as an LLVM frontend
  to do both steps"); the `metal-ar`/`metallib` tools exist for the
  three-step archive route, which Xcode does not use for the default
  library. `-gline-tables-only` / `-frecord-sources` (MetalCompilerPlugin
  README), `-ffast-math` (Metal Shading Language Specification) and
  `-fcikernel` / `-cikernel` (Core Image kernel compile/link) are the
  documented flags behind the MTL_* settings mapping.

## Decision

Go, with a two-surface design:

1. **Doctor check (`metal`, `hbr-toolchain`)**: one scripted
   `metal --version` invocation through the [`ToolDriver`] seam. Exit 0 is
   "ok" with the first stdout line as the note. A spawn failure or non-zero
   exit fails the check with the new `HBR-0315` diagnostic whose
   remediation carries the documented fix command
   `xcodebuild -downloadComponent metalToolchain`. The probe is data, not a
   host fact: the driver seam keeps every verdict reproducible on Linux
   with the scripted fakes (the HM-17 check convention).
2. **Build-side typed rejection (`hbr-resources`)**: the Metal delegation
   refuses typed (`HBR-1327`) when the tool cannot be spawned — the same
   fail-closed convention as actool (`HBR-1318`) and ibtool (`HBR-1323`) —
   so a missing component is a build diagnostic naming macOS and remote
   execution, never a crash (HM-76 A2's "build diagnostic" half).

The doctor check lives in `hbr-toolchain` (the doctor surface is owned
there since HM-17 and `hbr-resources` depends on `hbr-toolchain`, so the
dependency direction forbids the reverse); the plan's `crates:` field for
HM-76 names `hbr-resources` only, and the cross-crate wiring is reported as
drift, per C.8.

## Consequences

- The doctor check list grows from nine to ten entries; the HM-17 JSON
  golden gains one additive entry (schema stays `hbr-doctor-report/v1`,
  C.5 "additive and versioned") and the scripted doctor fakes gain a
  `metal --version` step.
- The argv shapes (`metal -c -MMD …` compile to `.air`, `metal` link to
  `default.metallib`, the MTL_* settings mapping) are the documented model,
  golden-pinned by the HM-76 T2 suite; the T3 oracle comparison against the
  real tool is the macOS CI `corpus` lane and is explicitly not-run on the
  Linux session host (C.7 — nothing hardware-gated is marked done).
- Recorded fixtures under `fixtures/` (tool-version stamped) land with the
  macOS recording job, the same external action that unblocks HM-74.
