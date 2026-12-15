# The test flow (HM-91)

Test orchestration landed with HM-91: `hbr-test` builds and runs XCTest
suites without xcodebuild building them. This entry is the user-facing
summary; the architecture stays in `docs/ARCHITECTURE.md` and the plan in
`milestones/HM-91.md`.

## What it does

A test bundle target (the `.xctest` product) plans its build through the
same seams every other product uses — nothing is special-cased for tests.
Testability rides the real `hbr-compile` settings-to-flags catalog
(`ENABLE_TESTABILITY=YES` lowers to `-enable-testing` through the
catalog's own row), the XCTest framework search paths ride the same
catalog's `FRAMEWORK_SEARCH_PATHS` lowering (`-F` per directory, the
platform's `Developer/Library/Frameworks` directories), and an
app-hosted suite declares `TEST_HOST`/`BUNDLE_LOADER`, whose link-side
consult rides `hbr-bundle`'s real loadable-bundle consult (`MH_BUNDLE`
plus `-bundle_loader`).

The generated `.xctestrun` document is the format-version-2 plist the
`xcodebuild.xctestrun(5)` man page documents: `TestPlan`,
`TestConfigurations` and `__xctestrun_metadata__` at the top level, the
per-target keys (`BlueprintName`, `TestBundlePath`, `TestHostPath`,
`UITargetAppPath`, the environment dictionaries, the destination-artifact
trio) verbatim. The bytes write and parse over the workspace's
deterministic plist engine, and the structure pins against recorded
Xcode-produced samples (`fixtures/test/` carries the provenance).

A UI test runner assembles from the platform's `XCTRunner.app`: the tree
copies through `hbr-fs`'s copy seam, the runner's bundle identifier
rewrites through `hbr-bundle`'s Info.plist machinery, the built test
bundle embeds under `Contents/PlugIns/`, and the suite re-signs through
`hbr-sign`'s real ad-hoc sealing seams — the embedded bundle first, then
the runner's deep re-seal (HM-82's inside-out order). The macOS lane is
the assembled-and-re-sealed layout; the iOS-simulator flat layout stays
the recorded lane (the delegation runs there).

Test selection (`-only-testing`/`-skip-testing`) maps to the document's
`OnlyTestIdentifiers`/`SkipTestIdentifiers` keys — one identifier in both
lists refuses typed (`HBR-1709`) before any run. The delegation itself
rides the sanctioned `hbr-exec` `ToolDriver` seam: the macOS lane spawns
`xctest`, the simulator and device lanes spawn `xcodebuild
test-without-building -xctestrun <document> -destination <spec>`. The
runner's result lines parse into pass/fail/skip outcomes with their
durations, and the results report through the events model: pass and fail
ride the `action_start`/`action_end` events in the `xctest` domain, a
failure's `file:line` location rides a registered `HBR-1704` diagnostic
event, and a skip rides the journal's extension mechanism
(`test_skipped`) losslessly.

## Diagnostic codes

The `HBR-1701`..`HBR-1709` block (append-only registry, `hbr-test`): the
unreadable and invalid `.xctestrun` document refusals, the invalid target
description, the failed test case, the unreadable result output, the
host-lane execution refusal, the execution failure, the runner-assembly
failure and the contradictory selection.

## Not yet in this release

Coverage (HM-93), Swift Testing discovery and sharding (HM-92) and the
report/JUnit surface (HM-94) follow. The real `xcodebuild`/`xctest`
spawns and a live simulator session are the macOS-lane runs; the recorded
replay lane carries the protocol behavior on every host.
