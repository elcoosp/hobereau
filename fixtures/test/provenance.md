# fixtures/test — recorded XCTest shapes (HM-91)

Provenance of every fixture in this directory. No fixture carries a
wall-clock value, a hostname or a username; the shapes are recorded
from public documentation of the real tools, exactly like the
`fixtures/device/` set (HM-89) and the `fixtures/asc/` set (HM-87).

## xctestrun-recorded.plist

The structure of an Xcode-produced `.xctestrun` file, format version
2. Sources:

- **Key names and structure** — the `xcodebuild.xctestrun(5)` man
  page (the keith.github.io mirror of the Xcode man pages,
  <https://keith.github.io/xcode-man-pages/xcodebuild.xctestrun.5.html>),
  read this session: the top-level `TestPlan` (with `Name` and
  `IsDefault`), `TestConfigurations` (each with `Name`,
  `IsEnabled`, `TestTargets`), `__xctestrun_metadata__` with
  `FormatVersion` `2`; the per-target keys `BlueprintName`,
  `TestBundlePath`, `TestHostPath`, `UITargetAppPath`,
  `TestingEnvironmentVariables`, `EnvironmentVariables`,
  `CommandLineArguments`, `OnlyTestIdentifiers`,
  `SkipTestIdentifiers`, `DependentProductPaths`,
  `ProductModuleName`, `TestExecutionOrdering`, and the
  destination-artifact trio (`UseDestinationArtifacts`,
  `TestHostBundleIdentifier`,
  `TestBundleDestinationRelativePath`); the
  `__TESTROOT__`/`__TESTHOST__`/`__PLATFORMS__`/`__TESTBUNDLE__`
  expansions.
- **The runner-app shape the paths model** — the recorded
  `XCTRunner.app`-derived runner tree (simlay.net, "Bundling a Rust
  XCTest app for iOS", 2026-01,
  <https://simlay.net/posts/2026-01-rust-xctesting>): the
  `XCTRunner` executable at the runner bundle's root, the `.xctest`
  bundle under `PlugIns/`, the simulator SDK's
  `Developer/Library/Frameworks` frameworks and the
  `XCTestCore`/`XCTestSupport`/`XCUnit`/`XCTAutomationSupport`
  private frameworks under `Frameworks/`, the runner bundle
  identifier convention `<prefix>.<UITests>.xctrunner`.
- **The `.xctestconfiguration` and host-injection env shapes**
  (`XCTestConfigurationFilePath`, `XCInjectBundleInto`,
  `OS_ACTIVITY_DT_MODE`) — the testing-environment entries the man
  page's `TestingEnvironmentVariables` key carries, with the
  `__TESTBUNDLE__`/`__TESTHOST__` expansion forms it documents.

The file is an XML plist (the encoding Xcode writes); the generated
documents this crate emits use the same property-list model over the
deterministic binary-plist engine (HM-72 A2) — `xcodebuild` reads
both encodings, and the pins compare structure, not encoding.

## xctest-output.txt

The result-line set the `xctest` runner prints (HM-91 A4): the
`Test Case '-[Target.Class method]' started` / `passed (seconds)` /
`failed (seconds)` / `skipped (seconds)` lines, the
`Test Suite ... passed/failed` summaries and the failure block
carrying `file:line`. Recorded from the documented output format the
XCTest runner emits on every lane (`Test Case` is the stable prefix
the tools' own documentation and the recorded CI logs carry); the
fixture carries no hostnames and no user paths.
