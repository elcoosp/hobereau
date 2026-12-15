//! The `hbr-device` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1601`..`HBR-1610` from HM-88; the codes are appended to the
//! registry's hbr-device block, never reused).

use hbr_diag::{Code, Diagnostic};

/// The candidate summary an ambiguous device selection refuses with:
/// every match's stable identifiers, in UDID-sorted order, so the
/// caller can switch to the unique UDID (HM-89 A2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCandidate {
    /// The hardware UDID (or the "(no UDID)" placeholder).
    pub udid: String,
    /// The device name (or the "(no name)" placeholder).
    pub name: String,
    /// The decimal ECID, when the record carries one.
    pub ecid: Option<u64>,
    /// The `CoreDevice` identifier devicectl addresses the device by.
    pub identifier: String,
}

/// The 1-based diagnostic codes for this crate, per the append-only registry.
pub(crate) mod codes {
    /// `HBR-1601`: the simctl device list does not read.
    pub const DEVICE_LIST_UNREADABLE: u16 = 1601;
    /// `HBR-1602`: the destination spec matches no simulator device.
    pub const DEVICE_UNMATCHED: u16 = 1602;
    /// `HBR-1603`: the boot (or bootstatus) failed.
    pub const BOOT_FAILED: u16 = 1603;
    /// `HBR-1604`: the app install failed.
    pub const INSTALL_FAILED: u16 = 1604;
    /// `HBR-1605`: the app launch failed.
    pub const LAUNCH_FAILED: u16 = 1605;
    /// `HBR-1606`: a log-stream line does not read as the documented shape.
    pub const STREAM_UNREADABLE: u16 = 1606;
    /// `HBR-1607`: the app terminate failed.
    pub const TERMINATE_FAILED: u16 = 1607;
    /// `HBR-1608`: the device clone or delete failed.
    pub const CLONE_FAILED: u16 = 1608;
    /// `HBR-1609`: the destination spec (or run spec) is invalid.
    pub const SPEC_INVALID: u16 = 1609;
    /// `HBR-1610`: the simctl delegation cannot run on this host.
    pub const SIMCTL_UNAVAILABLE: u16 = 1610;
    /// `HBR-1611`: the devicectl JSON output does not read.
    pub const DEVICECTL_OUTPUT_UNREADABLE: u16 = 1611;
    /// `HBR-1612`: the devicectl verb failed (non-zero exit or an error
    /// outcome envelope).
    pub const DEVICECTL_FAILED: u16 = 1612;
    /// `HBR-1613`: the devicectl delegation cannot run on this host.
    pub const DEVICECTL_UNAVAILABLE: u16 = 1613;
    /// `HBR-1614`: the device selector matched several candidates.
    pub const SELECTION_AMBIGUOUS: u16 = 1614;
    /// `HBR-1615`: the device selector matched no device.
    pub const SELECTION_UNMATCHED: u16 = 1615;
    /// `HBR-1616`: the build's profile does not provision the device.
    pub const PROFILE_DEVICE_MISMATCH: u16 = 1616;
    /// `HBR-1617`: the build's profile does not read.
    pub const PROFILE_UNREADABLE: u16 = 1617;
    /// `HBR-1618`: the usbmuxd link failed (socket, framing or a
    /// daemon rejection).
    pub const USBMUXD_LINK_FAILED: u16 = 1618;
    /// `HBR-1619`: the `installation_proxy` stream reported an error (or
    /// an AFC staging step failed).
    pub const INSTALL_PROXY_FAILED: u16 = 1619;
    /// `HBR-1620`: a stripped binary without a dSYM.
    pub const STRIPPED_WITHOUT_DSYM: u16 = 1620;
    /// `HBR-1621`: the lldb-dap delegation cannot run on this host.
    pub const LLDB_DAP_UNAVAILABLE: u16 = 1621;
    /// `HBR-1622`: a DAP frame or message body does not read.
    pub const DAP_FRAME_UNREADABLE: u16 = 1622;
    /// `HBR-1623`: the DAP handshake arrived out of order.
    pub const DAP_HANDSHAKE_INVALID: u16 = 1623;
    /// `HBR-1624`: a generated VS Code document fails the schema shape.
    pub const VSCODE_DOCUMENT_INVALID: u16 = 1624;
    /// `HBR-1625`: the xctrace delegation cannot run on this host.
    pub const XCTRACE_UNAVAILABLE: u16 = 1625;
    /// `HBR-1626`: the xctrace verb failed (non-zero exit).
    pub const XCTRACE_VERB_FAILED: u16 = 1626;
    /// `HBR-1627`: the recording template is unknown (the refusal
    /// lists the available templates).
    pub const XCTRACE_TEMPLATE_MISSING: u16 = 1627;
    /// `HBR-1628`: the trace export does not read as the documented
    /// time-profile row shape.
    pub const TRACE_EXPORT_UNREADABLE: u16 = 1628;
    /// `HBR-1629`: the converted speedscope profile fails the
    /// file-format schema gate.
    pub const SPEEDSCOPE_PROFILE_INVALID: u16 = 1629;
    /// `HBR-1630`: hot reload refused for a device destination (or an
    /// unnamed platform) — HM-96.
    pub const HOT_RELOAD_DEVICE_REFUSED: u16 = 1630;
    /// `HBR-1631`: hot reload refused for a release configuration —
    /// HM-96.
    pub const HOT_RELOAD_RELEASE_REFUSED: u16 = 1631;
    /// `HBR-1632`: a hot-reload protocol message does not read as
    /// `hot-reload-v1` — HM-96 slice b.
    pub const HOT_RELOAD_PROTOCOL_INVALID: u16 = 1632;
    /// `HBR-1633`: the injected agent refused the delivery (or no
    /// agent answers the socket) — HM-96 slice b.
    pub const HOT_RELOAD_AGENT_REFUSED: u16 = 1633;
    /// `HBR-1634`: the replacement dylib recompile failed — HM-96
    /// slice b.
    pub const HOT_RELOAD_RECOMPILE_FAILED: u16 = 1634;
}

/// Errors raised by `hbr-device` while orchestrating simulators. Every
/// variant maps to a registered HBR code via [`DeviceError::diagnostic`]
/// (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    /// A `simctl list devices --json` body (recorded fixture or transport
    /// payload) does not parse as the documented `{devices: {...}}`
    /// envelope.
    #[error("the simctl device list does not read: {detail}")]
    DeviceListUnreadable {
        /// The parse failure text.
        detail: String,
    },
    /// The destination spec resolves to no available simulator device
    /// (the detail names what the resolver searched).
    #[error("the destination spec matches no simulator device: {detail}")]
    DeviceUnmatched {
        /// The search detail text.
        detail: String,
    },
    /// `simctl boot` or `simctl bootstatus` reported a failure (the
    /// detail carries the tool's own diagnostics).
    #[error("the simulator boot failed: {detail}")]
    BootFailed {
        /// The boot failure text.
        detail: String,
    },
    /// `simctl install` exited non-zero (the detail carries the tool's
    /// own diagnostics).
    #[error("the app install failed: {detail}")]
    InstallFailed {
        /// The install failure text.
        detail: String,
    },
    /// `simctl launch` exited non-zero (the detail carries the tool's
    /// own diagnostics).
    #[error("the app launch failed: {detail}")]
    LaunchFailed {
        /// The launch failure text.
        detail: String,
    },
    /// A log-stream line does not read as the documented `os_log` JSON
    /// shape (unparseable JSON, a missing timestamp, pid or message).
    #[error("the log stream does not read: {detail}")]
    StreamUnreadable {
        /// The parse failure text.
        detail: String,
    },
    /// `simctl terminate` exited non-zero (the detail carries the
    /// tool's own diagnostics).
    #[error("the app terminate failed: {detail}")]
    TerminateFailed {
        /// The terminate failure text.
        detail: String,
    },
    /// `simctl clone` or `simctl delete` failed (the detail carries the
    /// tool's own diagnostics).
    #[error("the device clone or delete failed: {detail}")]
    CloneFailed {
        /// The clone/delete failure text.
        detail: String,
    },
    /// The destination spec or the run spec is invalid (an empty name
    /// and id, or an invalid bundle identifier).
    #[error("the run spec is invalid: {detail}")]
    SpecInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// The simctl delegation cannot run on this host: the spawn failed
    /// (the macOS lane is the only host where `xcrun simctl` exists).
    #[error("the simctl delegation cannot run on this host: {detail}")]
    SimctlUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// The `devicectl` JSON output (the file its `--json-output` option
    /// writes) does not read as the documented envelope: unparseable
    /// JSON, a missing `info.outcome`, or a `result` body that is not
    /// the documented shape for the verb.
    #[error("the devicectl output does not read: {detail}")]
    DeviceCtlOutputUnreadable {
        /// The parse failure text.
        detail: String,
    },
    /// A `devicectl` verb failed: the tool exited non-zero, or the
    /// envelope's `info.outcome` is not `success` (the detail carries
    /// the tool's own diagnostics).
    #[error("the devicectl verb failed: {detail}")]
    DeviceCtlFailed {
        /// The tool-failure detail text.
        detail: String,
    },
    /// The devicectl delegation cannot run on this host: the spawn
    /// failed (the macOS lane is the only host where `xcrun devicectl`
    /// exists).
    #[error("the devicectl delegation cannot run on this host: {detail}")]
    DeviceCtlUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// The device selector matched several devices: the refusal carries
    /// one candidate summary per match (UDID, name, ECID) so the caller
    /// can disambiguate.
    #[error("the device selection is ambiguous: {} candidates", .candidates.len())]
    SelectionAmbiguous {
        /// The candidate summaries the selector matched.
        candidates: Vec<DeviceCandidate>,
    },
    /// The device selector matched no device (the detail names what the
    /// selector searched).
    #[error("the device selection matches no device: {detail}")]
    SelectionUnmatched {
        /// The search detail text.
        detail: String,
    },
    /// The build's provisioning profile does not provision the device:
    /// the refusal names the profile and the device UDID, and rides the
    /// gate that runs before any backend verb contacts the device.
    #[error(
        "the profile does not provision the device: profile {profile} does not list device {device}"
    )]
    ProfileDeviceMismatch {
        /// The profile's own `Name` value.
        profile: String,
        /// The device UDID the install targeted.
        device: String,
    },
    /// The build's provisioning profile does not read (the parse rides
    /// the real `hbr-sign` profile reader; its diagnostics carry here).
    #[error("the provisioning profile does not read: {detail}")]
    ProfileUnreadable {
        /// The profile-reader failure text.
        detail: String,
    },
    /// The usbmuxd link failed: the daemon socket does not exist on
    /// this host, a frame does not match the recorded protocol shape, or
    /// the daemon rejected a request (the detail names the frame or the
    /// result number).
    #[error("the usbmuxd link failed: {detail}")]
    UsbmuxdLinkFailed {
        /// The link failure text.
        detail: String,
    },
    /// The installation stream failed: the `installation_proxy` reported
    /// an `Error` status, or an AFC staging step returned a non-success
    /// status (the detail carries the protocol's own error text).
    #[error("the device install failed: {detail}")]
    InstallProxyFailed {
        /// The install failure text.
        detail: String,
    },
    /// A stripped binary (no Mach-O `LC_SYMTAB`) is debug-launched
    /// without a dSYM: there are no symbols to load, so the debug
    /// session cannot resolve (HM-90 A4).
    #[error("the binary is stripped without a dSYM: {detail}")]
    StrippedWithoutDsym {
        /// The refusal detail text.
        detail: String,
    },
    /// The lldb-dap delegation cannot run on this host: the spawn
    /// failed or the debugger's stdio refused (the toolchain lane is
    /// the only host where `lldb-dap` exists).
    #[error("the lldb-dap delegation cannot run on this host: {detail}")]
    LldbDapUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// A DAP frame or message body does not read as the base-protocol
    /// shape: a malformed `Content-Length` header, an unparseable JSON
    /// body or a body without a `type`.
    #[error("the DAP session does not read: {detail}")]
    DapFrameUnreadable {
        /// The parse failure text.
        detail: String,
    },
    /// The DAP handshake arrived out of order: a launch before
    /// initialize, or a forwarded request before the launch handled the
    /// debugger.
    #[error("the DAP handshake is invalid: {detail}")]
    DapHandshakeInvalid {
        /// The refusal detail text.
        detail: String,
    },
    /// A generated VS Code document (launch.json / tasks.json) fails
    /// the schema shape the recorded subset carries (HM-90 A3).
    #[error("the VS Code document does not validate: {detail}")]
    VscodeDocumentInvalid {
        /// The schema failure text.
        detail: String,
    },
    /// The `xctrace` delegation cannot run on this host: the spawn
    /// failed (the macOS lane is the only host where `xcrun xctrace`
    /// exists) (HM-95).
    #[error("the xctrace delegation cannot run on this host: {detail}")]
    XctraceUnavailable {
        /// The spawn-failure detail text.
        detail: String,
    },
    /// An `xctrace` verb failed: the tool exited non-zero (the detail
    /// carries the tool's captured diagnostics) (HM-95).
    #[error("the xctrace verb failed: {detail}")]
    XctraceVerbFailed {
        /// The tool-failure detail text.
        detail: String,
    },
    /// The requested recording template is unknown to `xctrace`: the
    /// detail names the request and every available template (HM-95
    /// A3 — the listing rides the refusal).
    #[error("the template is unknown: {detail}")]
    XctraceTemplateMissing {
        /// The request-plus-available-listing detail text.
        detail: String,
    },
    /// A trace export body does not read as the documented time-profile
    /// row shape (a row without a sample-time, a thread without a tid,
    /// a malformed reference) (HM-95).
    #[error("the trace export does not read as the documented shape: {detail}")]
    TraceExportUnreadable {
        /// The parse failure text.
        detail: String,
    },
    /// A converted speedscope profile fails the file-format schema gate
    /// (the `$schema` marker, the shared frame pool, samples/weights of
    /// equal length, the end-value window) (HM-95 A2).
    #[error("the speedscope profile does not validate: {detail}")]
    SpeedscopeProfileInvalid {
        /// The validation failure text.
        detail: String,
    },
    /// The hot-reload flow refused a device destination (or an
    /// unnamed platform): the prototype lane is simulator and macOS
    /// only (HM-96 A3, the spike's scope).
    #[error("hot reload is refused for device destinations: {detail}")]
    HotReloadDeviceRefused {
        /// The refused platform spelling (or the unnamed note).
        detail: String,
    },
    /// The hot-reload flow refused a release-named configuration:
    /// the debug-dylib layout is the unoptimized builds' shape
    /// (HM-96 A3).
    #[error("hot reload is refused for release configurations: {detail}")]
    HotReloadReleaseRefused {
        /// The refused configuration name.
        detail: String,
    },
    /// A hot-reload protocol message does not read as `hot-reload-v1`
    /// (bad JSON, unknown op, a version outside the gate, a `staged`
    /// size disagreeing with the announcement, an oversized frame)
    /// (HM-96 slice b).
    #[error("the hot-reload protocol message does not read: {detail}")]
    HotReloadProtocolInvalid {
        /// The protocol violation text.
        detail: String,
    },
    /// The injected agent refused the delivery — an `error` reply
    /// carrying the agent's own code, or the socket no agent answers
    /// (HM-96 slice b).
    #[error("the hot-reload agent refused the delivery: {detail}")]
    HotReloadAgentRefused {
        /// The agent's code and detail (or the connect failure text).
        detail: String,
    },
    /// The recompile half of the hot-reload loop failed — the module
    /// compile or the dylib link exited non-zero or produced no dylib
    /// (HM-96 slice b).
    #[error("the replacement dylib recompile failed: {detail}")]
    HotReloadRecompileFailed {
        /// The failing stage and the tool's captured output.
        detail: String,
    },
}

impl DeviceError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-1601` unreadable device list, `HBR-1602` unmatched
    /// destination, `HBR-1603` boot failure, `HBR-1604` install
    /// failure, `HBR-1605` launch failure, `HBR-1606` unreadable log
    /// stream, `HBR-1607` terminate failure, `HBR-1608` clone/delete
    /// failure, `HBR-1609` invalid spec, `HBR-1610` simctl unavailable
    /// on this host (HM-88); `HBR-1611` unreadable devicectl output,
    /// `HBR-1612` devicectl verb failure, `HBR-1613` devicectl
    /// unavailable on this host, `HBR-1614` ambiguous device selection,
    /// `HBR-1615` unmatched device selection, `HBR-1616` profile-device
    /// mismatch, `HBR-1617` unreadable profile, `HBR-1618` usbmuxd link
    /// failure, `HBR-1619` install-stream failure (HM-89);
    /// `HBR-1620` stripped-without-dSYM, `HBR-1621` lldb-dap
    /// unavailable on this host, `HBR-1622` unreadable DAP frame,
    /// `HBR-1623` invalid DAP handshake, `HBR-1624` invalid VS Code
    /// document (HM-90); `HBR-1625` xctrace unavailable on this host,
    /// `HBR-1626` xctrace verb failure, `HBR-1627` unknown template
    /// (the available templates listed), `HBR-1628` unreadable trace
    /// export, `HBR-1629` invalid speedscope profile (HM-95);
    /// `HBR-1630` hot reload refused for device destinations,
    /// `HBR-1631` hot reload refused for release configurations
    /// (HM-96); `HBR-1632` unreadable hot-reload protocol message,
    /// `HBR-1633` the agent refused the delivery, `HBR-1634` the
    /// replacement recompile failed (HM-96 slice b).
    ///
    /// # Panics
    ///
    /// Never: the match is exhaustive over the enum's variants (the
    /// `expect` below is the coverage contract, not a reachable panic).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            DeviceError::DeviceListUnreadable { detail } => (
                codes::DEVICE_LIST_UNREADABLE,
                format!("the simctl device list does not read: {detail}"),
                "the device list answers with the {devices: {runtime: [records]}} envelope \
                 `xcrun simctl list devices --json` emits (per-device udid, name, state, \
                 isAvailable, deviceTypeIdentifier); verify the recorded fixture or the tool \
                 output against that shape before resolving",
            ),
            DeviceError::DeviceUnmatched { detail } => (
                codes::DEVICE_UNMATCHED,
                format!("the destination spec matches no simulator device: {detail}"),
                "list the available simulators (`simctl list devices`), align the \
                 destination's name, id and OS values with a device that exists and is \
                 available, or install the missing runtime",
            ),
            DeviceError::BootFailed { detail } => (
                codes::BOOT_FAILED,
                format!("the simulator boot failed: {detail}"),
                "read the tool's own diagnostics in the detail (bootstatus reports the \
                 failing state), free the CoreSimulator caches if the device stuck in \
                 Booting, and retry; the run only boots a device the resolution says is \
                 not already Booted",
            ),
            DeviceError::InstallFailed { detail } => (
                codes::INSTALL_FAILED,
                format!("the app install failed: {detail}"),
                "the install rides `simctl install <udid> <app-path>`; check the app \
                 bundle exists, is built for the simulator platform and is signed the \
                 way the toolchain produced it, then retry",
            ),
            DeviceError::LaunchFailed { detail } => (
                codes::LAUNCH_FAILED,
                format!("the app launch failed: {detail}"),
                "read the tool's own diagnostics in the detail (launch reports the \
                 failing bundle or the missing binary), check the bundle identifier \
                 matches the installed app, then retry",
            ),
            DeviceError::StreamUnreadable { detail } => (
                codes::STREAM_UNREADABLE,
                format!("the log stream does not read: {detail}"),
                "each streamed line must be the JSON object `log stream --style json` \
                 emits (traceID, eventType, timestamp, eventMessage, messageType, \
                 category, processImagePath, pid); a line outside that shape refuses \
                 typed instead of being silently dropped",
            ),
            DeviceError::TerminateFailed { detail } => (
                codes::TERMINATE_FAILED,
                format!("the app terminate failed: {detail}"),
                "read the tool's own diagnostics in the detail (terminate reports the \
                 failing bundle); the process may already be gone — rerun the \
                 terminate once and continue, the detach contract needs one clean \
                 terminate, not a loop",
            ),
            DeviceError::CloneFailed { detail } => (
                codes::CLONE_FAILED,
                format!("the device clone or delete failed: {detail}"),
                "the parallel runs clone the resolved device (`simctl clone`) and delete \
                 their clones on exit (`simctl delete`); check the disk space and the \
                 CoreSimulator device limit, then retry — a leftover clone from a \
                 crashed run deletes by its udid",
            ),
            DeviceError::SpecInvalid { detail } => (
                codes::SPEC_INVALID,
                format!("the run spec is invalid: {detail}"),
                "the destination must name a device (a name or an id) and the run must \
                 name the bundle identifier to launch; fill both before resolving",
            ),
            DeviceError::SimctlUnavailable { detail } => (
                codes::SIMCTL_UNAVAILABLE,
                format!("the simctl delegation cannot run on this host: {detail}"),
                "orchestrating simulators delegates to the macOS simctl (Xcode's \
                 toolchain); run the flow on a macOS host, or let the corpus lane carry \
                 it — the resolution, the log parser and the recorded-fixture replay \
                 run on every host",
            ),
            other => {
                // The HM-89 physical-device surface (HBR-1611..1619):
                // the helper covers every non-simulator variant, so the
                // expect is the coverage contract, not a reachable panic.
                let (code, message, remediation) = other
                    .hm89_diagnostic()
                    .expect("every non-simulator variant carries an HM-89 diagnostic");
                return Diagnostic::new(Code::new(code), message, remediation);
            }
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }

    /// The physical-device and debugging diagnostic arms
    /// (HBR-1611..1619, HM-89; HBR-1620..1624, HM-90; HBR-1625..1629,
    /// HM-95): `None` when the error belongs to the HM-88 simulator
    /// surface in [`DeviceError::diagnostic`].
    fn hm89_diagnostic(&self) -> Option<(u16, String, String)> {
        let (code, message, remediation) = match self {
            DeviceError::DeviceCtlOutputUnreadable { detail } => (
                codes::DEVICECTL_OUTPUT_UNREADABLE,
                format!("the devicectl output does not read: {detail}"),
                "the devicectl `--json-output` file carries the {info: {outcome: ...}, \
                 result: ...} envelope (`xcrun devicectl list devices` puts the records \
                 under result.devices; install names result.installedApplications; \
                 launch names result.process); verify the recorded fixture or the tool \
                 output against that shape before using it",
            ),
            DeviceError::DeviceCtlFailed { detail } => (
                codes::DEVICECTL_FAILED,
                format!("the devicectl verb failed: {detail}"),
                "read the tool's own diagnostics in the detail (the envelope's \
                 info.outcome or the captured stderr); check the device is paired, \
                 unlocked and in developer mode, then retry",
            ),
            DeviceError::DeviceCtlUnavailable { detail } => (
                codes::DEVICECTL_UNAVAILABLE,
                format!("the devicectl delegation cannot run on this host: {detail}"),
                "orchestrating physical devices delegates to the macOS devicectl \
                 (Xcode's toolchain); run the flow on a macOS host — the selection, \
                 the profile gate and the recorded-fixture replay run on every host",
            ),
            DeviceError::SelectionAmbiguous { candidates } => (
                codes::SELECTION_AMBIGUOUS,
                format!(
                    "the device selection is ambiguous: {} candidates match the selector",
                    candidates.len()
                ),
                "pass the device's UDID (the hardwareProperties.udid the list verb \
                 reports) or its ECID instead of the name — both are unique per device; \
                 the refusal's candidates name every match with its UDID so the \
                 intended one can be picked",
            ),
            DeviceError::SelectionUnmatched { detail } => (
                codes::SELECTION_UNMATCHED,
                format!("the device selection matches no device: {detail}"),
                "list the devices (`devicectl list devices`), align the selector's \
                 name, UDID or ECID with a record the list carries, and check the \
                 device is connected and paired to this host",
            ),
            DeviceError::ProfileDeviceMismatch { profile, device } => (
                codes::PROFILE_DEVICE_MISMATCH,
                format!(
                    "the profile does not provision the device: profile {profile} \
                     does not list device {device}"
                ),
                "the install gate runs before any verb contacts the device; renew the \
                 provisioning profile with the device added (it rides the profile's \
                 ProvisionedDevices array), re-sign the build with the renewed profile, \
                 then retry",
            ),
            DeviceError::ProfileUnreadable { detail } => (
                codes::PROFILE_UNREADABLE,
                format!("the provisioning profile does not read: {detail}"),
                "the build's profile must be the signed .mobileprovision CMS wrapper \
                 (embedded.mobileprovision inside the .app); check the file the build \
                 produced carries the payload the profile reader parses",
            ),
            DeviceError::UsbmuxdLinkFailed { detail } => (
                codes::USBMUXD_LINK_FAILED,
                format!("the usbmuxd link failed: {detail}"),
                "the native install path rides the host's /var/run/usbmuxd daemon \
                 socket (macOS or a Linux host with usbmuxd and a paired device); \
                 check the daemon runs and the device is paired, or run the recorded \
                 protocol replay for the protocol behavior",
            ),
            DeviceError::InstallProxyFailed { detail } => (
                codes::INSTALL_PROXY_FAILED,
                format!("the device install failed: {detail}"),
                "read the protocol's own error text in the detail (the \
                 installation_proxy Error status or the AFC status code); check the \
                 .ipa is signed for this device (the profile gate runs first) and the \
                 device has storage, then retry",
            ),
            DeviceError::StrippedWithoutDsym { detail } => (
                codes::STRIPPED_WITHOUT_DSYM,
                format!("the binary is stripped without a dSYM: {detail}"),
                "the HM-48 dsym action writes the <binary>.dSYM bundle next to the                  build output; run it for this product (or pass its bundle path to the                  debug spec) before the debug launch — a stripped binary carries no                  symbol table for lldb to load",
            ),
            DeviceError::LldbDapUnavailable { detail } => (
                codes::LLDB_DAP_UNAVAILABLE,
                format!("the lldb-dap delegation cannot run on this host: {detail}"),
                "the DAP bridge delegates to the toolchain's lldb-dap binary; run the                  flow on a host whose toolchain carries it (Xcode's or LLVM's), or let                  the replay lane carry the protocol behavior — the init generation,                  the configuration merge and the recorded session replay run on every                  host",
            ),
            DeviceError::DapFrameUnreadable { detail } => (
                codes::DAP_FRAME_UNREADABLE,
                format!("the DAP session does not read: {detail}"),
                "every DAP message frames as the base protocol does: a                  `Content-Length: N` header, an empty line, then the JSON body                  carrying a `type` (request, response or event); verify the peer's                  bytes against that shape before relaying",
            ),
            DeviceError::DapHandshakeInvalid { detail } => (
                codes::DAP_HANDSHAKE_INVALID,
                format!("the DAP handshake is invalid: {detail}"),
                "initialization happens first: the client's initialize request must                  precede launch, and the debugger spawn rides the launch — replay the                  session from initialize when a client reconnects",
            ),
            DeviceError::VscodeDocumentInvalid { detail } => (
                codes::VSCODE_DOCUMENT_INVALID,
                format!("the VS Code document does not validate: {detail}"),
                "the generated launch.json/tasks.json must satisfy the schema shape                  (the required type/request/name trio on every configuration, the                  label/type pair on every task); fix the generator, not the output",
            ),
            DeviceError::XctraceUnavailable { detail } => (
                codes::XCTRACE_UNAVAILABLE,
                format!("the xctrace delegation cannot run on this host: {detail}"),
                "profiling delegates to the macOS xctrace (Xcode's toolchain); run the \
                 recording on a macOS host — the argv planning, the template listing \
                 and the speedscope conversion run on every host",
            ),
            DeviceError::XctraceVerbFailed { detail } => (
                codes::XCTRACE_VERB_FAILED,
                format!("the xctrace verb failed: {detail}"),
                "read the tool's own diagnostics in the detail (xctrace names the \
                 failing verb and target); check the template against `xctrace list \
                 templates`, the device against `xctrace list devices`, and the \
                 trace path against the recording's output, then retry",
            ),
            DeviceError::XctraceTemplateMissing { detail } => (
                codes::XCTRACE_TEMPLATE_MISSING,
                format!("the template is unknown: {detail}"),
                "record with one of the templates the listing carries (the refusal \
                 names every available one); templates come from Instruments.app, \
                 installed .instrument packages and Application Support, and \
                 `xctrace list templates` is the authority on this host",
            ),
            DeviceError::TraceExportUnreadable { detail } => (
                codes::TRACE_EXPORT_UNREADABLE,
                format!("the trace export does not read as the documented shape: {detail}"),
                "the time-profile export carries one row per sample (sample-time in \
                 nanoseconds, the thread with its tid, the backtrace with the \
                 symbolicated frames or raw text-addresses); verify the --xpath \
                 selection returned the time-profile table rows before parsing",
            ),
            DeviceError::SpeedscopeProfileInvalid { detail } => (
                codes::SPEEDSCOPE_PROFILE_INVALID,
                format!("the speedscope profile does not validate: {detail}"),
                "the profile must satisfy the speedscope file-format schema (the \
                 $schema marker, the shared frame pool every sample index points \
                 into, samples and weights of equal length, an end-value window not \
                 below the start); fix the converter, not the output",
            ),
            DeviceError::HotReloadDeviceRefused { detail } => (
                codes::HOT_RELOAD_DEVICE_REFUSED,
                format!("hot reload is refused for device destinations: {detail}"),
                "the prototype lane is simulator and macOS only (the spike's scope — the \
                 injected agent and the socket transport do not reach a physical device); \
                 run the same flow against a simulator destination, or rebuild without the \
                 debug-dylib layout for the device",
            ),
            DeviceError::HotReloadReleaseRefused { detail } => (
                codes::HOT_RELOAD_RELEASE_REFUSED,
                format!("hot reload is refused for release configurations: {detail}"),
                "the debug-dylib layout is the debug builds' shape (the setting defaults \
                 YES for unoptimized bundled targets — the optimized products stay one \
                 binary); reload in the Debug configuration or rename the configuration so \
                 it does not carry release semantics",
            ),
            DeviceError::HotReloadProtocolInvalid { detail } => (
                codes::HOT_RELOAD_PROTOCOL_INVALID,
                format!("the hot-reload protocol message does not read: {detail}"),
                "the agent speaks hot-reload-v1 (every frame is a 4-byte big-endian length \
                 plus a UTF-8 JSON body whose first field is the integer protocol version; \
                 the version gate reads before any op or payload); rebuild the injected \
                 agent against the same protocol spelling the crate documents",
            ),
            DeviceError::HotReloadAgentRefused { detail } => (
                codes::HOT_RELOAD_AGENT_REFUSED,
                format!("the hot-reload agent refused the delivery: {detail}"),
                "the injected agent answers the socket or refuses the delivery itself (an \
                 error reply carries the agent's own code and detail); check the agent \
                 process is running and listening on the socket the plan names, then retry \
                 the reload",
            ),
            DeviceError::HotReloadRecompileFailed { detail } => (
                codes::HOT_RELOAD_RECOMPILE_FAILED,
                format!("the replacement dylib recompile failed: {detail}"),
                "the replacement dylib comes from the module compile plus the dylib link \
                 (the compile rides swift_compile_argv, the link rides the ld64 seam with \
                 the rpath install name); fix the compile or link error the detail carries \
                 before retrying the reload",
            ),
            _ => return None,
        };
        Some((code, message, remediation.to_owned()))
    }
}

/// The `hbr-device` result alias: every failure is a typed [`DeviceError`].
pub type DeviceResult<T> = Result<T, DeviceError>;
