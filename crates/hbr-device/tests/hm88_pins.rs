//! The HM-88 pin suite (`hbr-device`, the simulator orchestration and
//! run). The pins ride the real interfaces: the simctl verbs plan the
//! documented argv through the sanctioned `hbr-exec` `ToolDriver` seam,
//! the scripted [`FakeSimctl`] models the real tool's observable
//! behavior (state transitions, fault injection, journals), and the
//! recorded fixtures replay the documented JSON shapes.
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

use std::collections::BTreeMap;
use std::path::Path;

use hbr_device::{
    DeviceState, FakeSimctl, Interrupt, LogLevel, RunFlow, RunStatus, events_ndjson,
    parse_device_list, parse_log_stream, parse_runtime_version, resolve_destination,
};
use hbr_model::DestinationSpec;

/// The recorded fixtures (see `fixtures/device/provenance.md` for the
/// field-by-field sources).
const DEVICES: &str = include_str!("../../../fixtures/device/simctl-devices.json");
const STREAM: &str = include_str!("../../../fixtures/device/oslog-stream.jsonl");

/// The destination spec the flow pins: the fixture's `iPhone 15` name,
/// `OS=latest` (the highest runtime wins deterministically).
fn sim_spec(name: &str) -> DestinationSpec {
    DestinationSpec {
        platform: Some("iOS Simulator".to_owned()),
        generic: false,
        variant: None,
        arch: None,
        device: None,
        name: Some(name.to_owned()),
        id: None,
        os: Some("latest".to_owned()),
    }
}

/// **A1** "run resolves a `DestinationSpec` to a simulator UDID
/// deterministically (fixture device lists) and boots only if needed."
/// (T2): the resolution over the recorded fixture picks the
/// highest-runtime match (OS=latest) with the stable UDID tie-break,
/// the already-Booted device runs without any boot verb on the seam,
/// and the Shutdown device boots and waits on bootstatus.
#[test]
fn a1_t2_run_resolves_a_destinationspec_to_a_udid_deterministically_and_boots_only_if_needed() {
    let devices = parse_device_list(DEVICES).expect("the recorded list parses");
    // Deterministic: OS=latest takes the iOS 18.0 `iPhone 15` (the
    // same resolution twice, the same UDID).
    let first = resolve_destination(&sim_spec("iPhone 15"), &devices).expect("resolves");
    let second = resolve_destination(&sim_spec("iPhone 15"), &devices).expect("resolves");
    assert_eq!(first.record.udid, "33333333-3333-3333-3333-333333333333");
    assert_eq!(first.record.udid, second.record.udid);
    assert!(first.boot_needed);
    assert_eq!(
        parse_runtime_version(&first.record.runtime),
        Some((18, 0)),
        "the highest runtime wins"
    );

    // Boots only if needed: the Booted `iPhone 15 Pro` runs with no
    // boot verb; the Shutdown `iPhone 15` boots and waits.
    let fake_booted = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let flow_booted = RunFlow::new(&fake_booted);
    let outcome = flow_booted
        .run(
            &sim_spec("iPhone 15 Pro"),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &BTreeMap::new(),
            &Interrupt::new(),
        )
        .expect("the run completes");
    assert!(!outcome.booted_now);
    assert!(
        !fake_booted
            .argv_lines()
            .iter()
            .any(|line| line.contains("simctl boot ")),
        "an already-Booted device never boots: {:?}",
        fake_booted.argv_lines()
    );

    let fake_shutdown = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let outcome_shutdown = RunFlow::new(&fake_shutdown)
        .run(
            &sim_spec("iPhone 15"),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &BTreeMap::new(),
            &Interrupt::new(),
        )
        .expect("the run completes");
    assert!(outcome_shutdown.booted_now);
    let argv = fake_shutdown.argv_lines();
    assert!(
        argv.iter().any(|line| line.contains("simctl boot ")),
        "the resolved Shutdown device boots: {argv:?}"
    );
    assert!(
        argv.iter().any(|line| line.contains("simctl bootstatus ")),
        "the run waits for the boot to finish"
    );
}

/// **A2** "run installs, launches and streams logs; log lines parse
/// into structured events (golden from recorded `os_log` JSON)." (T2):
/// the run installs, launches with the console attached (the
/// `SIMCTL_CHILD_` env rides the request), and the console's recorded
/// `os_log` JSON lines parse into the structured events whose NDJSON
/// rendering matches the golden.
#[test]
fn a2_t2_run_installs_launches_and_streams_logs_with_structured_events() {
    let fake = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let child_env = BTreeMap::from([("LOGLEVEL".to_owned(), "debug".to_owned())]);
    let outcome = RunFlow::new(&fake)
        .run(
            &sim_spec("iPhone 15"),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &child_env,
            &Interrupt::new(),
        )
        .expect("the run completes");
    assert_eq!(outcome.events, 3, "the three recorded lines parse");
    let argv = fake.argv_lines();
    assert!(
        argv.iter()
            .any(|line| line.contains("simctl install ") && line.contains("/tmp/App.app")),
        "the install rides the seam: {argv:?}"
    );
    assert!(
        argv.iter()
            .any(|line| line.contains("simctl launch --console-pty ")),
        "the console launch rides the seam: {argv:?}"
    );

    // The structured events: the recorded lines parse with their typed
    // levels (the error line stays an error).
    let events = parse_log_stream(STREAM).expect("the recorded stream parses");
    assert_eq!(events[0].process, "OvernightTextEditor");
    assert_eq!(events[0].level, LogLevel::Default);
    assert_eq!(events[2].level, LogLevel::Error);

    // The golden: the deterministic NDJSON rendering matches the
    // checked-in golden (update with HBR_UPDATE_GOLDENS=1).
    let golden_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/goldens/hm88_events.ndjson"
    );
    let rendered = events_ndjson(&events);
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden_path, &rendered).expect("the golden updates");
    }
    let golden = std::fs::read_to_string(golden_path).expect("the events golden is present");
    assert_eq!(rendered, golden, "the parsed events match the golden");
}

/// **A3** "Ctrl-C terminates the app and detaches cleanly (fault
/// injection with fake simctl)." (T2): the raised interrupt makes the
/// flow terminate the launched app exactly once and detach — no verb
/// rides the seam after the terminate, and the outcome carries the
/// Interrupted status.
#[test]
fn a3_t2_ctrl_c_terminates_the_app_and_detaches_cleanly() {
    let fake = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let interrupt = Interrupt::new();
    interrupt.raise();
    let outcome = RunFlow::new(&fake)
        .run(
            &sim_spec("iPhone 15 Pro"),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &BTreeMap::new(),
            &interrupt,
        )
        .expect("the interrupted run completes");
    assert_eq!(outcome.status, RunStatus::Interrupted);
    let argv = fake.argv_lines();
    let terminates = argv
        .iter()
        .filter(|line| line.contains("simctl terminate "))
        .count();
    assert_eq!(terminates, 1, "one clean terminate, got {argv:?}");
    // Detach: the terminate is the last verb on the seam.
    let last = argv.last().expect("the journal is non-empty");
    assert!(
        last.contains("simctl terminate "),
        "the flow detaches after the terminate: {argv:?}"
    );

    // Fault injection: a failing terminate refuses typed (the fake's
    // fault models the tool's non-zero exit).
    let fake_fault = FakeSimctl::new(DEVICES, STREAM.to_owned());
    fake_fault.fail_next("terminate", 1, "the app is already gone");
    let refused = RunFlow::new(&fake_fault).run(
        &sim_spec("iPhone 15 Pro"),
        Path::new("/tmp/App.app"),
        "com.example.app",
        &BTreeMap::new(),
        &interrupt,
    );
    assert!(
        matches!(
            refused,
            Err(hbr_device::DeviceError::TerminateFailed { .. })
        ),
        "the injected terminate fault refuses typed"
    );
}

/// **A4** "Parallel destinations use cloned devices and clean them up
/// on exit." (T2): the parallel run clones one device per lane, the
/// lanes run on the clones, and every clone deletes on exit — the
/// cleanup rides the path even when a lane's verb faults.
#[test]
fn a4_t2_parallel_destinations_use_cloned_devices_and_clean_them_up_on_exit() {
    let fake = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let child_env = BTreeMap::new();
    let outcomes = RunFlow::new(&fake)
        .run_parallel(
            &sim_spec("iPhone 15"),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &child_env,
            &["hbr-run-a", "hbr-run-b"],
        )
        .expect("the parallel run completes");
    assert_eq!(outcomes.len(), 2);
    assert!(
        outcomes.iter().all(|outcome| outcome.booted_now),
        "each clone boots its own device"
    );

    // The clone journal: both clones created.
    assert_eq!(fake.cloned(), vec!["hbr-run-a", "hbr-run-b"]);
    // The cleanup journal: both clones deleted on exit.
    assert_eq!(fake.deleted().len(), 2);
    // The post-run device state carries no clone.
    let records = parse_device_list(&fake.devices_json()).expect("the state parses");
    assert!(
        records
            .iter()
            .all(|record| !record.name.starts_with("hbr-run")),
        "the clones left the device state: {:?}",
        records
            .iter()
            .map(|record| record.name.clone())
            .collect::<Vec<_>>()
    );
    // The argv order: clone ... delete (the cleanup rides last).
    let argv = fake.argv_lines();
    let first_clone = argv
        .iter()
        .position(|line| line.contains("simctl clone "))
        .expect("the clone rode the seam");
    let last_delete = argv
        .iter()
        .rposition(|line| line.contains("simctl delete "))
        .expect("the delete rode the seam");
    assert!(
        first_clone < last_delete,
        "the clones clean up after the lanes ran: {argv:?}"
    );

    // The cleanup rides the path on failure too: a faulted launch does
    // not skip the deletes.
    let fake_fault = FakeSimctl::new(DEVICES, STREAM.to_owned());
    fake_fault.fail_next("launch", 70, "the bundle is not installed");
    let refused = RunFlow::new(&fake_fault).run_parallel(
        &sim_spec("iPhone 15"),
        Path::new("/tmp/App.app"),
        "com.example.app",
        &child_env,
        &["hbr-run-a", "hbr-run-b"],
    );
    assert!(refused.is_err(), "the faulted lane refuses");
    assert_eq!(
        fake_fault.deleted().len(),
        2,
        "every clone deletes even on the faulted exit"
    );
}

/// The state strings round-trip the documented values (the tolerant
/// reader refuses undocumented states typed).
#[test]
fn the_device_state_wire_round_trips_the_documented_strings() {
    for wire in ["Shutdown", "Booting", "Booted"] {
        let state = DeviceState::from_wire(wire).expect("documented");
        assert_eq!(state.as_str(), wire);
    }
    assert_eq!(DeviceState::from_wire("Zombie"), None);
}
