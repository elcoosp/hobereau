# Ship iOS from Linux

hobereau ships an iOS app from a Linux host with no Mac in the loop: sources to a
validated, signed IPA through native engines only (HM-102). This guide is the
operator's map of that path — what the host needs, what each stage refuses, and
where the lane still ends.

> Plan pin, quoted verbatim from `milestones/HM-102.md`:
>
> **A2** "The Linux pipeline from sources to a validated, signed IPA runs with zero macOS processes when the app has no unsupported resources (T4)."

## What the host needs

- A Linux swift.org toolchain on `PATH` (`swiftc`). A swift.org toolchain carries no
  Darwin Swift overlays, so `import Foundation` cannot cross-compile for iOS from
  Linux: the app must be overlay-free (the fixture app
  `crates/hbr-cli/tests/fixtures/linux-ship/HelloShip` is the shape).
- A user-supplied Darwin Swift resource root in `HBR_SWIFT_RESOURCE_DIR` — an
  Xcode toolchain's `usr/lib/swift` directory (holding `iphoneos/layouts-arm64.yaml`
  and the `libswiftCompatibility*` shims), or an SE-0387 Swift SDK's Swift
  resources. The cross-compile plan threads it as `-resource-dir` together with
  `-use-ld=lld`; a missing or target-less root refuses `HBR-2609` before any tool
  runs.
- An upstream `ld64.lld` on `PATH` (for example the distro `lld` package: the
  Swift Linux toolchain's bundled `ld64.lld` refuses Darwin links). `swiftc`
  resolves it through `-use-ld=lld`.
- An imported iPhoneOS SDK: `hobereau sdk import <sdk>.xip` (HM-101). Apple's SDK
  cannot be redistributed, so hobereau never ships one and the T4 CI lane
  self-skips until a user supplies it.
- A (Swift version, SDK version) pair inside the go matrix of
  `docs/adr/0031-linux-sdk-go-no-go.md`.

> Observed on real hardware (2026-12-26, HM-102 progress log): a Linux swift.org
> 6.2.1 toolchain carries no Darwin Swift platform support files — the
> cross-compile reads `usr/lib/swift/iphoneos/layouts-arm64.yaml` (and the
> `libswiftCompatibility*` shims) from the toolchain, not the SDK — and
> `swiftc` links with GNU `ld` unless `lld` is selected.
>
> Resolved in the HM-101 Linux T4 slice (2026-12-27): with the user-supplied
> Darwin Swift resource root passed as `-resource-dir`, an upstream Ubuntu
> `lld` 18.1.3 `ld64.lld` selected with `-use-ld=lld`, Swift 6.2.1 and 6.3.3 on
> Ubuntu 24.04 arm64, and the iPhoneOS 26.4 SDK, the ignored T4 pin
> `hello_world_cross_compiles_with_the_real_toolchain` passes and lands a
> 64-bit arm64 Mach-O executable.

Check the host first:

```console
$ hobereau doctor --host linux
```

`--host linux` makes the doctor report `healthy: false` when the Linux lane's
requirements are missing — the imported SDK, the swift.org toolchain, the
supported pair — with the typed diagnostics (`HBR-0317` unsupported pair,
`HBR-0318` incomplete lane).

## The pipeline

The library seam is `hbr_cli::ship::run_linux_ship` (`crates/hbr-cli/src/ship.rs`);
the CLI surface is append-only (A.11) and carries no verb for the composed path yet
— see "What is not wired" below. One run is seven stages, each ending in an
observable result or a typed refusal, and nothing downstream runs after a refusal:

| Stage | What runs | Refusal |
| --- | --- | --- |
| 1. Census | the limits registry over the app's resources | `HBR-0912` names every unsupported resource and its remote-execution or native-engine option (A3) |
| 2. Source gate | exactly one Swift source | `HBR-0914` (a multi-file app is refused before any tool runs) |
| 3. Cross-compile | `swiftc` for `arm64-apple-ios` over the imported SDK | the HM-101 matrix gate (`HBR-2606`) before any tool, `HBR-2608` for a failing action |
| 4. Resources | the native engines (string catalog, privacy manifest) compile in process | typed per engine |
| 5. Bundle + seal | the flat `.app` assembles, `hbr_sign::reseal_flat` seals it in place | typed bundle and seal diagnostics |
| 6. IPA + preflight | the deterministic IPA, then the preflight over it | `HBR-0915` when an error-severity finding rides the IPA |
| 7. Upload | optional: an `hbr_dist::UploadBackend` (ASC API or Transporter) | typed per backend |

Around every stage sits the zero-macOS-process ledger: the `ToolDriver` the run
uses records every tool and refuses a macOS-only one (`codesign`, `actool`,
`ibtool`, `metal`, `momc`, `mapc`, `xcrun`, `xcodebuild`, …) before the process
spawns, with `HBR-0913` naming the tool. A successful run's ledger is exactly
`["swiftc"]`.

## Cross-host identity (A1)

> Plan pin, quoted verbatim:
>
> **A1** "For the fixture app the pre-signature binary digest from a Linux host equals the macOS host's (T4 comparison job)."

The report's `seal.pre_signature_digest` is the BLAKE3 hex over the executable
**before** the seal (taken from the assembled bundle just ahead of
`reseal_flat`, through `hbr_dist::identity::pre_signature_digest`) — the exact
image the seal covers on every host. (Stripping a sealed image is not a
byte-identical round-trip on an `ld64.lld`-shaped binary: the seal resizes
`__LINKEDIT`, and the strip restores its `vmsize` page-aligned where `lld` wrote
it equal to `filesize`.) `hbr_dist::identity::require_identity` compares a
Linux digest with a macOS reference: equal digests pass, a differing digest
refuses with `HBR-1530` (both digests in the message); an unreadable image
refuses with `HBR-1529`.

**Residual (observed 2026-12-27, re-diagnosed 2026-12-29, real hardware).** On
Docker `swift:6.3.3-noble` (Ubuntu 24.04 arm64, Rust 1.99.1, Swift 6.3.3
`swift-6.3.3-RELEASE`, Ubuntu LLD 18.1.3 `ld64.lld`, the iPhoneOS 26.4 SDK and
the Darwin Swift resource root) the fixture app ships end to end (A2 passes)
and its pre-signature digest is
`0d06a4a809cc6a552340f33171d1088bb88b9a8ae3bd2051b4f2dc6ce9b28cc8`; the macOS
reference (Xcode 26.4, Apple Swift 6.3 `swiftlang-6.3.0.123.5`, `ld64`) is
`c93486c60cb81e5991cd44805d70d76b275f2f04756eb7cbb90e84d894d09fc2`. They differ
— `HBR-1530` refuses the comparison — and the diagnosis is **linker lineage,
not a host-dependent input leaking into the digest**. Both images are 85,840
bytes:

- Compiler output is identical: the `swiftc -c` objects (module `HelloShip`)
  are 5,120 bytes and byte-identical except the 16-byte `__LLVM,__swift_modhash`
  section (the compiler build hash: `3fccf910…` vs `df3b6b7d…`); the object
  `__TEXT,__text` (672 bytes), `__cstring`, `__const` and `__compact_unwind`
  all hash equal.
- No host path leaks: rebuilding the same source from different source paths,
  cwds, work dirs and `-sdk` / `-resource-dir` spellings yields byte-identical
  images on each host, and neither binary contains a host path (`/tmp`,
  `/var/folders`, `/Users/…`, `/Applications`, the SDK or the resource root);
  the only embedded path is `/usr/lib/swift` (`LC_RPATH`) on both.
- The linker output differs: Apple `ld64` emits `LC_SOURCE_VERSION` and
  `ld64.lld` omits it (20 vs 19 load commands, 2456 vs 2440 bytes, with
  `LC_LOAD_DYLINKER` / `LC_UUID` / `LC_ENCRYPTION_INFO_64` / `LC_RPATH`
  reordered); `__TEXT,__unwind_info` is 392 bytes (`ld64`) vs 4188 bytes
  (`ld64.lld`); `__LINKEDIT.vmsize` is the 16 KiB-aligned 32768 on `ld64` vs
  `20304 == filesize` on `ld64.lld`; `__DATA` section order and the `__got` /
  `__la_symbol_ptr` sizes differ (80/504 vs 64/520); `LC_UUID`
  (content-derived) differs; and `__TEXT,__text` (same 13,696 bytes) differs in
  4,990 bytes of stub-call and branch fixups around the identical object code.
  The symbol table is identical (237 symbols).
- `LC_VERSION_MIN_IPHONEOS` is the same on both (version 7.0, sdk 26.4): the
  SDK version is not the difference.

The T4 pin `a1_t4_the_digest_is_invariant_to_host_paths` guards the path
invariance. A1 stays open (C.9): meeting it needs either a normalised digest
definition or byte-identical toolchains, neither of which is in this
milestone's plan.

`.github/workflows/linux-ship-t4.yml` runs the comparison: a macOS job ships the
fixture app with Xcode's toolchain and uploads its digest as the reference
artifact; a Linux job installs the swift.org toolchain, imports the SDK from the
user-supplied `HBR_APPLE_SDK_URL` secret, and runs the ignored `ship-t4` pins
(`a1_t4_the_linux_digest_equals_the_macos_reference`,
`a2_t4_the_real_toolchain_ships_the_fixture_app`) and the `sdk-t4` pin against
it. Without the secret the Linux job prints an explicit `SKIPPED` notice.

## Run it on any host

The example ships the fixture app with the scripted driver and a fixture SDK:

```console
$ cargo run -p hbr-cli --example linux_ship
```

It prints the `linux-ship-report-v1` document: the census, the cross-compile
report, the IPA path, digest and entries, the seal (identity, blob and
`CodeResources` digests, the pre-signature digest), the preflight report, the
upload (absent without a backend), the tool ledger and `macos_processes: 0`.

## Limits (the FENCE)

- No Metal and no storyboards natively: those resources need macOS tools, and the
  census refuses them typed unless a remote macOS worker serves them.
- The run compiles exactly one Swift source.
- The T4 pins are `#[ignore]`d under the `ship-t4` / `sdk-t4` features: never a
  session gate; only the T4 lane with hardware runs them.

## What is not wired

- No user-facing verb composes the path on the CLI: the seam is the library
  function, and inventing a verb is outside A.11 (reported as drift in the row's
  delivery notes).
- The macOS reference job of the identity lane reuses the same library seam; if
  the matrix gate refuses the macOS host's (Swift, SDK) pair, the lane reports
  the typed refusal instead of a digest.
