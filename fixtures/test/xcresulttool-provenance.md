# HM-94 A4 fixture provenance — recorded xcresulttool summary JSON

The fixture is the `xcresulttool get test-results summary --path <bundle>
--compact` output shape. No `.xcresult` bundle exists on this Linux
sandbox (the recording host is macOS), so the fixture's field-by-field
sources are the public recordings of the documented interface; every
field name and every mandatory key comes from those sources, and the
counts carry the recorded run's values:

- **The command and the top-level shape** — `xcresulttool(1)` man page
  (<https://keith.github.io/xcode-man-pages/xcresulttool.1.html>): the
  `get test-results summary` verb and its `--path`/`--compact`
  parameters.
- **The field names and the recorded values** — the Xcode 16.4 capture
  (tool "version 23714, format version 3.53 (current)") published at
  <https://qiita.com/irgaly/items/1221133786bbb76d9ba2>: `result`
  ("Failed"), `totalTestCount` (11), `passedTests` (10), `failedTests`
  (1), `skippedTests` (0), `expectedFailures` (0), the
  `environmentDescription`/`title`/`topInsights`/`statistics` fields,
  the `devicesAndConfigurations` entry shape (device +
  testPlanConfiguration + per-device counts) and the `testFailures`
  entry shape (`failureText`, `targetName`, `testName`,
  `testIdentifier` (marked deprecated), `testIdentifierString`). The
  failure text and identifier string carry that capture's values
  verbatim.
- **The mandatory-key list** — the same source quotes the bundled JSON
  schema (`--schema`): `title`, `environmentDescription`, `topInsights`,
  `result`, `totalTestCount`, `passedTests`, `failedTests`,
  `skippedTests`, `expectedFailures`, `statistics`,
  `devicesAndConfigurations`, `testFailures`. The reader refuses a
  summary missing any of them (the risk-table's version gate: the
  interface changed in Xcode 16, the reader refuses shapes it does not
  gate).
- **The device fields** — the same capture: `deviceId`, `deviceName`,
  `architecture`, `modelName`, `platform`, `osVersion`,
  `osBuildNumber`; the configuration fields `configurationId`,
  `configurationName`. The identifier strings in the fixture are the
  recorded run's shapes (the counts and the failure entry are the
  recorded run's; the device/config identifiers are the recorded
  shapes).

The `startTime`/`finishTime` UNIX stamps ride the recorded capture's
values verbatim (they are the recording's own data; nothing in this
repository keys or caches on them).
