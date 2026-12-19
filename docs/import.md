# The legacy import (HM-113)

hobereau meets legacy projects where they are: the `hbr-import` crate
lowers the CocoaPods, XcodeGen and Carthage shapes that surround real
app repositories into the canonical model, and refuses the shapes it
does not lower with named diagnostics instead of guessing.

## CocoaPods

A Pods-integrated project imports through the real chain — the pbxproj
importer lowers the app and Pods targets, and each target's
`baseConfigurationReference` xcconfigs ride the real `hbr-xcconfig`
loader, so the Pods layers (`OTHER_LDFLAGS`, the search paths,
`PODS_ROOT`) land on the target settings exactly as `pod install` wrote
them.

The generated `[CP] Embed Pods Frameworks` and `[CP] Copy Pods
Resources` script phases are recognized **by the digest of their
verbatim body** (the same `hbr-trust/script-v1` seam the trust store
uses) against the recorded table in `hbr_import::pods`. A known variant
lowers to native copy actions — the embed becomes the Frameworks copy
phase, the copy becomes the Resources copy phase — so no script runs
at all. An unknown variant is **refused under the trust model**: the
phase routes through the real `hbr_trust::decide_phase`, which denies
by default with `HBR-2801` (the trust model's own code, never a
substitute), while a digest the user explicitly allowlisted stays a
script phase for the executor's decision.

The recorded table grows per release: every real-world script variant
extends `KNOWN_PODS_SCRIPTS` append-only with its verbatim body.
Matching is over the body bytes, never the script name.

## XcodeGen

`project.yml` imports natively
(`hbr_import::xcodegen::import_xcodegen`) through a deliberately small,
honest YAML subset (`hbr_import::yamlish`): block mappings, block
sequences, single-line flow containers and quoted scalars. Anchors,
aliases, tags, block scalars, document separators and tab indentation
refuse typed (`HBR-2908`) naming the construct and line; manifest keys
outside the lowered subset refuse (`HBR-2909`) and unknown target types
refuse (`HBR-2910`) — nothing is silently dropped.

The A3 differential keeps the importer honest: the same model runs
through the real `hbr-xcodegen` generator (HM-110), the generated
document re-imports through the real pbxproj importer, and both sides
carry the identical canonical model. A manifest the native import
mis-lowers cannot pass the differential.

## Carthage

Prebuilt xcframeworks discover from the real on-disk layout
(`Carthage/Build/**/<Name>.xcframework`, including the
platform-subdirectory shape) and validate against their `Info.plist` —
a shell without one refuses with `HBR-2911`. Applied to a target, each
framework rides the typed linker surface: the `-framework <Name>` flag
and the `Carthage/Build` search path lead with the `$(inherited)`
anchor (the shape the typed `LinkFlags` now carry, `hbr-model` HM-113
extension), and the Frameworks copy phase embeds the prebuilt product.

## Tuist

Tuist manifests are detected with guidance (`HBR-2912`): a
`Project.swift`, `Workspace.swift`, `Tuist.swift` (root or `Tuist/`
variants) refuses the import and names the manifest. hobereau imports
the project `tuist generate` produces, never the manifest itself.

## Diagnostics

The crate's block is `HBR-29xx` (append-only): `HBR-2908` (YAML
construct), `HBR-2909` (manifest key), `HBR-2910` (target mapping),
`HBR-2911` (xcframework validation), `HBR-2912` (Tuist guidance), next
to HM-54's `HBR-2901..2907`. Cross-crate refusals keep their owners'
codes: the trust model's `HBR-2801` for untrusted scripts, `HBR-2902`
for platforms outside the phase-1 macOS model.
