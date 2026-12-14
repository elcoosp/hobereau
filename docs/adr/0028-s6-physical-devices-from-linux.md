# ADR-0028 — S6: physical devices from Linux — go for the usbmuxd/lockdown/installation_proxy protocol layer over a userspace CoreDevice tunnel (iOS 17.4+ over USB); the pair/SSL session layer stays the native path's follow-on and the devicectl backend is the productized path (HM-89)

Status: accepted (HM-89 spike S6). HM-89's scope names the spike: "S6:
usbmux/lockdown/installation_proxy feasibility on Linux given iOS 17+
CoreDevice tunnels and personalized DDI; ADR go/no-go", and the spike
protocol (ROADMAP C.6) requires this ADR to name the decision before
production code starts. This ADR records the decision, the evidence, and
the scope boundary the HM-89 A3 pin implements.

## Question

Can a native (non-devicectl) install path — an .ipa uploaded and
installed from a Linux host through the raw device protocols (usbmux,
lockdown, installation_proxy, AFC) — work against current devices, given
that iOS 17 moved device services behind CoreDevice tunnels and
personalized Developer Disk Images?

## Method and evidence

Web evidence, gathered 2026-12-14 (this sandbox holds no physical device,
no usbmuxd daemon and no macOS host, so no live protocol capture was
recorded; the recorded-vs-live canary stays the T4 hardware lane). The
protocol facts below were read from the public reference implementations
that demonstrably speak these protocols today:

- **pymobiledevice3's iOS 17 tunnel guide**
  (https://doronz88.github.io/pymobiledevice3/latest/guides/ios17-tunnels):
  the default path for iOS 17.4+ over USB is "an in-process userspace
  tunnel using a pure-Python network stack (PyTCP)" that rides "the
  device's CoreDeviceProxy lockdown service" — "no root/sudo, no special
  usbmuxd fork, and no network interface setup"; iOS 17.0–17.3 over USB
  is NOT served by it ("These versions predate the CoreDeviceProxy
  service") and falls back to a root `tunneld` (a kernel TUN interface —
  "Creating the kernel network interface is what needs root");
  the tunnel is in-process ("not reachable from any other process"),
  which constrains lldb-style external clients.
- **pymobiledevice3's source** (fetched this session from
  https://github.com/doronz88/pymobiledevice3): `usbmux.py` pins the
  usbmuxd wire protocol — the 16-byte little-endian header
  `{u32 total_length, u32 version, u32 message, u32 tag}` (version 0 =
  binary, 1 = plist), message types `RESULT=1, CONNECT=2, LISTEN=3,
  ADD=4, REMOVE=5, PAIRED=6, PLIST=8`, the plist request dicts
  (`MessageType`/`ClientVersionString`/`ProgName`/
  `kLibUSBMuxVersion: 3`) and the `Result`/`Number` replies;
  `service_connection.py` pins the lockdown plist framing (a u32
  big-endian length + the binary plist); `services/afc.py` pins the AFC
  packet header (the 40-byte little-endian `{magic "CFA6LPAA",
  entire_length, this_length, packet_num, operation}`), the
  `FileRefOpen` (0x0D) → `FileRefOpenResult` (0x0E) → `FileRefWrite`
  (0x10) → `FileRefClose` (0x14) staging write and the `Status` (0x01)
  `AfcError` replies; `services/installation_proxy.py` pins the
  `{"Command": "Install", "PackagePath": ..., "ClientOptions": {}}`
  request, the `{"Status": "Percent", "PercentComplete": n}` trail, the
  `{"Status": "Complete"}` end and the `{"Error": ...}` failures.
- **idevice 0.1.68** (https://docs.rs/idevice): a pure-Rust
  implementation of the same stack exists today — `usbmuxd` ("Connect
  using the usbmuxd daemon"), `installation_proxy` ("Manage app
  installation and uninstallation"), `afc` ("Apple File Conduit for file
  system access"), `core_device_proxy` ("Start a secure tunnel to access
  protected services") and a `tunnel_tcp_stack` ("Naive in-process TCP
  stack for core_device_proxy") — which is direct proof the protocol
  layers are implementable in Rust without a C dependency.

## Decision

**Go — scoped.** The protocol layer (usbmuxd framing → lockdown plist
framing → AFC staging → installation_proxy install stream) is feasible
from a Linux host with no root for iOS 17.4+ devices over USB (the
CoreDeviceProxy userspace tunnel), and the wire shapes are documented by
two independent working implementations. HM-89 A3 implements that layer
as the `hbr-device::native` module: the `NativeInstaller` over the
`DeviceLink` seam, the real `/var/run/usbmuxd` socket link
(`UsbmuxdSocketLink`), and the byte-exact protocol-replay replay
(`ReplayLink` + the recorded `fixtures/device/usbmux-install.json` frame
log) at the T2 lane.

**Scope boundary (recorded, not hidden):**

- The **pair/SSL session layer** (lockdown `StartSession` with the pair
  record, then the TLS session the device enables) is NOT part of the
  HM-89 A3 pin. The `NativeInstaller` therefore takes the two service
  ports as inputs (on a real host they are learned from the host's
  lockdown session — the OS-level pairing store is the host's job). This
  is the native path's named follow-on; the pin's "usbmux/AFC/
  installation_proxy" is exactly what landed.
- **iOS 17.0–17.3 over USB** needs the root `tunneld` (the ADR records
  the gap; those versions are out of the no-root native path).
- The **productized device path stays devicectl** (the
  `hbr-device::devicectl` backend): the native layer is the
  feasibility-proven escape hatch (Linux hosts, no Xcode toolchain), not
  the default. The `visibilityClass`-filtered fleet, the selection and
  the profile gate ride the devicectl JSON shapes Apple documents for
  scripting.
- **No new third-party dependency**: the protocol stack rides the
  repo's own deterministic binary-plist writer/reader
  (`hbr-resources`, HM-72 A2) and a pinned 40-line base64 codec; the
  `idevice` crate would be the named dependency if the session layer
  lands (a plan change, reported as drift, not silently taken).

## Consequences

- The T2 lane proves the protocol bytes: the replay link refuses any
  request that is not byte-identical to the recorded protocol frames,
  and the fixture regenerates from the installer's own builders with
  `HBR_UPDATE_GOLDENS=1` (the generator and the installer cannot drift).
- The real-socket lane (`UsbmuxdSocketLink::connect` on
  `/var/run/usbmuxd`) runs where a daemon exists; this sandbox reports
  the typed refusal (`HBR-1618`), the honest not-run state the PR body
  carries.
- The T4 hardware canary owns the shape drift: a paired iOS 17.4+ USB
  device records the same session on the macOS/usbmuxd host and the
  recorded log is diffed against the fixture (the same mechanism the
  simctl and devicectl fixtures carry).
- Follow-on (not this milestone): the session/pair layer, the
  installation through a CoreDevice tunnel's in-process TCP stack, and
  the DDI personalization question for deploying developer services —
  each a milestone-sized slice with its own ADR if pursued.
