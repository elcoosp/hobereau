//! The HM-95 runnable demo: the profiling lane against the scripted
//! fake xctrace — the three documented record plans (launch, attach,
//! device target) spelling their man-page argv, the template listing
//! resolved through the tool (`list templates`), the typed refusal
//! that lists every available template when the requested one is
//! unknown (A3), the Time Profiler export through the documented
//! `XPath`, and the conversion to a valid speedscope profile with the
//! symbolicated frames (A2). Uses fakes on Linux (the scripted
//! fake); the real xctrace spawn rides the macOS lane.
//!
//! Run: `cargo run -p hbr-device --example xctrace_plan`.

use std::path::Path;

use hbr_device::{
    FakeXctrace, RecordPlan, RecordTarget, TIME_PROFILE_XPATH, XctraceRunner,
    parse_time_profile_export, to_speedscope, validate_speedscope,
};

/// The recorded-shape export fixture (see
/// `fixtures/device/xctrace-provenance.md`).
const EXPORT: &str = include_str!("../../../fixtures/device/xctrace-time-profile.xml");

fn main() {
    // The three documented record plans (A1): launch, attach, device.
    let launch = RecordPlan {
        template: "Time Profiler".to_owned(),
        output: Path::new("out/profile.trace").to_path_buf(),
        device: None,
        time_limit: Some("5s".to_owned()),
        append_run: false,
        target: RecordTarget::Launch {
            program: "/tmp/app".to_owned(),
            args: vec!["--warm".to_owned()],
        },
    };
    let attach = RecordPlan {
        template: "Time Profiler".to_owned(),
        output: Path::new("out/attach.trace").to_path_buf(),
        device: None,
        time_limit: None,
        append_run: false,
        target: RecordTarget::Attach {
            target: "4242".to_owned(),
        },
    };
    let device = RecordPlan {
        template: "Time Profiler".to_owned(),
        output: Path::new("out/device.trace").to_path_buf(),
        device: Some("00008101-000A10481A42001E".to_owned()),
        time_limit: None,
        append_run: true,
        target: RecordTarget::Launch {
            program: "/tmp/app".to_owned(),
            args: Vec::new(),
        },
    };
    for plan in [&launch, &attach, &device] {
        let argv = hbr_device::record_argv(plan).expect("the plan is valid");
        println!("record argv: {}", argv.join(" "));
    }
    println!(
        "export argv: {}",
        hbr_device::export_argv(Path::new("out/profile.trace"), TIME_PROFILE_XPATH).join(" ")
    );

    // The template listing and the A3 refusal, through the fake's
    // canned `list templates` body (the real tool on the macOS lane).
    let fake = FakeXctrace::new("Time Profiler\nAllocations\nLeaksw\n", "", EXPORT);
    let runner = XctraceRunner::new(&fake);
    let resolved = runner
        .resolve_template("Time Profiler")
        .expect("the template lists");
    println!("resolved template: {}", resolved.name);
    match runner.resolve_template("Core Animation FPS") {
        Err(err) => println!("typed refusal: {err}"),
        Ok(_) => unreachable!("the unknown template refuses"),
    }

    // The recording (the fake replays the canned stdout) and the
    // export→speedscope conversion (A2).
    let trace = runner.record(&launch).expect("the record verb runs");
    println!("recorded trace: out/profile.trace (stdout: {trace:?})");
    let export = runner
        .export_time_profile(Path::new("out/profile.trace"))
        .expect("the export verb runs");
    let profile = parse_time_profile_export(&export).expect("the export parses");
    let json = to_speedscope(&profile).expect("the conversion converts");
    validate_speedscope(&json).expect("the converter's own output validates");
    println!(
        "speedscope profile: {} profile(s), {} frame(s) — valid per the file-format schema",
        json["profiles"].as_array().map_or(0, Vec::len),
        json["shared"]["frames"].as_array().map_or(0, Vec::len),
    );
    println!("write it out with `serde_json::to_writer` (the pins' golden pins the exact bytes)");
}
