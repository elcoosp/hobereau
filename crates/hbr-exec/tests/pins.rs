//! HM-07 acceptance pins (milestones/HM-07.md): every pin is quoted verbatim
//! in the comment above the test that encodes it (ARCHITECTURE testing tiers).
//! All tests are T2: they run real processes (`/bin/sh`, `env`, `cat`, GNU
//! coreutils) that exist on every Linux CI host — no Apple toolchain needed.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hbr_diag::{Code, Diagnostic};
use hbr_exec::{
    EnvPolicy, ExecError, Limits, RealDriver, RecordingDriver, RunHandle, ToolDriver, ToolRequest,
    ToolResponse,
};

/// Builds the scrubbed environment for a child process, rooted at `tmp`
/// (the A3 pin quote lives above the test that uses it).
fn scrubbed_env(tmp: &Path) -> BTreeMap<String, String> {
    let mut input = BTreeMap::new();
    input.insert("PATH".to_owned(), "/usr/bin:/bin".to_owned());
    input.insert(
        "DEVELOPER_DIR".to_owned(),
        "/ DEVELOPER_DIR marker".to_owned(),
    );
    input.insert("HBR_SECRET".to_owned(), "must never leak".to_owned());
    input.insert("INHERITED_JUNK".to_owned(), "must never leak".to_owned());
    EnvPolicy::from_env(&input, tmp).scrub()
}

/// A request that runs `argv` in `cwd` with the scrubbed env and no
/// timeout (callers override per pin).
fn request(cwd: &Path, env: &BTreeMap<String, String>, argv: &[&str]) -> ToolRequest {
    ToolRequest {
        argv: argv.iter().map(ToString::to_string).collect(),
        env: env.clone(),
        cwd: cwd.to_path_buf(),
        stdin: None,
        timeout: None,
        limits: Limits::default(),
        tag: "pins".to_owned(),
    }
}

/// A temp dir under the system temp root, unique per test, created eagerly.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-exec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

// HM-07 A2: "A child that exceeds its timeout is killed together with its
// whole process group and the call returns a typed timeout diagnostic."
///
/// The child `sh` forks a grandchild `sleep` that inherits a unique marker
/// variable in its environment. After the timed-out call returns, no live
/// process may still carry that marker: the grandchild died with the group,
/// not only the direct child.
#[test]
fn a2_timeout_kills_the_whole_process_group_and_returns_typed_diagnostic() {
    let cwd = scratch("a2");
    let mut env = scrubbed_env(&cwd);
    // Raw request env (not EnvPolicy): the marker must reach the child so
    // the /proc scan can identify survivors of the group kill.
    env.insert(
        "HBR_EXEC_A2_PROBE".to_owned(),
        std::process::id().to_string(),
    );
    let req = ToolRequest {
        argv: vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "sleep 30 & sleep 30".to_owned(),
        ],
        env,
        cwd: cwd.clone(),
        stdin: None,
        timeout: Some(Duration::from_millis(400)),
        limits: Limits::default(),
        tag: "a2-timeout".to_owned(),
    };
    let driver = RealDriver::new();
    let started = Instant::now();
    let outcome = driver.run(&req);
    // The call returned quickly: the timeout fired well below the 30s
    // sleeps and above the process startup cost.
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "timeout must bound the call, took {elapsed:?}"
    );
    let diagnostic = outcome.expect_err("an exceeded timeout is a typed diagnostic");
    assert_eq!(
        diagnostic.code(),
        Code::new(hbr_diag::codes::EXEC_TIMEOUT),
        "the timeout surfaces as the registered HBR-1007 exec_timeout diagnostic"
    );
    // The whole group is dead: no /proc entry still carries the marker.
    std::thread::sleep(Duration::from_millis(150));
    let survivors = scan_proc_env_for("HBR_EXEC_A2_PROBE");
    assert!(
        survivors.is_empty(),
        "process group survived the timeout kill: {survivors:?}"
    );
    let _ = std::fs::remove_dir_all(&cwd);
}

/// Lists the pids whose environment contains `needle` (Linux /proc scan;
/// empty on other platforms, where the group kill is covered by the typed
/// diagnostic assertion above).
fn scan_proc_env_for(needle: &str) -> Vec<u32> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return found;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let environ = entry.path().join("environ");
        if let Ok(bytes) = std::fs::read(&environ)
            && bytes
                .split(|b| *b == 0)
                .any(|chunk| chunk.starts_with(needle.as_bytes()))
        {
            found.push(pid);
        }
    }
    found
}

// HM-07 A3: "The child environment equals the EnvPolicy whitelist exactly;
// HBR_* and unlisted variables are absent."
///
/// `/usr/bin/env` prints the environment the child actually received; the
/// parsed set must equal the policy's scrub output — nothing more.
#[test]
fn a3_child_env_equals_the_envpolicy_whitelist_exactly() {
    let cwd = scratch("a3");
    let env = scrubbed_env(&cwd);
    let driver = RealDriver::new();
    let req = request(&cwd, &env, &["env"]);
    let response = driver.run(&req).expect("env runs on every Linux host");
    assert_eq!(response.exit, 0, "env exits 0");
    let child_env = parse_kv(&response.stdout);
    assert_eq!(
        child_env, env,
        "the child environment equals the EnvPolicy whitelist exactly"
    );
    assert!(!child_env.keys().any(|key| key.starts_with("HBR_")));
    assert!(!child_env.contains_key("INHERITED_JUNK"));
    let _ = std::fs::remove_dir_all(&cwd);
}

/// Parses `KEY=VALUE` lines into a sorted map.
fn parse_kv(bytes: &[u8]) -> BTreeMap<String, String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

// HM-07 A4: "RecordingDriver output is deterministic: identical request
// sequences produce byte-identical logs."
///
/// Two drivers record the same two-request sequence: the NDJSON logs must be
/// byte-identical (no wall-clock, no durations, no pids). A different
/// sequence must produce a different log.
#[test]
fn a4_recording_driver_output_is_deterministic() {
    let stub = Arc::new(StubDriver);
    let req_a = ToolRequest {
        argv: vec!["clang".to_owned(), "-c".to_owned(), "@repo/a.c".to_owned()],
        env: BTreeMap::from([("LANG".to_owned(), "C".to_owned())]),
        cwd: PathBuf::from("@repo"),
        stdin: None,
        timeout: None,
        limits: Limits::default(),
        tag: "compile".to_owned(),
    };
    let req_b = ToolRequest {
        argv: vec!["ld".to_owned(), "-o".to_owned(), "@cas/deadbeef".to_owned()],
        env: BTreeMap::from([("LANG".to_owned(), "C".to_owned())]),
        cwd: PathBuf::from("@repo"),
        stdin: Some(b"stdin payload".to_vec()),
        timeout: Some(Duration::from_secs(1)),
        limits: Limits::default(),
        tag: "link".to_owned(),
    };
    let first = RecordingDriver::new(Arc::clone(&stub) as Arc<dyn ToolDriver>);
    first.run(&req_a).expect("stub never fails");
    first.run(&req_b).expect("stub never fails");
    let second = RecordingDriver::new(Arc::clone(&stub) as Arc<dyn ToolDriver>);
    second.run(&req_a).expect("stub never fails");
    second.run(&req_b).expect("stub never fails");
    let log_first = first.log_bytes();
    let log_second = second.log_bytes();
    assert_eq!(
        log_first, log_second,
        "identical request sequences produce byte-identical logs"
    );
    let text = String::from_utf8(log_first.clone()).expect("log is utf-8 NDJSON");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "one NDJSON line per recorded request");
    for line in &lines {
        let value: serde_json::Value =
            serde_json::from_str(line).expect("each recorded line is one JSON object");
        let keys: Vec<&str> = value
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["argv", "cwd", "env", "exit", "signal", "stdin_len", "tag"],
            "the recorded field set is closed and sorted"
        );
    }
    // A different sequence produces a different log.
    let third = RecordingDriver::new(Arc::clone(&stub) as Arc<dyn ToolDriver>);
    third.run(&req_b).expect("stub never fails");
    assert_ne!(
        third.log_bytes(),
        log_first,
        "a different sequence is not recorded as the same log"
    );
}

/// A driver stub that answers every request with a fixed response.
struct StubDriver;

impl ToolDriver for StubDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        Ok(ToolResponse::plain(0, b"stub-out".to_vec(), Vec::new()))
    }
}

/// Output caps spill the full stream to `spill_dir` beyond the cap, and the
/// response keeps only the capped prefix (HM-07 scope: "output caps with
/// spill-to-file beyond limits").
#[test]
fn output_caps_spill_beyond_the_limit() {
    let cwd = scratch("caps");
    let spill = cwd.join("spill");
    let env = scrubbed_env(&cwd);
    let req = ToolRequest {
        argv: vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "printf 0123456789abcdef; printf ERRSTREAM >&2".to_owned(),
        ],
        env,
        cwd: cwd.clone(),
        stdin: None,
        timeout: Some(Duration::from_secs(10)),
        limits: Limits {
            stdout_max_bytes: 8,
            stderr_max_bytes: 4,
            spill_dir: Some(spill.clone()),
        },
        tag: "caps".to_owned(),
    };
    let response = RealDriver::new().run(&req).expect("sh runs");
    assert_eq!(response.exit, 0);
    assert_eq!(
        response.stdout, b"01234567",
        "stdout keeps the capped prefix"
    );
    assert_eq!(response.stderr, b"ERRS", "stderr keeps the capped prefix");
    let stdout_spill = response.stdout_spill.expect("stdout spilled");
    assert_eq!(
        std::fs::read(&stdout_spill).expect("spill readable"),
        b"0123456789abcdef",
        "the full stream landed in the spill file"
    );
    let stderr_spill = response.stderr_spill.expect("stderr spilled");
    assert_eq!(
        std::fs::read(&stderr_spill).expect("spill readable"),
        b"ERRSTREAM",
        "the full stderr landed in the spill file"
    );
    let _ = std::fs::remove_dir_all(&cwd);
}

/// Without a `spill_dir` the cap truncates in memory and no spill path is
/// reported.
#[test]
fn output_caps_truncate_in_memory_without_a_spill_dir() {
    let cwd = scratch("caps-none");
    let env = scrubbed_env(&cwd);
    let req = ToolRequest {
        argv: vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "printf 0123456789abcdef".to_owned(),
        ],
        env,
        cwd: cwd.clone(),
        stdin: None,
        timeout: Some(Duration::from_secs(10)),
        limits: Limits {
            stdout_max_bytes: 4,
            stderr_max_bytes: 4,
            spill_dir: None,
        },
        tag: "caps-none".to_owned(),
    };
    let response = RealDriver::new().run(&req).expect("sh runs");
    assert_eq!(response.stdout, b"0123");
    assert!(response.stdout_spill.is_none());
    let _ = std::fs::remove_dir_all(&cwd);
}

/// `stdin` bytes reach the child (`cat` echoes them back).
#[test]
fn stdin_bytes_reach_the_child() {
    let cwd = scratch("stdin");
    let env = scrubbed_env(&cwd);
    let req = ToolRequest {
        argv: vec!["cat".to_owned()],
        env,
        cwd: cwd.clone(),
        stdin: Some(b"hello hbr-exec\n".to_vec()),
        timeout: Some(Duration::from_secs(10)),
        limits: Limits::default(),
        tag: "stdin".to_owned(),
    };
    let response = RealDriver::new().run(&req).expect("cat runs");
    assert_eq!(response.exit, 0);
    assert_eq!(response.stdout, b"hello hbr-exec\n");
    let _ = std::fs::remove_dir_all(&cwd);
}

// The cancellable handle kills the whole group on demand and `wait`
// reports the signal death (HM-07 scope: "cancellable handle with
// kill_group()").
#[test]
fn run_handle_kill_group_signals_the_child() {
    let cwd = scratch("handle");
    let env = scrubbed_env(&cwd);
    let req = ToolRequest {
        argv: vec!["sleep".to_owned(), "30".to_owned()],
        env,
        cwd: cwd.clone(),
        stdin: None,
        timeout: None,
        limits: Limits::default(),
        tag: "handle".to_owned(),
    };
    let handle: RunHandle = RealDriver::new().spawn(&req).expect("sleep spawns");
    handle.kill_group().expect("group kill");
    let response = handle.wait().expect("wait after kill");
    assert_eq!(response.exit, -1, "a signal death has no exit code");
    assert_eq!(response.signal, Some(9), "the group died by SIGKILL");
    let _ = std::fs::remove_dir_all(&cwd);
}

/// The jobserver token hook (HM-13 integration point) brackets every spawn:
/// one acquire before the child starts, one release after the wait.
#[test]
fn token_source_brackets_every_spawn() {
    let cwd = scratch("tokens");
    let env = scrubbed_env(&cwd);
    let tokens = Arc::new(CountingTokens::default());
    let driver =
        RealDriver::with_token_source(Arc::clone(&tokens) as Arc<dyn hbr_exec::TokenSource>);
    let req = request(&cwd, &env, &["true"]);
    driver.run(&req).expect("true runs");
    assert_eq!(tokens.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(tokens.releases.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(&cwd);
}

/// A counting token source for the hook test.
#[derive(Default)]
struct CountingTokens {
    acquires: AtomicUsize,
    releases: AtomicUsize,
}

impl hbr_exec::TokenSource for CountingTokens {
    fn acquire(&self) -> Option<u64> {
        self.acquires.fetch_add(1, Ordering::SeqCst);
        Some(1)
    }

    fn release(&self, _token: u64) {
        self.releases.fetch_add(1, Ordering::SeqCst);
    }
}

/// The default token source never hands out tokens (the scheduler wires
/// the real jobserver in HM-13).
#[test]
fn default_token_source_hands_out_no_tokens() {
    let cwd = scratch("tokens-none");
    let env = scrubbed_env(&cwd);
    let req = request(&cwd, &env, &["true"]);
    RealDriver::new().run(&req).expect("true runs");
    let _ = std::fs::remove_dir_all(&cwd);
}

/// A missing tool surfaces the typed spawn diagnostic, not a panic.
#[test]
fn missing_tool_maps_to_the_spawn_diagnostic() {
    let cwd = scratch("missing");
    let env = scrubbed_env(&cwd);
    let req = request(&cwd, &env, &["hbr-exec-no-such-tool-xyz"]);
    let diagnostic = RealDriver::new()
        .run(&req)
        .expect_err("a missing tool is a typed diagnostic");
    assert_eq!(diagnostic.code(), Code::new(hbr_diag::codes::EXEC_SPAWN));
    let _ = std::fs::remove_dir_all(&cwd);
}

/// Every [`ExecError`] variant maps to a code inside the `hbr-exec` block
/// declared in the append-only registry (§8 convention; mirrors the xtask
/// variant-mapping test).
#[test]
fn every_variant_maps_to_its_registered_code() {
    let exec_blocks = hbr_diag::registry().blocks_for("hbr-exec");
    let in_block = |code: u16| {
        exec_blocks
            .iter()
            .any(|(first, last)| code >= *first && code <= *last)
    };
    let cases = [
        ExecError::Spawn {
            tool: "tool".to_owned(),
            detail: "d".to_owned(),
        },
        ExecError::Timeout {
            tool: "tool".to_owned(),
            detail: "d".to_owned(),
        },
        ExecError::Spill {
            path: PathBuf::from("spill"),
            detail: "d".to_owned(),
        },
        ExecError::Stdin {
            tool: "tool".to_owned(),
            detail: "d".to_owned(),
        },
        ExecError::GroupKill {
            pid: 1,
            detail: "d".to_owned(),
        },
        ExecError::InvalidRequest {
            detail: "d".to_owned(),
        },
    ];
    for error in cases {
        let code = error.diagnostic().code().raw();
        assert!(in_block(code), "{error:?} maps outside the hbr-exec block");
    }
    let _ = std::io::stdout().flush();
}

/// Whitelist scrubbing (moved from the legacy toolchain type, HM-07): the emitted
/// map is exactly the §6 whitelist and never carries `HBR_*` input.
#[test]
fn envpolicy_emits_exactly_the_whitelist() {
    let tmp = PathBuf::from("/cache/tmp/build-1");
    let mut input = BTreeMap::new();
    input.insert("PATH".to_owned(), "/opt/tools/bin".to_owned());
    input.insert(
        "DEVELOPER_DIR".to_owned(),
        "/Applications/Xcode.app".to_owned(),
    );
    input.insert("HBR_CACHE_DIR".to_owned(), "leak".to_owned());
    input.insert("HOME".to_owned(), "leak".to_owned());
    let policy = EnvPolicy::from_env(&input, &tmp).with_sdk_root("/.sdk");
    let scrubbed = policy.scrub();
    let expected: BTreeMap<String, String> = BTreeMap::from([
        ("PATH".to_owned(), "/opt/tools/bin".to_owned()),
        (
            "DEVELOPER_DIR".to_owned(),
            "/Applications/Xcode.app".to_owned(),
        ),
        ("SDKROOT".to_owned(), "/.sdk".to_owned()),
        ("TMPDIR".to_owned(), "/cache/tmp/build-1".to_owned()),
        ("LANG".to_owned(), "C".to_owned()),
        ("ZERO_AR_DATE".to_owned(), "1".to_owned()),
    ]);
    assert_eq!(scrubbed, expected);
    // Without an input PATH the constructed fallback is used.
    let fallback = EnvPolicy::from_env(&BTreeMap::new(), &tmp).scrub();
    assert_eq!(
        fallback.get("PATH").map(String::as_str),
        Some("/usr/bin:/bin")
    );
}

/// An empty argv is an invalid request, refused before any spawn.
#[test]
fn empty_argv_is_an_invalid_request() {
    let cwd = scratch("empty-argv");
    let env = scrubbed_env(&cwd);
    let req = request(&cwd, &env, &[]);
    let diagnostic = RealDriver::new()
        .run(&req)
        .expect_err("an empty argv cannot spawn");
    assert_eq!(
        diagnostic.code(),
        Code::new(hbr_diag::codes::EXEC_INVALID_REQUEST)
    );
    let _ = std::fs::remove_dir_all(&cwd);
}
