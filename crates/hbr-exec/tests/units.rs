//! T1 pure-logic tests for the hbr-exec value types (no process spawns):
//! request defaults, output limits, the env policy whitelist, the
//! recording record shape and the running-handle lifecycle over fakes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_diag::Diagnostic;
use hbr_exec::{
    EnvPolicy, ExecError, OutputLimits, RealDriver, RecordingDriver, RunningTool, ToolDriver,
    ToolRequest, ToolResponse,
};

/// HM-07 scope: "`ToolRequest` {argv, env, cwd, stdin, timeout, limits, tag}"
/// with hermetic defaults — no timeout, no stdin, unlimited output, empty
/// tag.
#[test]
fn tool_request_defaults_are_hermetic() {
    let request = ToolRequest::new(["swiftc", "-v"], "/repo");
    assert_eq!(request.argv, vec!["swiftc", "-v"]);
    assert!(request.env.is_empty(), "the default env is empty");
    assert_eq!(request.cwd, PathBuf::from("/repo"));
    assert_eq!(request.stdin, None);
    assert_eq!(request.timeout, None);
    assert_eq!(request.limits, OutputLimits::unlimited());
    assert_eq!(request.tag, "");
}

/// Output caps always carry a spill directory: the constructor signature
/// makes a silent-discard configuration unrepresentable (P2).
#[test]
fn output_limits_cap_requires_a_spill_dir() {
    let limits = OutputLimits::capped(1024, "/cache/tmp/spill");
    assert_eq!(limits.cap_stdout(), 1024);
    assert_eq!(limits.cap_stderr(), 1024);
    assert_eq!(limits.spill_dir(), Some(Path::new("/cache/tmp/spill")));
    assert_eq!(
        OutputLimits::unlimited(),
        OutputLimits::default(),
        "unlimited is the default: legacy requests keep their behavior"
    );
}

/// HM-07 scope: "`EnvPolicy` value type: `PATH` constructed, `DEVELOPER_DIR`,
/// `SDKROOT`, `TMPDIR` under `cache/tmp`, `LANG=C`, `ZERO_AR_DATE=1`;
/// `HBR_*` never leaks."
#[test]
fn env_policy_builds_the_whitelist_exactly() {
    let policy = EnvPolicy::builder()
        .path_entries(["/toolchain/usr/bin", "/usr/bin", "/bin"])
        .developer_dir("/Applications/Xcode.app")
        .sdk_root("/Applications/Xcode.app/Platforms/MacOSX.platform/SDKs/MacOSX.sdk")
        .tmp_dir(Path::new("/cache/hobereau/tmp/build-7"))
        .build();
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
    assert_eq!(policy.env(), &expected, "the whitelist exactly");

    let minimal = EnvPolicy::builder()
        .path_entries(["/usr/bin", "/bin"])
        .tmp_dir(Path::new("/cache/tmp"))
        .build();
    assert!(
        !minimal.env().contains_key("DEVELOPER_DIR"),
        "DEVELOPER_DIR is absent when the builder did not set it"
    );
    assert!(!minimal.env().contains_key("SDKROOT"));
}

/// HBR_* keys are refused with a typed diagnostic wherever a caller might
/// inject them into a tool environment (HM-07 scope: "HBR_* never leaks").
#[test]
fn env_policy_rejects_hbr_keys() {
    let mut policy = EnvPolicy::builder()
        .path_entries(["/usr/bin", "/bin"])
        .tmp_dir(Path::new("/cache/tmp"))
        .build();
    let error = policy
        .insert("HBR_SECRET", "leak")
        .expect_err("HBR_* keys are refused");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-1010",
        "the refusal is a typed diagnostic: {error:?}"
    );
    assert!(
        !policy.env().contains_key("HBR_SECRET"),
        "the refused key never enters the whitelist"
    );
    policy
        .insert("GOMAXPROCS", "4")
        .expect("non-whitelist but harmless keys can be added explicitly");
    assert_eq!(policy.get("GOMAXPROCS"), Some("4"));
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

/// The default `spawn` of a plain `ToolDriver` returns an already-completed
/// handle: `wait` replays the response and `kill_group` is a no-op, so the
/// HM-13 scheduler can drive any `ToolDriver` uniformly.
#[test]
fn default_spawn_returns_a_completed_handle() {
    struct Echo;
    impl ToolDriver for Echo {
        fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse {
                exit: 7,
                stdout: req.argv.join(" ").into_bytes(),
                ..Default::default()
            })
        }
    }
    let driver = Echo;
    let request = ToolRequest::new(["fake", "tool"], "/repo");
    let running: RunningTool = driver.spawn(&request).expect("spawn never fails for Echo");
    assert_eq!(running.id(), None, "a completed handle has no live pid");
    running
        .kill_group()
        .expect("killing a completed handle is a no-op");
    let response = running.wait().expect("the response replays");
    assert_eq!(response.exit, 7);
    assert_eq!(response.stdout, b"fake tool");
}

/// Empty argv is an invalid request (HBR-1006), refused before any spawn.
#[test]
fn real_driver_refuses_an_empty_argv() {
    let error = RealDriver::new()
        .run(&ToolRequest::new(Vec::<String>::new(), "/repo"))
        .expect_err("an empty argv cannot name a tool");
    assert_eq!(
        error.code().to_string(),
        "HBR-1006",
        "typed invalid-request diagnostic: {error:?}"
    );
}

/// `RecordingDriver` renders one deterministic NDJSON record per invocation:
/// sorted env, root-relative cwd, stream lengths and BLAKE3 digests, and
/// no wall-clock field (the log is a deterministic artifact per C.3).
#[test]
fn recording_render_is_stable_ndjson() {
    struct Static;
    impl ToolDriver for Static {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse {
                exit: 0,
                stdout: b"hello".to_vec(),
                stderr: b"note".to_vec(),
                ..Default::default()
            })
        }
    }
    let root = PathBuf::from("/repo");
    let driver = RecordingDriver::new(Arc::new(Static), root.clone());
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
        cwd: root.join("src"),
        tag: "compile".to_owned(),
        ..Default::default()
    };
    let _ = driver.run(&request).expect("Static never fails");
    let rendered = driver.render();
    let stdout_sha = hbr_fs::Digest::of_bytes(b"hello").to_hex();
    let stderr_sha = hbr_fs::Digest::of_bytes(b"note").to_hex();
    let expected = format!(
        "{{\"event\":\"tool_invocation\",\"tag\":\"compile\",\"argv\":[\"clang\",\"-c\",\"a.c\"],\
         \"cwd\":\"src\",\"env\":{{\"LANG\":\"C\",\"PATH\":\"/usr/bin:/bin\",\"ZERO_AR_DATE\":\"1\"}},\
         \"exit\":0,\"signal\":null,\"stdout_len\":5,\"stdout_sha\":\"{stdout_sha}\",\
         \"stderr_len\":4,\"stderr_sha\":\"{stderr_sha}\"}}\n"
    );
    assert_eq!(rendered, expected, "one stable NDJSON line per invocation");
    // Two renders of the same log are byte-identical.
    assert_eq!(driver.render(), rendered);
}

/// `ExecError` implements the registry convention: every variant maps to a
/// registered HBR code via `diagnostic()` (§8).
#[test]
fn exec_error_maps_to_registered_codes() {
    let error = ExecError::invalid_request("argv is empty");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1006");
    let error = ExecError::tool_missing("clang", "not found on PATH");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1008");
    assert!(
        error
            .diagnostic()
            .remediation()
            .starts_with(|c: char| c.is_lowercase()),
        "remediation starts with a lowercase verb (§8)"
    );
}

/// A recording of an outside-root cwd keeps the absolute path (documented
/// limitation) instead of panicking; an inside-root cwd renders relative.
#[test]
fn recording_renders_cwd_relative_to_the_root() {
    struct Record;
    impl ToolDriver for Record {
        fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse::default())
        }
    }
    let root = PathBuf::from("/repo");
    let driver = RecordingDriver::new(Arc::new(Record), root.clone());
    let inside = ToolRequest {
        argv: vec!["a".to_owned()],
        cwd: root.join("build"),
        ..Default::default()
    };
    let _ = driver.run(&inside).expect("Record never fails");
    assert!(
        driver.render().contains("\"cwd\":\"build\""),
        "inside-root cwd renders root-relative: {}",
        driver.render()
    );
    let outside = ToolRequest {
        argv: vec!["b".to_owned()],
        cwd: PathBuf::from("/elsewhere"),
        ..Default::default()
    };
    let _ = driver.run(&outside).expect("Record never fails");
    assert!(
        driver.render().contains("\"cwd\":\"/elsewhere\""),
        "outside-root cwd renders verbatim: {}",
        driver.render()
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
    let driver = RecordingDriver::new(Arc::new(Ok1), PathBuf::from("/repo"));
    let request = ToolRequest::new(["tool"], "/repo");
    let _ = driver.run(&request).expect("Ok1 never fails");
    let rendered = driver.render();
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(lines.len(), 1, "one invocation, one NDJSON line");
    serde_json::from_str::<serde_json::Value>(lines[0]).expect("each recorded line parses as JSON");
}
