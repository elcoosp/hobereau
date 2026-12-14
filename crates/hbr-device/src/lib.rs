//! Device orchestration for hobereau (HM-88): the simulator run flow
//! with structured logs. The nouns ride the sanctioned `hbr-exec`
//! [`hbr_exec::ToolDriver`] seam — every simctl verb is a planned `xcrun simctl`
//! argv, the real spawn is the macOS lane, the scripted fake
//! ([`FakeSimctl`]) replays the recorded shapes at the T2 lane, and
//! hosts without the tool get typed refusals.
//!
//! # The surface
//!
//! - [`devices`] — the `simctl list devices --json` reader
//!   ([`devices::parse_device_list`], the typed
//!   [`devices::DeviceRecord`]/[`devices::DeviceState`]) and the
//!   deterministic destination resolver
//!   ([`devices::resolve_destination`]: the spec's id names the UDID
//!   directly, else the name matches against the highest runtime with
//!   a stable UDID tie-break — identical inputs resolve identically).
//! - [`simctl`] — the verb runner ([`SimctlRunner`]): list/boot/
//!   bootstatus/install/launch (console)/terminate/uninstall/privacy/
//!   openurl/push/screenshot/app-container/clone/delete, the
//!   `SIMCTL_CHILD_` env passing exactly through the request env, and
//!   the planned log-stream argv.
//! - [`logstream`] — the `os_log` JSON reader
//!   ([`parse_log_line`]/[`parse_log_stream`]): the console's JSON
//!   lines parse into typed [`LogEvent`]s (timestamp, process, pid,
//!   level, category, trace id, message) and render deterministically
//!   to the golden NDJSON ([`events_ndjson`]).
//! - [`run`] — the run flow ([`RunFlow::run`]: resolve → boot only if
//!   needed → install → launch → parse → terminate-on-interrupt) and
//!   the parallel flow ([`RunFlow::run_parallel`]: cloned devices,
//!   unconditional clone cleanup on exit).
//! - [`fake`] — the scripted fake simctl ([`FakeSimctl`]) the T2 pins
//!   and the example ride: in-memory device state, per-verb fault
//!   injection, and the deterministic argv journal.
//!
//! Plan pins, quoted verbatim from `milestones/HM-88.md`:
//!
//! > **A1** "run resolves a DestinationSpec to a simulator UDID
//! > deterministically (fixture device lists) and boots only if
//! > needed."
//!
//! > **A2** "run installs, launches and streams logs; log lines parse
//! > into structured events (golden from recorded os_log JSON)."
//!
//! > **A3** "Ctrl-C terminates the app and detaches cleanly (fault
//! > injection with fake simctl)."
//!
//! > **A4** "Parallel destinations use cloned devices and clean them
//! > up on exit."

pub mod devices;
pub mod error;
pub mod fake;
pub mod logstream;
pub mod run;
pub mod simctl;

pub use devices::{
    DeviceRecord, DeviceState, ResolvedDevice, parse_device_list, parse_runtime_version,
    resolve_destination,
};
pub use error::{DeviceError, DeviceResult};
pub use fake::FakeSimctl;
pub use logstream::{LogEvent, LogLevel, events_ndjson, parse_log_line, parse_log_stream};
pub use run::{Interrupt, RunFlow, RunOutcome, RunStatus};
pub use simctl::{SIMCTL_ARGV0, SIMCTL_CHILD_PREFIX, SimctlRunner};
