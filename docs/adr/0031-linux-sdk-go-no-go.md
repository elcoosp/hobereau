# ADR-0031 — S2: Linux hosts build against a user-supplied Apple SDK; go for the T2 capability with per-pair validation tiers (HM-101)

Status: accepted (HM-101 spike S2 — "Apple SDK on a Linux host"). HM-101's
spike line (`milestones/HM-101.md`): "Can a Linux swift.org toolchain plus
clang plus pgr build device binaries against a user-supplied Apple SDK
(swiftinterface compatibility, Swift/SDK version pairing)? Prior art: xtool,
osxcross." The spike protocol (ROADMAP C.6) and the A4 pin ("A go/no-go ADR
with the supported (Swift, SDK) matrix is recorded before implementation")
require this ADR to name the decision before production code starts.

## Question

Can hobereau build for Apple platforms from a Linux host using an SDK the
user supplies — `hobereau sdk import` of a `Xcode.xip`/SDK archive, a Linux
toolchain probe (swift.org toolchain, clang, lld, pgr), and a declared
(Swift, SDK) compatibility matrix — without bundling or redistributing any
Apple SDK, and what does the evidence actually support?

## Method and evidence

The sandbox has no macOS host and no Apple SDK, so this spike is **secondary
research** over public prior art plus the plan's own recorded evidence, with
every on-SDK claim tiered. Primary on-toolchain confirmation (a real
hello-world cross-compile against a real user-supplied SDK) is the T4 tier
the milestone defines ("A3 ... T4 with a user-supplied SDK; fake in T2") and
is explicitly deferred, never asserted. The evidence chain:

- **xtool** (`https://github.com/xtool-org/xtool`) is a cross-platform
  (Linux/WSL/macOS) tool that "replicates Xcode functionality with open
  standards" and builds a SwiftPM package into an iOS app; it ships a **Swift
  SDK for Darwin** "which allows you to build iOS Swift Packages on Linux"
  (swift.org forums thread
  `https://forums.swift.org/t/xtool-cross-platform-xcode-replacement-build-ios-apps-on-linux-and-more/79803`,
  May 2025). This demonstrates the load-bearing premise for Swift code:
  a Linux-hosted Swift toolchain can consume Apple-platform SDK material and
  produce runnable iOS artifacts, with the SDK itself supplied by the user
  and never redistributed by the tool.
- **osxcross** (the tpoechtrager project, named as prior art by the
  milestone scope) demonstrates the same premise for the C/clang layer:
  clang plus a user-supplied Apple SDK cross-compiles Mach-O on Linux. The
  Swift compiler on Linux drives clang for the C-layer targets, so the
  two premises compose.
- **lld** is the linker leg: LLVM's `ld64.lld` implements the Darwin linker
  driver, which is what every Linux-hosted Apple-target link uses. pgr
  (peregrine, the sibling linker) is hobereau's own link lane (HM-26/HM-59);
  on Linux it consumes the same SDK `.tbd` text-based stubs the probe already
  parses (HM-17's SDK model, `crates/hbr-toolchain/src/sdk.rs`).
- **SwiftPM cross-compilation is a supported Swift surface** since SE-0387
  ("Swift SDKs"), which is the mechanism xtool's Darwin Swift SDK rides;
  hobereau's own lanes lower through `hbr-compile`/`hbr-link` (HM-67's
  multi-platform compile plans, `crates/hbr-compile/src/lib.rs`) rather than
  shelling out to SwiftPM, so hobereau needs the *component* premises above
  (swiftc on Linux + clang + Mach-O linker + SDK), all demonstrated by the
  prior art, not the SwiftPM layer.
- **Known gaps carried into the matrix as open rows**: absolute-path leakage
  into some artifacts, module-cache mismatch across machines, and
  macro-plugin key instability (ROADMAP Part A "The landscape changed"):
  these are recorded, they gate nothing in this milestone, and the T4 tier
  re-verifies them on real hardware before any device claim.

The legal fence is structural, not advisory: the scope line already reads
"user-supplied SDK ... no redistribution features" and the FENCE line reads
"No SDK bundling or distribution. Implementing any of these early is a
defect." The importer therefore fingerprints and extracts in place under the
user's own cache root and never copies SDK content into the repository,
fixtures use synthetic archives, and no `sdk export` surface exists (A1
encodes the negative half).

## Decision

**GO**, tiered per (Swift, SDK) pair. hobereau implements the T2 capability
(import, Linux host probe, compatibility check, fake-driver cross-compile)
and records the matrix below; rows marked `T4-required` make no real-device
claim until the hardware tier passes on that pair.

### Supported (Swift, SDK) matrix

| Swift toolchain (Linux host) | SDK (user-supplied) | Status | Evidence tier |
|---|---|---|---|
| swift.org Linux toolchain 6.x (Darwin Swift SDK) | iOS SDK out of a user-supplied `Xcode.xip`/`Xcode.app` | go — demonstrated by xtool | prior art (public) |
| swift.org Linux toolchain 6.x + clang + `ld64.lld`/pgr | macOS SDK out of a user-supplied `Xcode.xip`/`Xcode.app` | go — premise demonstrated (osxcross); per-version pairing `T4-required` | prior art + T4 |
| swift.org Linux toolchain 6.x | iPhoneOS device target, user-supplied SDK | go for build; deploy/run is out of this milestone's scope (HM-88 owns devices) | plan lane assignment |
| any Swift < 6.x, or an SDK older than the Xcode that shipped it | any | unsupported — typed refusal (`HBR-2606`), never a best-effort guess | conservative default |
| any Swift 6.x pair | any SDK, real-device run | `T4-required` (the known-gaps list above re-verifies on hardware) | deferred, not claimed |

The matrix is a *ratchet in spirit*: rows may only move downward (go →
unsupported) with evidence, and unsupported rows may open with a recorded
pass (the same culture as the R0 gate and the oracle ratchets).

## Consequences

- `hbr-sdk` is created (workspace member) with the import pipeline
  (xar/pbzx/cpio decode in first-party Rust) and the fingerprinted cache
  layout; `hbr-toolchain` gains the Linux host probe and the doctor
  compatibility check (the HBR-03xx block). New diagnostics land in the
  `HBR-26xx` block allocated by the milestone front matter.
- The CLI gains the `sdk import` verb only; there is no `sdk export`, no
  `sdk list` remote feature, no download or redistribution path.
- The importer is content-addressed: the destination directory is named by
  the archive's content digest, so the same archive imports once and a
  re-import is a no-op returning the recorded report (the fingerprint IS the
  identity, matching P4 "disk is the source of truth").
- T4 runs (real SDK, real cross-compile) are `#[ignore]`d feature-gated
  tests riding CI with hardware, exactly like the T3 macOS lanes; the T2
  tier drives the same pipeline over synthetic fixtures built with the real
  encoders, so the only difference at T4 is the input bytes.
