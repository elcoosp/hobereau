//! HM-07 acceptance pins (`milestones/HM-07.md`), each quoted verbatim in
//! the comment above the test that encodes it (ARCHITECTURE testing-tiers
//! convention). A1-A4 are T2: they run real (non-Apple) system tools that
//! exist on every Linux CI runner.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_diag::codes;
use hbr_diag::{Code, Diagnostic};
use hbr_exec::{
    EnvPolicy, JobToken, OutputLimits, RealDriver, RecordingDriver, ToolDriver, ToolRequest,
    ToolResponse,
};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-exec-pin-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The §6 whitelist for tests: the system tool directories plus a scratch
/// TMPDIR, so `/usr/bin/env` and `/bin/sh` resolve over the constructed
/// PATH.
fn test_policy(tmp: &Path) -> EnvPolicy {
    EnvPolicy::builder()
        .path_entries(["/usr/bin", "/bin"])
        .developer_dir("/fake/developer/dir")
        .tmp_dir(tmp)
        .build()
}

/// The deterministic in-test fake used as the inner driver of the
/// `RecordingDriver` (A4). Scripted responses keep the recorded log free of
/// any real-tool variation; `hbr-fixtures`' `FakeDriver` is the shared fake
/// for downstream crates (HM-08).
struct ScriptedFake {
    steps: Vec<(Vec<String>, ToolResponse)>,
}

impl ToolDriver for ScriptedFake {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let matched = self.steps.iter().find(|(pattern, _)| {
            req.argv.len() >= pattern.len()
                && pattern
                    .iter()
                    .zip(req.argv.iter())
                    .all(|(expected, actual)| expected == actual)
        });
        match matched {
            Some((_, response)) => Ok(response.clone()),
            None => Err(Diagnostic::new(
                Code::new(codes::EXEC_INVALID_REQUEST),
                format!("scripted fake has no step for: {}", req.argv.join(" ")),
                "add a scripted step matching the invocation argv prefix",
            )),
        }
    }
}

/// The deterministic policy for the recorded sequence: fixed fake paths so
/// no scratch dir or pid leaks into the golden log (A4 determinism).
fn golden_policy() -> EnvPolicy {
    EnvPolicy::builder()
        .path_entries(["/usr/bin", "/bin"])
        .developer_dir("/fake/developer/dir")
        .tmp_dir(Path::new("/cache/hobereau/tmp/build-0"))
        .build()
}

/// The fixed three-invocation sequence recorded by the A4 tests.
fn recorded_sequence(cwd: &Path) -> Vec<ToolRequest> {
    vec![
        ToolRequest {
            argv: vec![
                "swiftc".to_owned(),
                "-module-name".to_owned(),
                "app".to_owned(),
            ],
            env: golden_policy().env().clone(),
            cwd: cwd.to_path_buf(),
            tag: "compile".to_owned(),
            ..Default::default()
        },
        ToolRequest {
            argv: vec!["ld".to_owned(), "-o".to_owned(), "app".to_owned()],
            env: golden_policy().env().clone(),
            cwd: cwd.to_path_buf(),
            tag: "link".to_owned(),
            ..Default::default()
        },
        ToolRequest {
            argv: vec!["clang".to_owned(), "--version".to_owned()],
            env: golden_policy().env().clone(),
            cwd: cwd.join("src"),
            tag: "probe".to_owned(),
            ..Default::default()
        },
    ]
}

fn scripted_steps() -> Vec<(Vec<String>, ToolResponse)> {
    vec![
        (
            vec!["swiftc".to_owned()],
            ToolResponse {
                exit: 0,
                stdout: b"compiled\n".to_vec(),
                stderr: Vec::new(),
                ..Default::default()
            },
        ),
        (
            vec!["ld".to_owned()],
            ToolResponse {
                exit: 0,
                stdout: Vec::new(),
                stderr: b"linked\n".to_vec(),
                ..Default::default()
            },
        ),
        (
            vec!["clang".to_owned()],
            ToolResponse {
                exit: 0,
                stdout: b"clang version 1.0\n".to_vec(),
                stderr: Vec::new(),
                ..Default::default()
            },
        ),
    ]
}

/// HM-07 A1: "All process spawns in the workspace go through `ToolDriver`; a
/// repository test fails on `std::process::Command` outside `hbr-exec`
/// (`hbr-fs` cp helper removed by HM-05)."
///
/// The scan walks every crate's `src/`, `tests/`, `benches/` and
/// `examples/` trees plus `xtask/` and fails on any non-comment line
/// referencing `process::Command`. Exemptions, each with its rationale:
///
/// - `crates/hbr-exec/`: the sanctioned owner of the single spawn seam
///   (this is what the pin names).
/// - `xtask/src/`: repo automation invokes cargo itself under cargo's own
///   ambient environment (CI vars, `RUSTUP_HOME`, `CARGO_HOME`). The
///   exact-whitelist `EnvPolicy` is a product spawn contract for build tools,
///   not a cargo-invocation contract; the exemption is recorded in the PR
///   drift section (HM-07).
#[test]
fn a1_no_process_command_outside_hbr_exec() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root resolves");
    let scan_roots = [repo.join("crates"), repo.join("xtask")];
    let mut violations: Vec<String> = Vec::new();
    for root in scan_roots {
        for entry in walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_type().is_file())
        {
            let path = entry.path();
            let xtask = repo.join("xtask");
            if path.starts_with(&xtask) {
                // Documented exemption: repo automation invokes cargo under
                // cargo's own ambient environment (see the comment above).
                continue;
            }
            let crate_dir = path.components().find_map(|component| {
                let name = component.as_os_str().to_str()?;
                (name == "hbr-exec").then_some(name)
            });
            if crate_dir.is_some() {
                continue; // sanctioned owner of the spawn seam
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(path).expect("source file is readable");
            for (index, line) in text.lines().enumerate() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("//") {
                    continue; // prose may name the seam; code may not
                }
                if line.contains("process::Command") {
                    violations.push(format!("{}:{}: {line}", path.display(), index + 1));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "HM-07 A1: process spawns must ride the ToolDriver seam; offenders:\n{}",
        violations.join("\n")
    );
}

/// HM-07 A2: "A child that exceeds its timeout is killed together with its
/// whole process group and the call returns a typed timeout diagnostic."
///
/// The child is a shell that starts a background `sleep` (the observable
/// group member), records its pid, and waits. After the timeout the test
/// asserts the typed `HBR-1009` diagnostic; on Linux (the T2 platform per
/// ARCHITECTURE §10) it additionally polls `/proc` until the background
/// group member is gone, proving the kill reached beyond the direct child.
#[test]
fn a2_timeout_kills_the_whole_process_group() {
    let cwd = scratch("timeout");
    let driver = RealDriver::new();
    let request = ToolRequest {
        argv: vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            "sleep 60 & echo $! > child.pid; wait".to_owned(),
        ],
        env: test_policy(&cwd).env().clone(),
        cwd: cwd.clone(),
        timeout: Some(std::time::Duration::from_millis(400)),
        tag: "timeout-demo".to_owned(),
        ..Default::default()
    };

    let error = driver
        .run(&request)
        .expect_err("the 60s child exceeds the 400ms timeout");
    assert_eq!(
        error.code().to_string(),
        "HBR-1009",
        "the timeout is a typed diagnostic: {error:?}"
    );
    assert!(
        error.message().contains("killed with its process group"),
        "named condition: {:?}",
        error.message()
    );

    let pid_text = std::fs::read_to_string(cwd.join("child.pid"))
        .expect("the child recorded the background pid before hanging");
    let pid: u32 = pid_text.trim().parse().expect("pid text");

    // Linux is the T2 platform (ARCHITECTURE §10); /proc proves the group
    // kill reached the background member, not only the direct child.
    #[cfg(target_os = "linux")]
    {
        let proc_entry = PathBuf::from(format!("/proc/{pid}"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while proc_entry.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(
            !proc_entry.exists(),
            "the background process group member ({pid}) survived the group kill"
        );
    }
}

/// HM-07 A3: "The child environment equals the `EnvPolicy` whitelist exactly;
/// HBR_* and unlisted variables are absent."
///
/// `/usr/bin/env` (spawned directly, no shell that could add its own
/// variables) prints the child environment; the test compares it against
/// the policy map exactly. The cargo test harness ambient environment is
/// full of unlisted variables (CARGO_*, PATH, HOME), so an exact match
/// proves the driver stripped everything the whitelist does not contain.
#[test]
fn a3_child_env_equals_the_policy_whitelist_exactly() {
    let cwd = scratch("env");
    let policy = test_policy(&cwd.join("tmp"));
    let driver = RealDriver::new();
    let request = ToolRequest {
        argv: vec!["/usr/bin/env".to_owned()],
        env: policy.env().clone(),
        cwd: cwd.clone(),
        tag: "env-demo".to_owned(),
        ..Default::default()
    };

    let response = driver.run(&request).expect("env runs");
    assert_eq!(response.exit, 0, "env exits zero: {response:?}");

    let mut child_env: BTreeMap<String, String> = BTreeMap::new();
    let text = String::from_utf8(response.stdout).expect("env output is utf-8");
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            panic!("env printed a line without '=': {line:?}");
        };
        child_env.insert(key.to_owned(), value.to_owned());
    }
    assert_eq!(
        child_env,
        *policy.env(),
        "the child environment equals the EnvPolicy whitelist exactly"
    );
    assert!(
        !child_env.keys().any(|key| key.starts_with("HBR_")),
        "HBR_* variables are absent from the child environment"
    );
    for (key, value) in std::env::vars() {
        if key.starts_with("HBR_") {
            assert_ne!(
                child_env.get(&key).map(String::as_str),
                Some(value.as_str()),
                "an HBR_* variable of the parent process must not leak into the child"
            );
        }
    }
}

/// HM-07 A4: "`RecordingDriver` output is deterministic: identical request
/// sequences produce byte-identical logs."
#[test]
fn a4_recording_output_is_byte_identical_for_identical_sequences() {
    let render = || {
        let cwd = scratch("record");
        let driver = RecordingDriver::new(
            std::sync::Arc::new(ScriptedFake {
                steps: scripted_steps(),
            }),
            cwd.clone(),
        );
        for request in recorded_sequence(&cwd) {
            let _ = driver
                .run(&request)
                .expect("every scripted step matches its recorded request");
        }
        driver.render()
    };
    let first = render();
    let second = render();
    assert_eq!(
        first, second,
        "identical request sequences produce byte-identical logs"
    );
    // The deterministic log is also a golden: updates only with
    // HBR_UPDATE_GOLDENS=1 (hbr-fixtures golden harness, HM-08 A3).
    let golden = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/recording.ndjson");
    hbr_fixtures::golden_check_str(&golden, &first).expect("golden check");
}

/// The job hook is the HM-13 scheduler seam: one token per running tool,
/// released exactly when the invocation completes.
#[test]
fn job_hook_spans_the_invocation() {
    static ACQUIRED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static RELEASED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    struct CountingToken;
    impl JobToken for CountingToken {}
    impl Drop for CountingToken {
        fn drop(&mut self) {
            RELEASED.fetch_add(1, Ordering::SeqCst);
        }
    }

    let cwd = scratch("hook");
    let driver = RealDriver::new().with_job_hook(std::sync::Arc::new(|_request| {
        ACQUIRED.fetch_add(1, Ordering::SeqCst);
        Box::new(CountingToken)
    }));

    let request = ToolRequest {
        argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()],
        env: test_policy(&cwd).env().clone(),
        cwd: cwd.clone(),
        ..Default::default()
    };
    let running = driver.spawn(&request).expect("spawn");
    assert_eq!(
        ACQUIRED.load(Ordering::SeqCst),
        1,
        "one token is acquired while the tool runs"
    );
    let response = running.wait().expect("the child exits zero");
    assert_eq!(response.exit, 0);
    assert_eq!(
        (
            ACQUIRED.load(Ordering::SeqCst),
            RELEASED.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the token is released exactly when the invocation completes"
    );
}

/// Output caps spill the overflow to the request's spill directory instead
/// of losing it (P2: never silently skip).
#[test]
fn output_caps_spill_beyond_the_limit() {
    let cwd = scratch("caps");
    let spill = cwd.join("spill");
    let driver = RealDriver::new();
    let request = ToolRequest {
        argv: vec![
            "/bin/sh".to_owned(),
            "-c".to_owned(),
            "printf %s 0123456789".to_owned(),
        ],
        env: test_policy(&cwd).env().clone(),
        cwd: cwd.clone(),
        limits: OutputLimits::capped(4, spill.clone()),
        tag: "capped".to_owned(),
        ..Default::default()
    };

    let response = driver.run(&request).expect("the child runs");
    assert_eq!(response.stdout, b"0123", "the response holds the cap head");
    let spilled = std::fs::read(spill.join("capped.stdout")).expect("spill file");
    assert_eq!(spilled, b"456789", "the overflow lands in the spill file");
}
