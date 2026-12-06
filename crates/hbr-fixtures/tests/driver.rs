//! HM-08 `FakeDriver` contract tests.
//!
//! Plan pin (milestones/HM-08.md A2): "`FakeDriver` drives a scripted
//! multi-tool compile with zero real tool invocations; unmatched argv
//! fails the test with an argv diff." The suite predates HM-08 (v1 HM-05
//! era) and now pins the v2 seam: the trait, request and response types
//! are the hbr-exec ones (HM-07).
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fixtures::{FakeDriver, ScriptStep, ToolDriver, ToolRequest, ToolResponse};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-fixtures-driver-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn req(argv: &[&str], cwd: &std::path::Path) -> ToolRequest {
    ToolRequest {
        argv: argv.iter().map(ToString::to_string).collect(),
        env: [("LANG".to_string(), "C".to_string())]
            .into_iter()
            .collect(),
        cwd: cwd.to_path_buf(),
        ..Default::default()
    }
}

fn scripted_compile() -> Vec<ScriptStep> {
    vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse {
                exit: 0,
                stdout: b"Compiling App\n".to_vec(),
                stderr: Vec::new(),

                ..Default::default()
            },
        )
        .creates("build/App.o", b"fake swift object bytes"),
        ScriptStep::new(
            &["clang", "-c", "foo.c"],
            ToolResponse {
                exit: 0,
                stdout: Vec::new(),
                stderr: b"note: fake clang\n".to_vec(),

                ..Default::default()
            },
        )
        .creates("build/foo.o", b"fake clang object bytes"),
        ScriptStep::new(
            &["ld", "-o", "build/App"],
            ToolResponse {
                exit: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),

                ..Default::default()
            },
        )
        .creates("build/App", b"fake linked binary"),
    ]
}

#[test]
fn a2_scripted_multi_tool_compile_returns_recorded_responses() {
    let cwd = scratch("multi");
    let driver = FakeDriver::new(scripted_compile());

    let swiftc = driver
        .run(&req(
            &["swiftc", "-module-name", "App", "src/main.swift"],
            &cwd,
        ))
        .expect("swiftc step matches");
    assert_eq!(swiftc.exit, 0);
    assert_eq!(swiftc.stdout, b"Compiling App\n");
    assert_eq!(swiftc.stderr, Vec::<u8>::new());

    let clang = driver
        .run(&req(&["clang", "-c", "foo.c", "-o", "build/foo.o"], &cwd))
        .expect("clang step matches");
    assert_eq!(clang.stderr, b"note: fake clang\n");

    let ld = driver
        .run(&req(
            &["ld", "-o", "build/App", "build/App.o", "build/foo.o"],
            &cwd,
        ))
        .expect("ld step matches");
    assert_eq!(ld.exit, 0);
}

#[test]
fn a2_zero_real_tool_invocations_responses_are_scripted_bytes() {
    // Every response byte comes from the recorded script; nothing is spawned.
    // A real swiftc/clang/ld would emit tool-version-dependent output, so
    // byte equality with the recorded script proves zero real invocations.
    let cwd = scratch("zero-real");
    let driver = FakeDriver::new(scripted_compile());
    for argv in [
        vec!["swiftc", "-module-name", "App", "src/main.swift"],
        vec!["clang", "-c", "foo.c"],
        vec!["ld", "-o", "build/App"],
    ] {
        let response = driver.run(&req(&argv, &cwd)).expect("scripted step");
        assert_eq!(response.exit, 0);
    }
    let created = cwd.join("build/App");
    assert_eq!(
        std::fs::read(&created).expect("created file is scripted bytes"),
        b"fake linked binary"
    );
}

#[test]
fn a2_invocation_log_records_every_call_in_order() {
    let cwd = scratch("log");
    let driver = FakeDriver::new(scripted_compile());
    driver
        .run(&req(
            &["swiftc", "-module-name", "App", "src/main.swift"],
            &cwd,
        ))
        .expect("first call");
    driver
        .run(&req(&["clang", "-c", "foo.c"], &cwd))
        .expect("second call");

    let log = driver.invocations();
    assert_eq!(log.len(), 2, "every invocation is recorded");
    assert_eq!(
        log[0].argv,
        ["swiftc", "-module-name", "App", "src/main.swift"]
    );
    assert_eq!(log[1].argv, ["clang", "-c", "foo.c"]);
    assert_eq!(log[0].cwd, cwd, "cwd is recorded verbatim");
    assert_eq!(log[0].env.get("LANG").map(String::as_str), Some("C"));
}

#[test]
fn a2_created_files_land_relative_to_cwd() {
    let cwd = scratch("created");
    let driver = FakeDriver::new(scripted_compile());
    driver
        .run(&req(
            &["swiftc", "-module-name", "App", "src/main.swift"],
            &cwd,
        ))
        .expect("swiftc step");
    let object = cwd.join("build/App.o");
    assert_eq!(
        std::fs::read(&object).expect("scripted file exists"),
        b"fake swift object bytes"
    );
}

#[test]
fn a2_unmatched_argv_fails_with_an_argv_diff() {
    let cwd = scratch("unmatched");
    let driver = FakeDriver::new(scripted_compile());

    let error = driver
        .run(&req(&["clang", "-c", "never.c"], &cwd))
        .expect_err("no scripted step prefixes this argv");
    let diagnostic = error;
    assert_eq!(diagnostic.code().to_string(), "HBR-0301");
    assert!(
        diagnostic
            .message()
            .starts_with("fake driver has no scripted response for argv"),
        "message names the invocation: {:?}",
        diagnostic.message()
    );
    let detail = diagnostic
        .context()
        .get("detail")
        .expect("the argv diff rides in the detail context");
    assert!(
        detail.contains("argv diff"),
        "the failure carries an argv diff: {detail}"
    );
    // `clang -c never.c` shares its first two segments with the scripted
    // clang step, so the diff names the first genuinely mismatching one.
    assert!(
        detail.contains("argv[2]: expected 'foo.c', actual 'never.c'"),
        "the diff names the first mismatching segment: {detail}"
    );

    // A different program shares nothing with any pattern: argv[0] diff.
    let error = driver
        .run(&req(&["swift-format", "--version"], &cwd))
        .expect_err("no scripted step starts with swift-format");
    let detail = error
        .context()
        .get("detail")
        .expect("the argv diff rides in the detail context");
    assert!(
        detail.contains("argv[0]: expected 'swiftc', actual 'swift-format'"),
        "the diff names argv[0] when no prefix is shared: {detail}"
    );

    // Empty script: every invocation is unmatched, diff has no candidate.
    let empty = FakeDriver::new(Vec::new());
    let error = empty
        .run(&req(&["swiftc", "--version"], &cwd))
        .expect_err("empty script matches nothing");
    assert_eq!(error.code().to_string(), "HBR-0301");
    assert!(
        error
            .context()
            .get("detail")
            .expect("diff present")
            .contains("script is empty"),
        "empty-script diff says so: {:?}",
        error.context().get("detail")
    );
}

#[test]
fn a2_repeated_invocations_reuse_their_step() {
    let cwd = scratch("repeat");
    let driver = FakeDriver::new(scripted_compile());
    for _ in 0..3 {
        let response = driver
            .run(&req(&["clang", "-c", "foo.c"], &cwd))
            .expect("pattern steps are reusable");
        assert_eq!(response.exit, 0);
    }
    assert_eq!(driver.invocations().len(), 3, "log grows per invocation");
}
