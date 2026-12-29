//! Device orchestration for hobereau: the simulator run flow (HM-88)
//! and the physical-device path (HM-89). The nouns ride the sanctioned
//! `hbr-exec` [`hbr_exec::ToolDriver`] seam — every verb is a planned
//! argv (`xcrun simctl` / `xcrun devicectl`), the real spawn is the
//! macOS lane, the scripted fakes ([`FakeSimctl`], [`ReplayLink`])
//! replay the recorded shapes at the T2 lane, and hosts without the
//! tools get typed refusals.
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
//! - [`devicectl`] — the physical-device backend (HM-89): the
//!   [`DevicectlBackend`] verbs plan the documented argv through the
//!   spawn seam and parse the JSON the real tool's `--json-output`
//!   contract writes ([`parse_devicectl_list_json`],
//!   [`parse_devicectl_install_json`], [`parse_devicectl_launch_json`];
//!   the typed [`CoreDeviceRecord`] carries the identifier, the
//!   connection/device/hardware property groups); failures map to the
//!   typed diagnostics (HBR-1611..1613) and the parsed list renders
//!   deterministically ([`device_list_ndjson`], the A1 golden).
//! - [`select`] — the device selection ([`select_device`] over
//!   [`DeviceSelector`]): UDID and ECID match at most one hardware
//!   device, names may match several and refuse with every
//!   [`DeviceCandidate`] named (A2).
//! - [`gate`] — the profile-vs-device gate ([`gate_profile_for_device`]):
//!   before any verb contacts the device, the build's `.mobileprovision`
//!   parses through the real `hbr-sign` reader and must list the
//!   device's UDID (A4).
//! - [`debug`] — the debugging integration (HM-90): the generated
//!   lldb init ([`debug::generate_lldb_init`]: the `@repo` → checkout
//!   source-map, A1), the dSYM discovery ([`debug::discover_dsym`])
//!   and the stripped-binary gate ([`debug::debug_launch_spec`], A4).
//! - [`vscode`] — the VS Code documents (A3): the launch.json /
//!   tasks.json generation ([`vscode::generate_launch_json`],
//!   [`vscode::generate_tasks_json`]) and the schema validation
//!   ([`vscode::validate_against_schema`]).
//! - [`dap`] — the DAP adapter (A2): the base-protocol framing
//!   ([`encode_frame`]/[`decode_frame`]), the initialize/launch
//!   handshake with the generated configuration merge
//!   ([`merge_launch_arguments`]), the `lldb-dap` spawn
//!   ([`LldbDapProcess`], the real toolchain lane) and the replay
//!   lane ([`ReplayDapTransport`]/[`ReplayDebuggerSpawn`]).
//! - [`xctrace`] — the profiling wrapper (HM-95): the record plans spell
//!   the documented argv for launch, attach and device targets
//!   ([`xctrace::record_argv`], A1 golden), the export verb rides the
//!   documented Time Profiler `XPath`, and the template listing refuses
//!   unknown templates with every available one listed
//!   ([`xctrace::XctraceRunner::resolve_template`], A3).
//! - [`profile`] — the Time Profiler export reader and the speedscope
//!   converter (A2): the documented row shape parses
//!   ([`profile::parse_time_profile_export`], the reference nodes
//!   resolved through their originals), the symbolication map rides
//!   [`profile::symbolicate`], the conversion emits the sampled
//!   profiles ([`profile::to_speedscope`]) and the validator is the
//!   schema gate ([`profile::validate_speedscope`]).
//! - [`fake_xctrace`] — the scripted fake xctrace ([`FakeXctrace`])
//!   the T2 pins and the example ride: canned verb bodies, per-verb
//!   fault injection and spawn refusals, the argv journal.
//! - [`native`] — the native install path (A3, the spike-S6 go): the
//!   [`NativeInstaller`] speaks the real usbmuxd plist protocol, the
//!   AFC staging stream and the `installation_proxy` install stream over
//!   any [`DeviceLink`] — the [`UsbmuxdSocketLink`] opens the real
//!   daemon socket where it exists, the [`ReplayLink`] replays the
//!   recorded frame log byte-exactly at the T2 lane.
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
//!
//! Plan pins, quoted verbatim from `milestones/HM-89.md`:
//!
//! > **A1** "The devicectl backend parses recorded JSON for list,
//! > install and launch and maps failures to typed diagnostics
//! > (golden)."
//!
//! > **A2** "Device selection by name, UDID or ECID reports ambiguity
//! > with candidates."
//!
//! > **A3** "If go: the native backend installs an .ipa through
//! > usbmux/AFC/installation_proxy against a protocol-replay fake; if
//! > no-go the ADR records the gap."
//!
//! > **A4** "Installing a build signed with a profile not containing
//! > the device UDID fails with the matching explanation before
//! > contacting the device."

/// The byte cap for JSON parse inputs (16 MiB).
pub(crate) const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;

/// Refuses an input past [`MAX_JSON_BYTES`], naming the parse limit.
pub(crate) fn check_json_size(actual: usize) -> Result<(), String> {
    if actual > MAX_JSON_BYTES {
        return Err(format!(
            "the input is {} bytes over the {MAX_JSON_BYTES}-byte parse limit",
            actual - MAX_JSON_BYTES
        ));
    }
    Ok(())
}

pub mod dap;
pub mod debug;
pub mod devicectl;
pub mod devices;
pub mod error;
pub mod fake;
pub mod fake_agent;
pub mod fake_xctrace;
pub mod gate;
pub mod hot_reload;
pub mod logstream;
pub mod native;
pub mod profile;
pub mod reload;
pub mod run;
pub mod select;
pub mod simctl;
pub mod vscode;
pub mod xctrace;

pub use dap::{
    DapAdapter, DapMessage, DapSessionReport, DapTransport, DebuggerSpawn, LldbDapProcess,
    ReplayDapTransport, ReplayDebuggerSpawn, adapter_capabilities, decode_frame, encode_frame,
    merge_launch_arguments,
};
pub use debug::{
    DebugLaunchSpec, SOURCE_MAP_COMMAND, debug_launch_spec, discover_dsym, generate_lldb_init,
    is_stripped,
};
pub use devicectl::{
    ConnectionProperties, CopyReport, CoreDeviceRecord, DeviceList, DeviceProperties,
    DevicectlBackend, HardwareProperties, InfoReport, InstallReport, InstalledApplication,
    LaunchReport, LaunchedProcess, ResponseInfo, device_list_ndjson, parse_devicectl_copy_json,
    parse_devicectl_info_json, parse_devicectl_install_json, parse_devicectl_launch_json,
    parse_devicectl_list_json,
};
pub use devices::{
    DeviceRecord, DeviceState, ResolvedDevice, parse_device_list, parse_runtime_version,
    resolve_destination,
};
pub use error::{DeviceCandidate, DeviceError, DeviceResult};
pub use fake::FakeSimctl;
pub use fake_agent::{AgentFault, AgentHello, FakeAgent};
pub use fake_xctrace::FakeXctrace;
pub use gate::gate_profile_for_device;
pub use hot_reload::gate_hot_reload;
pub use logstream::{LogEvent, LogLevel, events_ndjson, parse_log_line, parse_log_stream};
pub use native::{DeviceLink, NativeInstallReport, NativeInstaller, ReplayLink, UsbmuxdSocketLink};
pub use profile::{
    ProfileFrame, ProfileSample, SPEEDSCOPE_EXPORTER, SPEEDSCOPE_SCHEMA, SymbolMap, TimeProfile,
    parse_time_profile_export, symbolicate, to_speedscope, validate_speedscope,
};
pub use reload::{
    AgentSocketLink, HOT_RELOAD_PROTOCOL, HotReloadRunner, ReloadLink, ReloadPlan, ReloadReport,
    frame, hello_body, load_body,
};
pub use run::{Interrupt, RunFlow, RunOutcome, RunStatus};
pub use select::{DeviceSelector, select_device};
pub use simctl::{SIMCTL_ARGV0, SIMCTL_CHILD_PREFIX, SimctlRunner};
pub use vscode::{
    LAUNCH_VERSION, LLDB_DAP_TYPE, LaunchConfiguration, TASKS_VERSION, TaskConfiguration,
    generate_launch_json, generate_tasks_json, launch_config_value, validate_against_schema,
    write_vscode_documents,
};
pub use xctrace::{
    RecordPlan, RecordTarget, TIME_PROFILE_XPATH, TOC_XPATH, TemplateInfo, XCTRACE_ARGV0,
    XctraceRunner, export_argv, parse_template_list, record_argv, toc_argv,
};
