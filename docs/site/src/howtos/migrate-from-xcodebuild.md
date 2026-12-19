# Migrate from xcodebuild

A migration moves one project at a time: import, plan, verify, adopt.

## 1. Import the project

hobereau lowers both SwiftPM packages and `.xcodeproj` trees into its
own model; nothing is asked of xcodebuild during the import.

```sh
# expect-exit: 1
hobereau init
```

writes the manifest for the project in the current directory — and on
an already-initialized project it refuses typed instead of overwriting
(the fixture this site executes against is initialized, so the run
above shows exactly that refusal; pass `--force` only when you mean
it). The
compatibility matrix — which project constructs lower cleanly and which
fall back — is recorded in the repository's
[XCODEBUILD-COMPAT document](../compat.md#xcodebuild-compatibility).

## 2. Plan the actions

```text
hobereau plan --json > hobereau-plan.json
```

The plan is the full action graph: one node per producer action, keyed
by [content](../concepts/keys.md), with its declared inputs and
outputs. Planning probes the host toolchain first, so it runs where the
toolchain lives; a plan that cannot be built hermetically refuses typed
with an `HBR-` diagnostic instead of degrading silently — `hobereau
explain HBR-xxxx` renders the reason without a project.

## 3. Verify against your current build

The recorded oracles (the settings oracle and the argv oracle) pin the
expected `xcodebuild -showBuildSettings -json` output and the expected
tool invocations for the pinned samples; a project whose lowering
disagrees with the recorded Apple-tool behavior reports the differing
tuple instead of silently building something else.

## 4. Adopt

Run the build through hobereau in CI first (see
[CI pipelines](ci.md)) — with the action cache warm, the no-op fast
path makes repeated runs near-instant — and keep xcodebuild locally
until the [TUI](../reference/cli.md) surface covers your daily flow.
The `hobereau` binary and `xcodebuild` do not conflict: neither writes
into the other's derived-data tree.
