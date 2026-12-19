//! The HM-60 runnable demo (`examples/timing_demo.rs`): the inner-loop
//! profile and the per-phase timing breakdown. The milestone names "fakes
//! on Linux"; this demo exercises the real `hobereau build --profile
//! dev-loop --timing` surface over the repo-root `examples/hello-macos`
//! fixture app under scripted fake tools, prints the per-phase breakdown
//! the journal carries, and shows the `dev_loop_fast_path` decision (the
//! single-file fast path's verdict for an executable-only edit). It exits
//! 0.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example timing_demo
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_compile::{DevLoopFastPathInput, DevLoopVerdict, Profile, dev_loop_fast_path};
use hbr_exec::ToolDriver;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

fn main() {
    // The fixture lives at the workspace root; the example runs from the
    // crate. The demo copies it into a scratch root (never touching the
    // real tree).
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-macos");
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-timing-demo-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    copy_tree(&fixture, &scratch);

    // The fake toolchain layout on real disk (the probe and fingerprint
    // read the tool binaries); the fake tools answer every compile/link
    // invocation — zero real tools.
    let developer_dir = scratch.join("fake-developer-dir");
    let (_ld_path, driver) = fake_toolchain(&developer_dir);

    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        (
            "HBR_CACHE_DIR".to_owned(),
            scratch.join("cache").display().to_string(),
        ),
    ]);
    let repo = scratch.display().to_string();

    // A2: the dev-loop profile preset (the five documented settings).
    eprintln!("--- HM-60 A2: the dev-loop profile preset ---");
    let overrides = Profile::DevLoop.overrides();
    for (key, value) in &overrides {
        eprintln!("  {key} = {value}");
    }
    assert_eq!(
        overrides.len(),
        5,
        "the dev-loop preset carries five settings"
    );

    // A3: `build --profile dev-loop --timing` renders the per-phase
    // breakdown from the journal.
    eprintln!("--- HM-60 A3: build --profile dev-loop --timing ---");
    let argv = vec![
        "hobereau",
        "--json",
        "--repo",
        repo.as_str(),
        "build",
        "--profile",
        "dev-loop",
        "--timing",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = hbr_cli::run_argv_with_output(&argv, Some(driver), Some(&env), &mut out, &mut err)
        .expect("argv runs");
    assert_eq!(
        code,
        0,
        "the build succeeds: {}",
        String::from_utf8_lossy(&err)
    );
    eprintln!("{}", String::from_utf8_lossy(&err).trim_end());
    let value: serde_json::Value =
        serde_json::from_str(String::from_utf8(out).expect("utf8").trim())
            .expect("one JSON object");
    let timing = value
        .get("timing")
        .expect("the build JSON carries a timing object");
    eprintln!("  timing object: {timing}");
    assert!(timing.as_object().expect("object").contains_key("total_ms"));

    // A1/A4: the dev-loop fast-path decision (the single-file fast path).
    eprintln!("--- HM-60 A1/A4: the dev-loop fast-path decision ---");
    let prior = BTreeMap::from([("Assets/carrot.txt".to_owned(), "abc123".to_owned())]);
    let current = prior.clone();
    let fast = dev_loop_fast_path(&DevLoopFastPathInput {
        prior_resources: prior,
        current_resources: current,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 1,
    });
    eprintln!("  executable-only edit: {fast:?}");
    assert!(
        matches!(fast, DevLoopVerdict::FastPath { .. }),
        "the fast path applies"
    );

    let prior = BTreeMap::from([("Assets/carrot.txt".to_owned(), "abc123".to_owned())]);
    let current = BTreeMap::from([("Assets/carrot.txt".to_owned(), "xyz789".to_owned())]);
    let fallback = dev_loop_fast_path(&DevLoopFastPathInput {
        prior_resources: prior,
        current_resources: current,
        executable_digest: "exec-v2".to_owned(),
        changed_source_count: 1,
    });
    eprintln!("  resource-changed edit: {fallback:?}");
    assert!(
        matches!(fallback, DevLoopVerdict::Fallback { .. }),
        "a resource change falls back"
    );

    eprintln!("--- HM-60 demo complete (exit 0) ---");
    let _ = std::fs::remove_dir_all(&scratch);
    std::process::exit(0);
}

/// The fake toolchain layout + the §5.4 script driver (one swiftc step,
/// one ld step). Returns the ld path and the driver.
fn fake_toolchain(developer_dir: &Path) -> (String, Arc<dyn ToolDriver>) {
    let usr_bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("the fake usr/bin is creatable");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("the fake tool is writable");
    }
    let sdk = developer_dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/lib")).expect("the fake SDK dir is creatable");
    std::fs::write(
        sdk.join("SDKSettings.json"),
        concat!(
            "{\"CanonicalName\":\"macosx13.0\",\"Version\":\"13.0\",",
            "\"ProductBuildVersion\":\"22A999\",",
            "\"DefaultDeploymentTarget\":{\"macosx\":\"13.0\"}}"
        ),
    )
    .expect("the fake SDK settings are writable");
    let object = macho_object(b"HelloApp compile product").expect("the fixture fits");
    let binary = macho_object(b"HelloApp linked binary").expect("the fixture fits");
    let ld_path = usr_bin.join("ld").display().to_string();
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[ld_path.as_str(), "-o"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
    ]));
    (ld_path, driver)
}

/// Recursive copy used by the fixture installer: every file under
/// `source`, sorted, to the same relative path under `destination`.
fn copy_tree(source: &Path, destination: &Path) {
    for entry in walk_files(source) {
        let relative = entry
            .strip_prefix(source)
            .expect("every walked file sits under the source");
        let target = destination.join(relative);
        std::fs::create_dir_all(target.parent().expect("the parent exists"))
            .expect("the target dir is creatable");
        std::fs::copy(&entry, &target).expect("the file copy succeeds");
    }
}

/// Every file under `root`, sorted, as absolute paths.
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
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
