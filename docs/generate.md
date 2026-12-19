# hobereau generate (HM-110)

`hobereau generate` writes the deterministic `.xcodeproj` for the
selected project: Xcode becomes the viewer and debugger for a
hobereau-built project while the build itself stays hobereau's. The
generated document is objectVersion 77 (synchronized folders), so the
navigator shows the real source directories — no file lists to drift
out of sync with the disk.

## Generating

```sh
hobereau generate [--repo PATH]
```

The verb loads the project through the real lowering (the
`hobereau.toml` manifest, the SwiftPM package, the materialized target
table) and writes `<Name>.xcodeproj/` next to the root: the
`project.pbxproj`, one shared scheme per native target under
`xcshareddata/xcschemes/`, and nothing else. Every target carries one
shell-script build phase — `exec hobereau build --target <name>` —
marked `alwaysOutOfDate = YES`: Xcode builds nothing itself, it invokes
hobereau. The external build target is a `PBXAggregateTarget` named
`Hobereau` (a `PBXLegacyTarget` is never emitted — the real lowering
refuses it, `HBR-0420`).

Generation is **deterministic and stable**: every object id is the
BLAKE3 digest of the object's semantic identity, two runs produce
byte-identical documents, and adding a target never renames an existing
object (A2). Regeneration over a project Xcode rewrote on open is the
documented recovery — the output returns to exactly the model's shape.

## Checking

```sh
hobereau generate --check [--repo PATH]
```

Regenerates and compares bytes with the on-disk project; a mismatch
refuses typed (`HBR-2502`, exit 1) naming the drifted file — the CI
gate for a project someone hand-edited. A fresh generation passes.

## What generation refuses (`HBR-2501`)

The synchronized-folder shape cannot represent everything a model may
carry, and the generator refuses instead of dropping facts silently:
files that are not on disk (synchronized membership is disk-backed),
files whose classification disagrees with Xcode's synchronized-folder
rules, dependency edges, build rules, platforms outside the phase-1
macOS set, targets carrying more than the one script phase, and targets
named `Hobereau` that are not an empty aggregate (the name is reserved
for the external build target).

## Editing existing projects (the CST editor)

The crate's lossless editor (`hbr_xcodegen::set_target_build_setting` /
`set_project_build_setting`) changes one build setting in an existing
pbxproj through the real `hbr-pbxproj` CST: exactly the value node's
byte range is spliced, every other byte survives, and the edited
document re-parses into a lossless tree (A3). An anchor the CST does
not locate refuses typed (`HBR-2503`); the editor never inserts a
target or configuration list that is not there.

## Tiers

T1/T2 run on every host (the round-trip pin rides the real
`hbr-pbxproj` import stack; the schemes parse through the real scheme
reader). A4 — `xcodebuild -list` accepting the generated project and
showing the expected schemes — is the T3 lane: the feature-gated
ignored test runs on the macOS corpus CI only, like every hardware-gated
tier (A.12).
