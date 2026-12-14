//! The `hbr-device` error type and its mapping into [`Diagnostic`]s
//! (`HBR-1601`..`HBR-1610` from HM-88; the codes are appended to the
//! registry's hbr-device block, never reused).

use hbr_diag::{Code, Diagnostic};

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
    /// on this host (HM-88).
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
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The `hbr-device` result alias: every failure is a typed [`DeviceError`].
pub type DeviceResult<T> = Result<T, DeviceError>;
