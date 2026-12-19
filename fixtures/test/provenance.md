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

## swift-testing-stream.jsonl

The JSON Lines event stream the Swift Testing runner emits
(HM-92 A1). The stream is a replay of one run: four test-manifest
records (`kind: "test"`), then the `runStarted`/`testStarted`/
`testEnded`/`issueRecorded`/`testCaseStarted`/`testCaseEnded`/
`valueAttached`/`testSkipped`/`runEnded` event sequence for a run
with one pass, one fail, one parameterized case, one attached value
and one skip. Sources:

- **The normative schema** — swift-testing's own ABI document
  `Documentation/ABI/JSON.md` (swiftlang/swift-testing, `main`,
  read 2026-12-15,
  <https://github.com/swiftlang/swift-testing/blob/main/Documentation/ABI/JSON.md>):
  the envelope `{version, kind: "test" | "event", payload}` per
  line; the event-kind enumeration `runStarted | testStarted |
  testCaseStarted | issueRecorded | testCaseEnded | testEnded |
  testSkipped | runEnded | valueAttached | testCancelled |
  testCaseCancelled` (additional kinds may appear — unrecognized
  kinds are ignored line-by-line, which the parser follows); the
  event payload fields `instant` (`absolute` and `since1970`
  floating-point seconds), `issue` (`severity`, `isFailure`,
  `isKnown`, `sourceLocation`), `attachment` (`path`), `comments`,
  `messages` (`symbol`/`text`, symbols `default`, `skip`, `pass`,
  `passWithKnownIssue`, `fail`, `difference`, `warning`, `details`),
  `sourceLocation` (`fileID` optional, `filePath`, `line`,
  `column`), `testID`, `iteration`; the test-record fields
  `displayName`, `id`, `isParameterized`, `kind`, `name`,
  `sourceLocation`, `timeLimit`/`tags`/`bugs` (version 6.4+); the
  version field `0` (Swift 6.0, ST-0002) or a semver string with
  `6.3` (severity/isFailure/cancellation/`filePath`), `6.4`
  (tags/bugs/timeLimit/`iteration`), `6.5` (issue metadata).
- **The ST-0002 proposal** — swiftlang/swift-evolution
  `proposals/testing/0002-json-abi.md`
  (<https://github.com/swiftlang/swift-evolution/blob/main/proposals/testing/0002-json-abi.md>):
  the JSON Lines framing, the lowerCamelCase field names, the
  `<Module>.<TypeName>/<functionName()>/<file>:<line>:<column>` id
  shape the fixture's ids follow, and the
  `--event-stream-version`/`--event-stream-output-path` invocation
  surface.
- **The recorded run shape** — the forums.swift.org thread
  "Experimental Event Stream Doesn't Issue `issueRecorded`,
  `testEnded`, `runEnded` Events for Crashed Tests" (2026-03,
  <https://forums.swift.org/t/experimental-event-stream-doesnt-issue-issuerecorded-testended-runended-events-for-crashed-tests/85647>):
  a real capture with Testing Library Version 6.3 (980fec0f03c56f7)
  on arm64-apple-macosx, showing the manifest-records-first framing,
  the `runStarted`/`testStarted`/`issueRecorded`/`testEnded`/
  `runEnded` sequence, the `severity: "error"`, `isFailure: true`,
  `isKnown: false` issue object, the `Expectation failed: …`
  fail-message text and the "Test … failed after 0.001 seconds with
  1 issue." end-message text the fixture's messages follow, and the
  `version: 0` / `version: "6.3.0"` values both seen in the wild.

The fixture carries no wall-clock-derived value keyed anywhere (the
`instant` seconds are the stream's own payload data, reported as the
runner wrote them), no hostname and no username; the ids and paths
are the fixture package's own.

## xctest-output.txt

The result-line set the `xctest` runner prints (HM-91 A4): the
`Test Case '-[Target.Class method]' started` / `passed (seconds)` /
`failed (seconds)` / `skipped (seconds)` lines, the
`Test Suite ... passed/failed` summaries and the failure block
carrying `file:line`. Recorded from the documented output format the
XCTest runner emits on every lane (`Test Case` is the stable prefix
the tools' own documentation and the recorded CI logs carry); the
fixture carries no hostnames and no user paths.
