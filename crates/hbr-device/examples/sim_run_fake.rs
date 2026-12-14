//! The HM-88 runnable demo: the simulator run flow against the
//! scripted fake simctl — the deterministic destination resolution
//! (`OS=latest` takes the highest runtime), the boot-if-needed step,
//! the install and the console launch with `SIMCTL_CHILD_` env
//! passing, the `os_log` JSON console lines parsed into structured
//! events (the golden NDJSON), the interrupt that terminates the app
//! exactly once and detaches, and the parallel run through cloned
//! devices with the unconditional cleanup. Uses fakes on Linux (the
//! scripted fake); the real simctl spawn rides the macOS lane.
//!
//! Run: `cargo run -p hbr-device --example sim_run_fake`.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_device::{
    DeviceRecord, FakeSimctl, Interrupt, LogLevel, RunFlow, RunOutcome, RunStatus, events_ndjson,
    parse_log_stream, parse_runtime_version, resolve_destination,
};
use hbr_model::DestinationSpec;

/// The recorded fixtures (see `fixtures/device/provenance.md`).
const DEVICES: &str = include_str!("../../../fixtures/device/simctl-devices.json");
const STREAM: &str = include_str!("../../../fixtures/device/oslog-stream.jsonl");

/// The destination the demo resolves: the highest-runtime `iPhone 15`.
fn demo_spec() -> DestinationSpec {
    DestinationSpec {
        platform: Some("iOS Simulator".to_owned()),
        generic: false,
        variant: None,
        arch: None,
        device: None,
        name: Some("iPhone 15".to_owned()),
        id: None,
        os: Some("latest".to_owned()),
    }
}

/// The demo's child env (one `SIMCTL_CHILD_` variable rides).
fn demo_env() -> BTreeMap<String, String> {
    BTreeMap::from([("LOGLEVEL".to_owned(), "debug".to_owned())])
}

fn main() {
    // The scripted fake simctl: in-memory device state from the
    // recorded fixture, the console output from the recorded os_log
    // JSON lines, per-verb fault injection and the argv journal.
    let fake = FakeSimctl::new(DEVICES, STREAM.to_owned());
    println!(
        "fake simctl: {} device records",
        DEVICES.matches("udid").count()
    );

    // 1. The deterministic resolution (A1): `OS=latest` takes the
    // highest runtime, so the iOS 18.0 iPhone 15 wins over the 17.5
    // one — every time.
    let devices = hbr_device::parse_device_list(DEVICES).expect("the recorded list parses");
    let resolved = resolve_destination(&demo_spec(), &devices).expect("the spec resolves");
    let record: &DeviceRecord = &resolved.record;
    println!(
        "resolve: iPhone 15 (OS=latest) -> {} (runtime {}, state {}, boot needed: {})",
        record.udid,
        parse_runtime_version(&record.runtime)
            .map(|(major, minor)| format!("{major}.{minor}"))
            .unwrap_or_default(),
        record.state.as_str(),
        resolved.boot_needed
    );

    // 2. The full run (A1/A2): boot only if needed, install, launch
    // with the console attached, parse the console lines into
    // structured events.
    let flow = RunFlow::new(&fake);
    let outcome: RunOutcome = flow
        .run(
            &demo_spec(),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &demo_env(),
            &Interrupt::new(),
        )
        .expect("the run completes");
    println!(
        "run: udid {} booted_now {} events {} status {:?}",
        outcome.udid, outcome.booted_now, outcome.events, outcome.status
    );
    let events = parse_log_stream(STREAM).expect("the recorded stream parses");
    println!("events (golden NDJSON):");
    for line in events_ndjson(&events).lines() {
        println!("  {line}");
    }
    let levels = events.iter().map(|event| event.level).collect::<Vec<_>>();
    assert!(
        levels.contains(&LogLevel::Error),
        "the recorded error parses"
    );

    // 3. The interrupt (A3): raise before the run; the flow terminates
    // exactly once and detaches.
    let fake_interrupt = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let interrupt = Interrupt::new();
    interrupt.raise();
    let interrupted = RunFlow::new(&fake_interrupt)
        .run(
            &demo_spec(),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &demo_env(),
            &interrupt,
        )
        .expect("the interrupted run completes");
    assert_eq!(interrupted.status, RunStatus::Interrupted);
    let terminated: Vec<_> = fake_interrupt
        .argv_lines()
        .into_iter()
        .filter(|line| line.contains("simctl terminate"))
        .collect();
    println!(
        "interrupt: {} terminate call(s), status {:?}",
        terminated.len(),
        interrupted.status
    );
    assert_eq!(terminated.len(), 1, "one clean terminate, then detach");

    // 4. The parallel run (A4): two clones, the lanes, and the
    // unconditional cleanup (the deletes ride the exit path).
    let fake_parallel = FakeSimctl::new(DEVICES, STREAM.to_owned());
    let outcomes = RunFlow::new(&fake_parallel)
        .run_parallel(
            &demo_spec(),
            Path::new("/tmp/App.app"),
            "com.example.app",
            &demo_env(),
            &["hbr-run-a", "hbr-run-b"],
        )
        .expect("the parallel run completes");
    for outcome in &outcomes {
        println!(
            "parallel lane: clone {} events {} {:?}",
            outcome.udid, outcome.events, outcome.status
        );
    }
    println!(
        "cleanup: cloned {:?}, deleted {:?}",
        fake_parallel.cloned(),
        fake_parallel.deleted()
    );
    assert_eq!(
        fake_parallel.deleted().len(),
        fake_parallel.cloned().len(),
        "every clone deletes on exit"
    );
}
