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

# Device fixtures (HM-89)

Shape-faithful fixtures for the physical-device path, built 2026-12-14 —
this sandbox holds no macOS host, no paired device and no usbmuxd
daemon, so no live `devicectl` call or protocol session was recorded.
The shapes below follow the real tools' output and the public reference
implementations' wire bytes; the values are synthetic. The live
recorded-vs-real canary stays the T4 lane (a paired-device job on a
macOS/usbmuxd host, HM-89 scope).

Sources (fetched/verified 2026-12-14):

- `xcrun devicectl` JSON shapes: Apple documents the contract
  (https://developer.apple.com/documentation/xcode/interacting-with-devices-using-the-command-line
  — "you can use the `--json-output` option with subcommands that create
  a JSON file"); the field names were read verbatim from Flutter's
  `flutter_tools` CoreDevice parser
  (https://github.com/flutter/flutter —
  `packages/flutter_tools/lib/src/ios/core_devices.dart`), which parses
  the real `devicectl list devices --json-output` envelope: the
  `{info: {outcome, toolUUID, toolVersion}, result: {devices: [...]}}`
  envelope, per-device `identifier`/`visibilityClass` and the
  `connectionProperties` (`authenticationType`, `isMobileDeviceOnly`,
  `lastConnectionDate`, `localHostnames`, `pairingState`,
  `potentialHostnames`, `transportType`, `tunnelIPAddress`,
  `tunnelState`, `tunnelTransportProtocol`), `deviceProperties`
  (`bootedFromSnapshot`, `bootedSnapshotName`, `bootState`,
  `ddiServicesAvailable`, `developerModeStatus`, `hasInternalOSBuild`,
  `name`, `osBuildUpdate`, `osVersionNumber`, `rootFileSystemIsWritable`,
  `screenViewingURL`) and `hardwareProperties` (`cpuType`
  {`name`,`subType`,`type`}, `deviceType`, `ecid`, `hardwareModel`,
  `internalStorageCapacity`, `marketingName`, `platform`, `productType`,
  `serialNumber`, `supportedCPUTypes`, `supportedDeviceFamilies`,
  `thinningProductType`, `udid`) groups, plus the install result's
  `result.installedApplications[0]` (`bundleID`,
  `databaseSequenceNumber`, `databaseUUID`, `installationURL`,
  `launchServicesIdentifier`, `options`) and the launch result's
  `result.process` (`executable`, `processIdentifier`).
- The usbmuxd/lockdown/AFC/installation_proxy wire shapes: read
  verbatim from pymobiledevice3's sources
  (https://github.com/doronz88/pymobiledevice3 — `usbmux.py`'s
  16-byte little-endian header and plist message types, `service_connection.py`'s
  u32 big-endian lockdown framing, `services/afc.py`'s 40-byte
  little-endian AFC header and opcode table,
  `services/installation_proxy.py`'s Install command and
  Status/PercentComplete/Complete trail) and cross-checked against the
  pure-Rust `idevice` crate's service list
  (https://docs.rs/idevice — `usbmuxd`, `installation_proxy`, `afc`,
  `core_device_proxy`); the full decision and its scope boundary are
  ADR-0028 (`docs/adr/0028-s6-physical-devices-from-linux.md`).

Fixture map (HM-89 additions):

- `devicectl-devices.json` — one `{info, result.devices}` envelope with
  two full records: a wired iPhone (paired, tunnel connected,
  developer mode enabled) and a localNetwork iPad (quic tunnel). The
  A1 golden render pins the parse, the selection pins ride the
  identifiers.
- `devicectl-ambiguous.json` — two records sharing the name `iPhone SE`
  with distinct UDIDs/ECIDs/identifiers: the A2 ambiguity refusal names
  both candidates.
- `devicectl-install.json` — the install result's documented
  `installedApplications` entry (bundle id, database UUID,
  installation URL, launch-services identifier).
- `devicectl-launch.json` — the launch result's documented `process`
  entry (the device-side executable URL and the pid).
- `usbmux-install.json` — the native install session as an ordered
  host/device frame log (base64 frames): the usbmuxd plist Listen and
  Connect handshake (version 1, message 8), the AFC staging write
  (FileRefOpen WR → FileRefOpenResult handle 1 → FileRefWrite →
  Status success → FileRefClose → Status success), the
  installation_proxy `Install` request with its Percent trail
  (25/50/75) and the `Complete` end. Regenerated from the installer's
  own builders with `HBR_UPDATE_GOLDENS=1`
  (`cargo test -p hbr-device --lib native::tests::the_frame_log_regenerates_from_the_protocol_builders`),
  so the replay stays byte-exact with the installer by construction.

Fixture map (HM-90 additions):

- `vscode-launch-schema-subset.json` — the structural subset of the
  schemastore launch.json schema
  (https://json.schemastore.org/launch-vschema.json) the generated
  documents ride: the object type, the required
  `version`/`configurations` properties and the per-configuration
  required `type`/`request`/`name` string trio (the lldb-dap extension
  documents `type` 'Must be "lldb-dap"', `request` 'launch' or
  'attach', https://lldb.llvm.org/use/lldbdap.html). The full schema's
  per-request-kind conditionals stay the T4 canary's job.
- `vscode-tasks-schema-subset.json` — the structural subset of the
  schemastore tasks.json schema
  (https://json.schemastore.org/tasks-vschema.json): the required
  `version`/`tasks` properties and the per-task required
  `label`/`type` pair with the documented command/args/group/
  problemMatcher properties.
- The DAP wire facts (the base-protocol `Content-Length` framing, the
  initialize-before-launch ordering, the initialize response
  capabilities) follow the Debug Adapter Protocol's own overview
  (https://microsoft.github.io/debug-adapter-protocol/overview.html —
  "Initialization happens first, and the debug adapter must respond to
  the initialize request with any capabilities") and the lldb-dap
  configuration property list (https://lldb.llvm.org/use/lldbdap.html).
  The adapter's session replay rides JSON bodies recorded in the pin
  suite (the framing layer is pinned separately by the encode/decode
  round-trip), so no separate fixture file carries them.
