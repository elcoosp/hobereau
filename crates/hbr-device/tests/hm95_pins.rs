//! The HM-95 pin suite (`hbr-device`, the xctrace wrapper and the
//! speedscope export). The pins ride the real interfaces: the record/
//! export/list verbs plan the documented argv through the sanctioned
//! `hbr-exec` [`hbr_exec::ToolDriver`] seam, the scripted
//! [`FakeXctrace`] models the real tool's observable behavior (per-verb
//! fault injection, spawn refusals, journals), and the recorded-shape
//! Time Profiler fixture parses into the speedscope profile the golden
//! pins. See `fixtures/device/xctrace-provenance.md` for the fixture's
//! field-by-field sources.
//!
//! Plan pins, quoted verbatim from `milestones/HM-95.md`:
//!
//! > **A1** "xctrace is invoked with documented argv for launch, attach
//! > and device targets (golden)."
//!
//! > **A2** "A recorded Time Profiler export converts to a valid
//! > speedscope profile with symbolicated frames (golden)."
//!
//! > **A3** "Missing templates or instruments produce a typed
//! > diagnostic listing the available templates."

use std::path::Path;

use hbr_device::{
    FakeXctrace, ProfileFrame, RecordPlan, RecordTarget, SymbolMap, TIME_PROFILE_XPATH,
    TimeProfile, XctraceRunner, parse_time_profile_export, to_speedscope, validate_speedscope,
};

/// The recorded-shape Time Profiler export fixture (see
/// `fixtures/device/xctrace-provenance.md` for the field-by-field
/// sources — the published capture's shape, post-Xcode-14.3
/// symbolicated backtraces).
const EXPORT: &str = include_str!("../../../fixtures/device/xctrace-time-profile.xml");

/// The golden argv transcript (update with `HBR_UPDATE_GOLDENS=1`).
const ARGV_GOLDEN: &str = include_str!("goldens/hm95_record_argv.txt");
/// The golden speedscope profile (update with `HBR_UPDATE_GOLDENS=1`).
const SPEEDSCOPE_GOLDEN: &str = include_str!("goldens/hm95_speedscope.json");

/// The fixture export converts to exactly the checked-in golden
/// (`HBR_UPDATE_GOLDENS=1` rewrites it).
fn rewrite_golden(name: &str, body: &str) {
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/").to_owned() + name;
        std::fs::write(path, body).expect("the golden rewrites");
    }
}

/// **A1** "xctrace is invoked with documented argv for launch, attach
/// and device targets (golden)." (T1): the three record plans spell
/// the man page's documented form — `--template`/`--output` first, the
/// optional `--device`, the optional `--time-limit` and
/// `--append-run`, and `--launch -- <program> [args...]` LAST (the man
/// page: "This option should be passed as the last one in the xctrace
/// command invocation"); `--attach` names the pid-or-name directly;
/// and the export/toc verbs spell the documented `--input`/`--xpath`
/// (`/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]`,
/// the predicate form the man page demonstrates). The joined argv
/// lines compare against the checked-in golden.
#[test]
fn a1_t1_xctrace_is_invoked_with_documented_argv_for_launch_attach_and_device_targets() {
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

    let lines = [
        hbr_device::record_argv(&launch)
            .expect("the launch plan plans")
            .join(" "),
        hbr_device::record_argv(&attach)
            .expect("the attach plan plans")
            .join(" "),
        hbr_device::record_argv(&device)
            .expect("the device plan plans")
            .join(" "),
        hbr_device::export_argv(Path::new("out/profile.trace"), TIME_PROFILE_XPATH).join(" "),
        hbr_device::toc_argv(Path::new("out/profile.trace")).join(" "),
    ];

    let body = format!("{}\n", lines.join("\n"));
    rewrite_golden("hm95_record_argv.txt", &body);
    assert_eq!(
        body, ARGV_GOLDEN,
        "the argv transcript drifted from the golden"
    );

    // The launch argv orders `--launch --` and the program LAST; the
    // attach argv carries no `--launch` and never mixes the two.
    let launch_argv = hbr_device::record_argv(&launch).expect("plans");
    let join = launch_argv
        .iter()
        .position(|a| a == "--launch")
        .expect("--launch present");
    assert!(
        join > launch_argv
            .iter()
            .position(|a| a == "--output")
            .expect("--output present")
    );
    assert_eq!(
        &launch_argv[join..join + 2],
        &["--launch".to_owned(), "--".to_owned()]
    );
    assert_eq!(
        launch_argv.last().expect("the program terminates"),
        "--warm"
    );
}

/// **A1** (T2, the real seam): the record verb runs the planned argv
/// through the [`ToolDriver`](hbr_exec::ToolDriver) seam — the fake's
/// journal records the exact argv the runner passed, `--launch` still
/// last (the fake sees the same argv the real xctrace would).
#[test]
fn a1_t2_the_record_verb_rides_the_spawn_seam_with_the_planned_argv() {
    let fake = FakeXctrace::new("Time Profiler\nAllocations\n", "", "<rows></rows>");
    let runner = XctraceRunner::new(&fake);
    let plan = RecordPlan {
        template: "Time Profiler".to_owned(),
        output: Path::new("out/profile.trace").to_path_buf(),
        device: Some("00008101-000A10481A42001E".to_owned()),
        time_limit: None,
        append_run: false,
        target: RecordTarget::Launch {
            program: "/tmp/app".to_owned(),
            args: vec!["--warm".to_owned()],
        },
    };
    runner.record(&plan).expect("the record verb runs");
    let lines = fake.argv_lines();
    assert_eq!(lines.len(), 1, "one journal entry");
    let argv: Vec<&str> = lines[0].split(' ').collect();
    assert_eq!(argv[0], "xcrun");
    assert_eq!(argv[1], "xctrace");
    assert_eq!(argv[2], "record");
    let launch_at = argv
        .iter()
        .position(|a| *a == "--launch")
        .expect("--launch present");
    assert_eq!(&argv[launch_at..launch_at + 2], &["--launch", "--"]);
    assert_eq!(*argv.last().expect("the args terminate"), "--warm");
}

/// **A2** "A recorded Time Profiler export converts to a valid
/// speedscope profile with symbolicated frames (golden)." (T2): the
/// recorded-shape fixture parses into the row model (sample-time in
/// nanoseconds, the `tid`/`pid` reference nodes resolved through the
/// originals, the post-14.3 symbolicated `<frame name addr>` frames),
/// the conversion emits one sampled profile per thread (the
/// root-first stack order speedscope's collapsed-stack convention
/// uses, weights in nanoseconds), `validate_speedscope` accepts its
/// own output (the schema gate), the frames carry the exported symbol
/// names, and the JSON equals the checked-in golden.
#[test]
fn a2_t2_a_recorded_time_profiler_export_converts_to_a_valid_speedscope_profile_with_symbolicated_frames()
 {
    let profile = parse_time_profile_export(EXPORT).expect("the fixture parses");
    assert_eq!(profile.samples.len(), 4, "every row is a sample");

    let json = to_speedscope(&profile).expect("the conversion converts");
    validate_speedscope(&json).expect("the converter's own output validates");

    // The symbolicated frames ride the profile: the fixture's exported
    // names appear in the shared frame pool, with the raw addresses
    // preserved nowhere as unnamed frames.
    let frames: Vec<&str> = json["shared"]["frames"]
        .as_array()
        .expect("frames array")
        .iter()
        .map(|f| f["name"].as_str().expect("a name"))
        .collect();
    for symbol in [
        "tiny_malloc_should_clear",
        "main",
        "szone_malloc_should_clear",
    ] {
        assert!(
            frames.contains(&symbol),
            "the symbolicated frame `{symbol}` rides the frame pool"
        );
    }

    let rendered = serde_json::to_string_pretty(&json).expect("the JSON renders");
    let body = format!("{rendered}\n");
    rewrite_golden("hm95_speedscope.json", &body);
    assert_eq!(
        body, SPEEDSCOPE_GOLDEN,
        "the speedscope profile drifted from the golden"
    );

    // Two threads in the fixture → two sampled profiles, in the
    // deterministic (pid, tid) order.
    let profiles = json["profiles"].as_array().expect("profiles array");
    assert_eq!(profiles.len(), 2, "one sampled profile per thread");
    assert_eq!(profiles[0]["type"].as_str(), Some("sampled"));
    assert_eq!(profiles[0]["unit"].as_str(), Some("nanoseconds"));
}

/// **A2** (T1, the pre-14.3 lane): a pre-Xcode-14.3 row carries only
/// raw `text-addresses`; the [`SymbolMap`] resolves them through the
/// dSYM-derived address→symbol table (the HM-48 dSYM action's
/// product), and an address with no entry renders as its hex form
/// (honest, never dropped).
#[test]
fn a2_t1_pre143_text_addresses_symbolicate_through_the_symbol_map() {
    let pre143 = r#"<rows>
  <row>
    <sample-time id="1" fmt="00:00.411.046">411046250</sample-time>
    <thread id="2" fmt="worker 0x627b"><tid id="3" fmt="0x627b">25211</tid></thread>
    <backtrace id="4" fmt="0x11d690681">
      <text-addresses id="5" fmt="frag 801">4788389505</text-addresses>
      <text-addresses id="6" fmt="frag 802">4788032064</text-addresses>
    </backtrace>
  </row>
</rows>"#;
    let profile = parse_time_profile_export(pre143).expect("the pre-14.3 shape parses");
    assert_eq!(profile.samples.len(), 1);
    let frames: &[ProfileFrame] = &profile.samples[0].frames;
    assert!(
        frames.iter().all(|f| f.name.is_none()),
        "pre-14.3 frames arrive unnamed"
    );

    let mut map = SymbolMap::default();
    map.insert(4_788_389_505, "leaf_fn".to_owned());
    let mut symbolicated_profile = profile.clone();
    hbr_device::symbolicate(&mut symbolicated_profile, &map);
    let symbolicated = &symbolicated_profile.samples[0].frames;
    assert_eq!(
        symbolicated[0].name.as_deref(),
        Some("leaf_fn"),
        "the mapped address resolves"
    );
    assert!(
        symbolicated[1].name.is_none(),
        "the unmapped address stays unnamed"
    );

    let json = to_speedscope(&profile).expect("converts");
    validate_speedscope(&json).expect("and validates");
    let names: Vec<String> = json["shared"]["frames"]
        .as_array()
        .expect("frames")
        .iter()
        .map(|f| f["name"].as_str().expect("a name").to_owned())
        .collect();
    assert!(
        names.iter().any(|n| n.starts_with("0x")),
        "the unmapped address renders as its hex form"
    );
}

/// **A3** "Missing templates or instruments produce a typed diagnostic
/// listing the available templates." (T2): `resolve_template` over the
/// fake's listing refuses an unknown template with the typed
/// `DeviceError::XctraceTemplateMissing` whose rendered message lists
/// every available template; a missing instrument (the tool cannot
/// spawn at all) maps to `DeviceError::XctraceUnavailable`; and a
/// non-zero `list templates` exit maps to
/// `DeviceError::XctraceVerbFailed`.
#[test]
fn a3_t2_missing_templates_or_instruments_produce_a_typed_diagnostic_listing_the_available_templates()
 {
    let fake = FakeXctrace::new("Time Profiler\nAllocations\nLeaksw\n", "", "");
    let runner = XctraceRunner::new(&fake);

    let err = runner
        .resolve_template("Core Animation FPS")
        .expect_err("the unknown template refuses");
    match &err {
        hbr_device::DeviceError::XctraceTemplateMissing { detail } => {
            assert!(
                detail.contains("Core Animation FPS"),
                "the request is named"
            );
            for available in ["Time Profiler", "Allocations", "Leaksw"] {
                assert!(
                    detail.contains(available),
                    "the available template `{available}` is listed: {detail}"
                );
            }
        }
        other => panic!("the typed template refusal, got: {other:?}"),
    }
    let diag = err.diagnostic();
    assert_eq!(
        diag.code().raw(),
        1627,
        "the registered code rides the refusal"
    );

    // The instrument missing entirely: the spawn refuses (the
    // xctrace delegation cannot run on this host).
    let missing = FakeXctrace::new("Time Profiler\n", "", "");
    missing.refuse_next("list templates", "no such file: xctrace");
    let runner = XctraceRunner::new(&missing);
    let err = runner
        .list_templates()
        .expect_err("the missing instrument refuses");
    assert!(
        matches!(err, hbr_device::DeviceError::XctraceUnavailable { .. }),
        "the typed spawn refusal, got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1625);

    // The verb failing (non-zero exit) maps to the verb failure.
    let failing = FakeXctrace::new("", "", "");
    failing.fail_next("list templates", 69, "error: no devices found");
    let runner = XctraceRunner::new(&failing);
    let err = runner
        .list_templates()
        .expect_err("the failed verb refuses");
    match &err {
        hbr_device::DeviceError::XctraceVerbFailed { detail } => {
            assert!(
                detail.contains("no devices found"),
                "the captured stderr rides"
            );
        }
        other => panic!("the typed verb failure, got: {other:?}"),
    }
    assert_eq!(err.diagnostic().code().raw(), 1626);
}

/// The parse and validation refusals are typed too: a row without a
/// `sample-time` refuses [`DeviceError::TraceExportUnreadable`]
/// (HBR-1628), and a hand-mangled profile (a frame index outside the
/// pool, samples/weights length disagreement) refuses
/// [`DeviceError::SpeedscopeProfileInvalid`] (HBR-1629).
#[test]
fn the_parse_and_validation_refusals_are_typed() {
    let broken = r#"<rows>
  <row>
    <thread id="2"><tid id="3">7</tid></thread>
  </row>
</rows>"#;
    let err = parse_time_profile_export(broken).expect_err("the shapeless row refuses");
    assert!(
        matches!(err, hbr_device::DeviceError::TraceExportUnreadable { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1628);

    let good = to_speedscope(&TimeProfile {
        samples: Vec::new(),
    })
    .expect_err("the empty profile refuses to convert");

    let _ = good;
    let mut json = to_speedscope(&parse_time_profile_export(EXPORT).expect("the fixture parses"))
        .expect("converts");
    // A frame index outside the pool.
    json["profiles"][0]["samples"][0][0] = serde_json::json!(99);
    let err = validate_speedscope(&json).expect_err("the stray index refuses");
    assert!(
        matches!(
            err,
            hbr_device::DeviceError::SpeedscopeProfileInvalid { .. }
        ),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1629);

    // Samples/weights length disagreement.
    let mut json = to_speedscope(&parse_time_profile_export(EXPORT).expect("the fixture parses"))
        .expect("converts");
    json["profiles"][0]["weights"]
        .as_array_mut()
        .expect("weights")
        .pop();
    let err = validate_speedscope(&json).expect_err("the length disagreement refuses");
    assert!(
        matches!(
            err,
            hbr_device::DeviceError::SpeedscopeProfileInvalid { .. }
        ),
        "got: {err:?}"
    );
}

/// The T3 real-tool tier (`#[cfg(feature = "corpus")] #[ignore]` per
/// A.12, CI owns the run on a macOS image): the REAL `xcrun xctrace
/// list templates` through the sanctioned spawn seam — the listing
/// parses (the tool's own template names), and the same runner's
/// `resolve_template` accepts one of them. Skipped where xctrace is
/// absent (Linux): the T2 lanes above own the behavior there.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real xctrace: needs the macOS toolchain's xctrace; run with --ignored"]
fn t3_the_real_xctrace_lists_its_templates_through_the_spawn_seam() {
    let runner = XctraceRunner::new(hbr_exec::RealDriver::new());
    let templates = runner.list_templates().expect("the real tool lists");
    assert!(
        !templates.is_empty(),
        "the tool carries its bundled templates"
    );
    let name = templates[0].name.clone();
    let resolved = runner.resolve_template(&name).expect("the name resolves");
    assert_eq!(resolved.name, name);
}
