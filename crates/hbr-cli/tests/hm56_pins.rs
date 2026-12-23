//! HM-56 acceptance pins (`milestones/HM-56.md`) over the REAL `hobereau`
//! binary (A.12 T2): the A1 byte-identical build, the `daemon
//! status|stop|logs` surface and the daemon-hosted build evidence. The
//! A2/A3/A4 daemon-level pins live in `crates/hbr-daemon/tests/hm56_pins.rs`
//! over the real `hobereaud` binary.
//!
//! Plan pins exercised here:
//! - A1: "A CLI invocation with a compatible daemon performs the build in
//!   the daemon; with a missing or incompatible daemon it performs the
//!   identical build in-process with byte-identical outputs."
//! - Scope: "daemon status|stop|logs".

#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hbr_exec::{RealDriver, ToolDriver, ToolRequest};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    // Short: the daemon's socket path must fit SUN_LEN (104 bytes on macOS).
    let short: String = label.chars().take(8).collect();
    let dir = std::env::temp_dir().join(format!("h56-{short}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Copies the `examples/hello-macos` demo app (inputs only) into `root`.
fn install_demo_app(root: &Path) {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/hello-macos")
        .canonicalize()
        .expect("the hello-macos demo app exists");
    for entry in walk_files(&source) {
        let relative = entry.strip_prefix(&source).expect("entry under source");
        let target = root.join(relative);
        std::fs::create_dir_all(target.parent().expect("parent")).expect("dir");
        std::fs::copy(&entry, &target).expect("file copy");
    }
}

/// Every file under `root`, sorted, as absolute paths.
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The fake developer dir skeleton (the toolchain layout the probe
/// expects, with SDK settings that fail closed): the tools are written
/// as real executable scripts by [`scripted_developer_dir`].
fn fake_developer_dir(label: &str) -> PathBuf {
    let dir = scratch(label);
    let usr_bin = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("usr/bin");
    let sdk = dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/usr/lib");
    std::fs::create_dir_all(&sdk).expect("sdk dir");
    std::fs::write(sdk.join("libSystem.tbd"), b"fake tbd").expect("sdk file");
    std::fs::write(
        dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("sdk settings written");
    dir
}

/// The bin target (the real `hobereau`).
const HOBEREAU: &str = "CARGO_BIN_EXE_hobereau";

/// Deterministic fake-tool blobs (valid Mach-O fixtures): the scripts
/// decode them with `base64 -d`, so a REAL tool invocation through the
/// real binary produces the same bytes the injected `FakeDriver` writes —
/// every stage of the pipeline (compile, link, bundle) sees the same
/// inputs it sees in-process.
fn fixture_blobs() -> (String, String, String) {
    let object = hbr_fixtures::macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = hbr_fixtures::macho_object(b"HelloApp linked binary").expect("fixture fits");
    let module = b"HelloApp interface".to_vec();
    (b64(&object), b64(&module), b64(&binary))
}

/// Base64 (single line, no wrap) of `bytes`.
fn b64(bytes: &[u8]) -> String {
    // A tiny local base64 so the test carries no new dependency.
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map_or(0, |b| u32::from(*b));
        let b2 = chunk.get(2).map_or(0, |b| u32::from(*b));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// A fake developer dir whose tools are REAL executable scripts emitting
/// the deterministic fixture blobs (the daemon-hosted and in-process
/// builds both run the real binary, whose tool children really execute).
fn scripted_developer_dir(label: &str) -> PathBuf {
    let dir = fake_developer_dir(label);
    let usr_bin = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    let (object, module, binary) = fixture_blobs();
    std::fs::write(
        usr_bin.join("swiftc"),
        format!(
            "#!/bin/sh\n\
             mkdir -p build/HelloApp/Sources/HelloApp\n\
             printf '{object}' | base64 -d > build/HelloApp/Sources/HelloApp/Hello.o\n\
             printf '{module}' | base64 -d > build/HelloApp/HelloApp.swiftmodule\n\
             exit 0\n"
        ),
    )
    .expect("swiftc script written");
    std::fs::write(
        usr_bin.join("ld"),
        format!(
            "#!/bin/sh\n\
             mkdir -p build/bin\n\
             printf '{binary}' | base64 -d > build/bin/HelloApp\n\
             exit 0\n"
        ),
    )
    .expect("ld script written");
    for tool in ["swiftc", "ld"] {
        let path = usr_bin.join(tool);
        let mut permissions = std::fs::metadata(&path).expect("tool exists").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("tool made executable");
    }
    dir
}

/// The invocation env for one build run: the fake toolchain, a per-root
/// cache, and the daemon knobs. `no_daemon` pins the in-process path.
fn build_env(
    developer_dir: &Path,
    root: &Path,
    daemon_socket_dir: Option<&Path>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "HBR_DEVELOPER_DIR".to_owned(),
        developer_dir.display().to_string(),
    );
    env.insert(
        "HBR_CACHE_DIR".to_owned(),
        root.join("cache").display().to_string(),
    );
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    if let Some(dir) = daemon_socket_dir {
        env.insert(
            "HBR_DAEMON_SOCKET_DIR".to_owned(),
            dir.display().to_string(),
        );
        env.insert("HBR_DAEMON_IDLE_SECS".to_owned(), "120".to_owned());
    } else {
        env.insert("HBR_NO_DAEMON".to_owned(), "1".to_owned());
    }
    env
}

/// Runs the real binary with `env` and returns (exit, stdout bytes).
fn run_binary(
    bin: &str,
    args: &[&str],
    cwd: &Path,
    env: &BTreeMap<String, String>,
) -> (i32, Vec<u8>, Vec<u8>) {
    let mut command_argv = vec![bin.to_owned()];
    command_argv.extend(args.iter().map(|arg| (*arg).to_owned()));
    let request = ToolRequest {
        argv: command_argv,
        env: env.clone(),
        cwd: cwd.to_path_buf(),
        stdin: None,
        timeout: Some(std::time::Duration::from_secs(120)),
        limits: hbr_exec::Limits::default(),
        tag: "hm56-e2e".to_owned(),
    };
    let response = RealDriver::new()
        .run(&request)
        .expect("the real binary runs");
    (response.exit, response.stdout, response.stderr)
}

/// Every file under `root`, sorted, as (relative path, bytes, mode) — the
/// byte-identical comparison unit.
fn tree_snapshot(root: &Path) -> Vec<(String, Vec<u8>, u32)> {
    let mut stack = vec![root.to_path_buf()];
    let mut out = Vec::new();
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("under root");
                let bytes = std::fs::read(&path).expect("file read");
                let mode = std::fs::metadata(&path)
                    .expect("metadata")
                    .permissions()
                    .mode();
                out.push((relative.display().to_string(), bytes, mode & 0o777));
            }
        }
    }
    out.sort();
    out
}

/// HM-56 A1: "A CLI invocation with a compatible daemon performs the build
/// in the daemon; with a missing or incompatible daemon it performs the
/// identical build in-process with byte-identical outputs."
///
/// Both runs go through the REAL binary with really-executed fake tools:
/// the in-process run pins `HBR_NO_DAEMON=1`, the daemon run auto-spawns
/// the daemon (the CLI-binary serve fallback) and hosts the build there.
/// The stdout bytes and the whole `build/` tree must be byte-identical,
/// and the daemon's `builds_hosted` counter proves the build ran in the
/// daemon — twice, because the child build's OWN consult never happens
/// (the no-daemon guard).
#[test]
fn a1_daemon_hosted_build_is_byte_identical_to_in_process() {
    let bin = std::env::var(HOBEREAU).expect("the binary target is built");

    // Run A: the in-process build (missing daemon → identical in-process;
    // here the guard pins it explicitly so the run is deterministic).
    let root_a = scratch("hm56-a1-inproc");
    let dev_a = scripted_developer_dir("hm56-a1-inproc-dev");
    install_demo_app(&root_a);
    let env_a = build_env(&dev_a, &root_a, None);
    let (exit_a, stdout_a, stderr_a) = run_binary(&bin, &["build", "--json"], &root_a, &env_a);
    assert_eq!(exit_a, 0, "the in-process build exits 0: {stderr_a:?}");
    let tree_a = tree_snapshot(&root_a.join("build"));
    assert!(
        tree_a
            .iter()
            .any(|(path, _, _)| path.contains("HelloApp.app")),
        "the build tree carries the assembled bundle"
    );

    // Run B: the daemon-hosted build (no daemon running → the client
    // auto-spawns one through its own binary, then hosts the build).
    let root_b = scratch("hm56-a1-daemon");
    let dev_b = scripted_developer_dir("hm56-a1-daemon-dev");
    install_demo_app(&root_b);
    let socket_dir_b = root_b.join("daemon-runtime");
    let env_b = build_env(&dev_b, &root_b, Some(&socket_dir_b));
    let (exit_b, stdout_b, stderr_b) = run_binary(&bin, &["build", "--json"], &root_b, &env_b);
    assert_eq!(exit_b, 0, "the daemon-hosted build exits 0: {stderr_b:?}");

    // Byte-identical stdout (the child's verbatim bytes), modulo the
    // per-run provenance the report legitimately carries: `build_id` and
    // the journal path are unique per RUN by design (the journal is the
    // per-build evidence A2 rides), so the comparison normalizes them and
    // compares everything else — the digests, the selection, the targets —
    // byte-for-byte.
    let normalize = |bytes: &[u8]| {
        let mut report: serde_json::Value =
            serde_json::from_slice(bytes).expect("the build stdout is one JSON object");
        report["build_id"] = serde_json::Value::Null;
        report["journal"] = serde_json::Value::Null;
        // HM-60 A3 attaches the per-phase `timing` object to every build
        // JSON (machine-readable); the `dur_ms` values are wall-clock
        // deltas (Entry `ts_ms` is observational, never keyed), so they are
        // per-run provenance alongside `build_id`/`journal` and normalized
        // out of the byte-identity comparison.
        report["timing"] = serde_json::Value::Null;
        serde_json::to_vec(&report).expect("re-serialize")
    };
    assert_eq!(
        normalize(&stdout_a),
        normalize(&stdout_b),
        "the daemon-hosted report is byte-identical to the in-process report          (modulo the per-run build_id and journal path)"
    );
    // ... and byte-identical outputs (the whole build tree, bytes + modes).
    let tree_b = tree_snapshot(&root_b.join("build"));
    assert_eq!(
        tree_a.len(),
        tree_b.len(),
        "the two runs produced the same file count"
    );
    for (a, b) in tree_a.iter().zip(tree_b.iter()) {
        assert_eq!(a.0, b.0, "same relative path");
        assert_eq!(a.1, b.1, "byte-identical {} (in-process vs daemon)", a.0);
        assert_eq!(a.2, b.2, "same mode {}", a.0);
    }

    // The build ran IN the daemon: the status document proves it.
    let socket_dir = socket_dir_b.clone();
    let env_status = env_b.clone();
    let (status_exit, status_out, status_err) =
        run_binary(&bin, &["daemon", "status", "--json"], &root_b, &env_status);
    assert_eq!(status_exit, 0, "daemon status exits 0: {status_err:?}");
    let status: serde_json::Value =
        serde_json::from_slice(&status_out).expect("status is one JSON object");
    let doc = &status["daemon-status-v1"];
    assert_eq!(
        doc["builds_hosted"], 1,
        "exactly one build was hosted by the daemon"
    );
    assert_eq!(doc["builds_ok"], 1, "the hosted build exited 0");
    assert_eq!(doc["last_build_exit"], 0);
    assert_eq!(doc["proto_version"], 1, "the daemon speaks protocol v1");

    // `daemon stop` cleans the runtime dir (the A3 evidence rides the
    // daemon-level pins; here the surface works through the CLI).
    let (stop_exit, _stop_out, stop_err) =
        run_binary(&bin, &["daemon", "stop", "--json"], &root_b, &env_status);
    assert_eq!(stop_exit, 0, "daemon stop exits 0: {stop_err:?}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline && socket_dir.join("daemon.sock").exists() {
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert!(
        !socket_dir.join("daemon.sock").exists(),
        "no stale socket after the CLI stop"
    );
    let _ = std::fs::remove_dir_all(&root_a);
    let _ = std::fs::remove_dir_all(&root_b);
}

/// HM-56 scope: "daemon status|stop|logs" — `daemon logs` serves the
/// lifecycle lines of the daemon the CLI auto-spawned.
#[test]
fn daemon_logs_serve_the_lifecycle_lines() {
    let bin = std::env::var(HOBEREAU).expect("the binary target is built");
    let root = scratch("hm56-logs");
    let dev = scripted_developer_dir("hm56-logs-dev");
    install_demo_app(&root);
    let socket_dir = root.join("daemon-runtime");
    let env = build_env(&dev, &root, Some(&socket_dir));
    let (exit, _out, err) = run_binary(&bin, &["build", "--json"], &root, &env);
    assert_eq!(exit, 0, "the build exits 0: {err:?}");
    let (logs_exit, logs_out, logs_err) = run_binary(
        &bin,
        &["daemon", "logs", "--json", "--tail", "20"],
        &root,
        &env,
    );
    assert_eq!(logs_exit, 0, "daemon logs exits 0: {logs_err:?}");
    let reply: serde_json::Value =
        serde_json::from_slice(&logs_out).expect("logs is one JSON object");
    let lines: Vec<String> = reply["daemon-logs-v1"]["lines"]
        .as_array()
        .expect("lines array")
        .iter()
        .map(|line| line.as_str().expect("string").to_owned())
        .collect();
    assert!(
        lines.iter().any(|line| line.contains("serving on")),
        "the lifecycle lines are served: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("build child exited 0")),
        "the hosted build's exit is in the log ring: {lines:?}"
    );
    let _ = run_binary(&bin, &["daemon", "stop", "--json"], &root, &env);
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-56 scope: "Falls back to identical in-process execution if the
/// daemon is missing" — with a daemon dir that cannot even be created
/// (a FILE where the runtime dir must go), the CLI prints the typed
/// fallback line on stderr and still completes the build in-process.
#[test]
fn unusable_runtime_dir_falls_back_in_process() {
    let bin = std::env::var(HOBEREAU).expect("the binary target is built");
    let root = scratch("hm56-fallback");
    let dev = scripted_developer_dir("hm56-fallback-dev");
    install_demo_app(&root);
    let socket_dir = root.join("daemon-runtime");
    std::fs::write(&socket_dir, b"not a directory").expect("the blocker file");
    let env = build_env(&dev, &root, Some(&socket_dir));
    let (exit, _out, err) = run_binary(&bin, &["build", "--json"], &root, &env);
    assert_eq!(exit, 0, "the fallback build still exits 0");
    let stderr = String::from_utf8_lossy(&err);
    assert!(
        stderr.contains("building in-process"),
        "the fallback is announced on stderr: {stderr:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
