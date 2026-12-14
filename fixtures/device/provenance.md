# Device fixtures (HM-88)

Shape-faithful fixtures for the simulator flow, built 2026-12-14 — this
sandbox holds no macOS host or CoreSimulator runtime, so no live
`simctl` call was recorded. The shapes below follow the JSON the real
tools emit (`xcrun simctl list devices --json` and
`xcrun simctl spawn <udid> log stream --style json`, the os_log JSON
style the `log` tool documents in its man page); the values are
synthetic. The live recorded-vs-real canary stays the T4 lane
(scheduled job on a macOS host, HM-88 scope).

Sources (fetched/verified 2026-12-14):

- `xcrun simctl list devices --json` output shape: the
  `{devices: {<runtime>: [<device>]}}` envelope; each device carries
  `udid`, `name`, `state` (one of `Shutdown`, `Booting`, `Booted`),
  `isAvailable`, `deviceTypeIdentifier`, `dataPath`, `logPath` and the
  optional `lastBootedAt`. The shape is the one Apple's simulator
  tooling emits (the fields appear verbatim in real recordings; no
  Apple web page documents the schema, so the canary lane is the
  mechanism that catches drift — the milestone's risk table names
  "tolerant JSON readers, T4 nightly" as the mitigation).
- `xcrun simctl spawn <udid> log stream --style json` line shape: one
  JSON object per line with `traceID`, `eventType` (`logEvent`),
  `timestamp`, `eventMessage`, `formatString`, `messageType` (one of
  `default`, `debug`, `info`, `error`, `fault`), `category`,
  `activityIdentifier`, `processImagePath`, `pid`, `sender`,
  `senderImagePath`, `senderImageUUID` and the `source` dictionary
  (`imagePath`, `fileName`, `line`, `symbolImageOffset`). The field
  names follow Apple's `log` tool JSON style (the `log stream
  --style json` output; the man page documents the tool, the JSON keys
  appear verbatim in real recordings).

Fixture map:

- `simctl-devices.json` — two runtimes (iOS 17.5, iOS 18.0) with three
  devices: two `iPhone 15` records (one per runtime, both `Shutdown`)
  and one `iPhone 15 Pro` (`Booted`). The OS=latest resolution picks
  the highest runtime deterministically; the boot-if-needed flow boots
  only the `Shutdown` match.
- `oslog-stream.jsonl` — three recorded log lines: a `default` message,
  an `info` message with a `formatString` the parser formats against
  the `eventMessage`, and an `error` the parser maps to the typed
  error-level event (the golden pins all three).
