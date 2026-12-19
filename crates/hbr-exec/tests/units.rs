//! T1 pure-logic tests for the hbr-exec value types (no process spawns):
//! request defaults, output limits, the env-policy construction contract,
//! object safety, the invalid-request refusal, the error-code mapping and
//! the recording record shape. The A2/A3/A4 spawn-level pins live in
//! `tests/pins.rs`; the repository-wide spawn seam lives in
//! `tests/repo_spawn_seam.rs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_diag::Diagnostic;
use hbr_exec::{
    EnvPolicy, ExecError, Limits, RealDriver, RecordingDriver, ToolDriver, ToolRequest,
    ToolResponse,
};

/// HM-07 scope: "`ToolRequest` {argv, env, cwd, stdin, timeout, limits, tag}"
/// with neutral defaults — empty env, no stdin, no timeout, default limits;
/// the tag is the constructor's stable log label.
#[test]
fn tool_request_defaults_are_hermetic() {
    let request = ToolRequest::new(&["swiftc", "-v"], "/repo", "compile");
    assert_eq!(request.argv, vec!["swiftc", "-v"]);
    assert!(request.env.is_empty(), "the default env is empty");
    assert_eq!(request.cwd, PathBuf::from("/repo"));
    assert_eq!(request.stdin, None);
    assert_eq!(request.timeout, None);
    assert_eq!(request.limits, Limits::default());
    assert_eq!(request.tag, "compile");
}

/// Output caps default to 64 MiB per stream with no spill directory
/// (truncation instead), and an explicit spill configuration round-trips
/// through the public fields — the orchestrator decides where full streams
/// land (HM-07 scope: "output caps with spill-to-file beyond limits").
#[test]
fn output_limits_default_to_caps_without_spill() {
    let default = Limits::default();
    assert_eq!(default.stdout_max_bytes, 64 * 1024 * 1024);
    assert_eq!(default.stderr_max_bytes, 64 * 1024 * 1024);
    assert_eq!(default.spill_dir, None, "no spill configured by default");

    let with_spill = Limits {
        stdout_max_bytes: 1024,
        stderr_max_bytes: 2048,
        spill_dir: Some(PathBuf::from("/cache/tmp/spill")),
    };
    assert_eq!(with_spill.stdout_max_bytes, 1024);
    assert_eq!(with_spill.stderr_max_bytes, 2048);
    assert_eq!(
        with_spill.spill_dir.as_deref(),
        Some(Path::new("/cache/tmp/spill"))
    );
}

/// HM-07 scope: "`EnvPolicy` value type: `PATH` constructed, `DEVELOPER_DIR`,
/// `SDKROOT`, `TMPDIR` under `cache/tmp`, `LANG=C`, `ZERO_AR_DATE=1`;
/// `HBR_*` never leaks." The live constructor is `from_env` plus the
/// `with_*` overrides; `scrub` emits exactly the whitelist.
#[test]
fn env_policy_builds_the_whitelist_exactly() {
    let raw: BTreeMap<String, String> = [
        ("PATH", "/toolchain/usr/bin:/usr/bin:/bin"),
        ("DEVELOPER_DIR", "/Applications/Xcode.app"),
        ("HBR_SECRET", "must-not-leak"),
        ("GOMAXPROCS", "4"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    let policy = EnvPolicy::from_env(&raw, Path::new("/cache/hobereau/tmp/build-7"))
        .with_sdk_root("/Applications/Xcode.app/Platforms/MacOSX.platform/SDKs/MacOSX.sdk");
    let expected: BTreeMap<String, String> = [
        ("PATH", "/toolchain/usr/bin:/usr/bin:/bin"),
        ("DEVELOPER_DIR", "/Applications/Xcode.app"),
        (
            "SDKROOT",
            "/Applications/Xcode.app/Platforms/MacOSX.platform/SDKs/MacOSX.sdk",
        ),
        ("TMPDIR", "/cache/hobereau/tmp/build-7"),
        ("LANG", "C"),
        ("ZERO_AR_DATE", "1"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    assert_eq!(policy.scrub(), expected, "the whitelist exactly");

    // Everything the orchestrator uses itself (`HBR_*`) and every other
    // unlisted variable is dropped at construction: they cannot leak.
    let scrubbed = policy.scrub();
    assert!(
        !scrubbed.keys().any(|key| key.starts_with("HBR_")),
        "HBR_* never reaches a tool child: {scrubbed:?}"
    );
    assert!(!scrubbed.contains_key("GOMAXPROCS"));

    let minimal = EnvPolicy::from_env(&BTreeMap::new(), Path::new("/cache/tmp"));
    let env = minimal.scrub();
    assert!(
        !env.contains_key("DEVELOPER_DIR"),
        "DEVELOPER_DIR is absent when the probe did not resolve one"
    );
    assert!(!env.contains_key("SDKROOT"));
    assert_eq!(
        env.get("PATH").map(String::as_str),
        Some("/usr/bin:/bin"),
        "an empty raw env falls back to the conservative PATH"
    );
}

/// The trait stays object-safe and sync: downstream crates (hbr-swiftpm,
/// hbr-link, the HM-13 scheduler) hold `Arc<dyn ToolDriver>`.
#[test]
fn tool_driver_is_object_safe_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Arc<dyn ToolDriver>>();
    assert_send_sync::<RealDriver>();
    assert_send_sync::<RecordingDriver>();
}

/// `ToolDriver::run` is the uniform one-shot seam: any driver behind
/// `Arc<dyn ToolDriver>` returns the response directly (the HM-13
/// scheduler parallelizes on its worker pool, not with handles).
#[test]
fn trait_object_run_is_the_uniform_seam() {
    struct Echo;
    impl ToolDriver for Echo {
        fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse::plain(7, req.argv.join(" "), ""))
        }
    }
    let driver: Arc<dyn ToolDriver> = Arc::new(Echo);
    let request = ToolRequest::new(&["fake", "tool"], "/repo", "test");
    let response = driver.run(&request).expect("spawn never fails for Echo");
    assert_eq!(response.exit, 7);
    assert_eq!(response.stdout, b"fake tool");
    assert_eq!(response.signal, None, "a normal exit claims no signal");
}

/// Empty argv is an invalid request (HBR-1011), refused before any spawn.
#[test]
fn real_driver_refuses_an_empty_argv() {
    let error = RealDriver::new()
        .run(&ToolRequest::new(&[], "/repo", "test"))
        .expect_err("an empty argv cannot name a tool");
    assert_eq!(
        error.code().to_string(),
        "HBR-1011",
        "typed invalid-request diagnostic: {error:?}"
    );
}

/// `ExecError` implements the registry convention: every variant maps to a
/// registered HBR code via `diagnostic()` (§8).
#[test]
fn exec_error_maps_to_registered_codes() {
    let invalid = ExecError::InvalidRequest {
        detail: "argv is empty".to_owned(),
    };
    assert_eq!(invalid.diagnostic().code().to_string(), "HBR-1011");
    let spawn = ExecError::Spawn {
        tool: "clang".to_owned(),
        detail: "not found on PATH".to_owned(),
    };
    assert_eq!(spawn.diagnostic().code().to_string(), "HBR-1006");
    assert!(
        spawn
            .diagnostic()
            .remediation()
            .starts_with(|c: char| c.is_lowercase()),
        "remediation starts with a lowercase verb (§8)"
    );
    assert_eq!(
        spawn
            .diagnostic()
            .context()
            .get("origin")
            .map(String::as_str),
        Some("hbr-exec")
    );
}

/// `RecordingDriver` renders one deterministic NDJSON record per invocation:
/// sorted keys, the sorted env map, stream payloads recorded by absence
/// (only the request shape and the exit observation appear) and no
/// wall-clock field (the log is a deterministic artifact per C.3).
#[test]
fn recording_render_is_stable_ndjson() {
    struct Static;
    impl ToolDriver for Static {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse::plain(0, b"hello".to_vec(), b"note".to_vec()))
        }
    }
    let driver = RecordingDriver::new(Arc::new(Static));
    let request = ToolRequest {
        argv: vec!["clang".to_owned(), "-c".to_owned(), "a.c".to_owned()],
        env: [
            ("LANG", "C"),
            ("PATH", "/usr/bin:/bin"),
            ("ZERO_AR_DATE", "1"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect::<BTreeMap<_, _>>(),
        cwd: PathBuf::from("/repo/src"),
        tag: "compile".to_owned(),
        ..Default::default()
    };
    let _ = driver.run(&request).expect("Static never fails");
    let rendered = String::from_utf8(driver.log_bytes()).expect("the log is UTF-8");
    let expected = "{\"argv\":[\"clang\",\"-c\",\"a.c\"],\
                    \"cwd\":\"/repo/src\",\
                    \"env\":{\"LANG\":\"C\",\"PATH\":\"/usr/bin:/bin\",\"ZERO_AR_DATE\":\"1\"},\
                    \"exit\":0,\"signal\":null,\"stdin_len\":null,\"tag\":\"compile\"}\n";
    assert_eq!(rendered, expected, "one stable NDJSON line per invocation");
    // Two renders of the same log are byte-identical.
    assert_eq!(driver.log_bytes(), rendered.as_bytes());
}

/// Stream payloads never enter the record: only the request shape and the
/// exit observation do, so a recording leaks no tool output content.
#[test]
fn recording_record_never_carries_stream_payloads() {
    struct Loud;
    impl ToolDriver for Loud {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse::plain(0, "SECRET-STDOUT", "SECRET-STDERR"))
        }
    }
    let driver = RecordingDriver::new(Arc::new(Loud));
    let request = ToolRequest::new(&["tool"], "/repo", "test").with_stdin("SECRET-STDIN");
    let _ = driver.run(&request).expect("Loud never fails");
    let rendered = String::from_utf8(driver.log_bytes()).expect("the log is UTF-8");
    assert!(!rendered.contains("SECRET"), "no payload leaks: {rendered}");
    assert!(
        rendered.contains("\"stdin_len\":12"),
        "stdin is recorded by length only: {rendered}"
    );
}

/// The mutex-protected log keeps concurrent invocations ordered by
/// completion without interleaving partial lines.
#[test]
fn recording_accumulates_whole_lines() {
    struct Ok1;
    impl ToolDriver for Ok1 {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse::default())
        }
    }
    let driver = RecordingDriver::new(Arc::new(Ok1));
    let request = ToolRequest::new(&["tool"], "/repo", "test");
    let _ = driver.run(&request).expect("Ok1 never fails");
    let rendered = String::from_utf8(driver.log_bytes()).expect("the log is UTF-8");
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(lines.len(), 1, "one invocation, one NDJSON line");
    serde_json::from_str::<serde_json::Value>(lines[0]).expect("each recorded line parses as JSON");
}
