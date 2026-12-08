//! The HM-31 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): runs the R0 verify — `hobereau
//! verify` — over the repo-root `examples/hello-macos` fixture app: the
//! root build, the scratch mirror checkout at a different path, the cold
//! mirror build through the same fake tools, and the cross-root digest
//! comparison (`reproducible: true`, no differing targets).
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example verify_demo
//! ```
//!
//! The demo copies the fixture into a scratch root (never touching the
//! real tree), stands up a fake developer dir and the scripted fake
//! tools, then runs the actual `hobereau verify --json` surface. The
//! deterministic fakes make the two roots byte-identical — an R0 pass.
//! A non-deterministic tool would flip the verdict to
//! `reproducible: false` with exit 1 (the A4 shape the pins test).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

fn main() {
    // The fixture lives at the workspace root; the example runs from the
    // crate.
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-macos");
    let scratch = std::env::temp_dir().join(format!(
        "hbr-cli-example-verify-demo-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    copy_tree(&fixture, &scratch);

    // The fake toolchain layout on real disk: the probe and fingerprint
    // read the tool binaries; the fake tools answer every compile/link
    // invocation — zero real tools.
    let developer_dir = scratch.join("fake-developer-dir");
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

    // The §5.4 script: one swiftc step for the module compile, one ld
    // step for the link; created files are RELATIVE to the request cwd —
    // one driver serves every checkout root, so the mirror build runs the
    // same invocations at its different path.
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

    // The env contract: the probe's DEVELOPER_DIR and the per-run cache
    // under the scratch root (the mirror checkout and its cold cache live
    // under `<cache>/tmp`).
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
    let argv = vec!["hobereau", "verify", "--repo", repo.as_str(), "--json"];
    eprintln!("--- hobereau verify (fake tools, scratch root {repo}) ---");
    let code = hbr_cli::run_argv(&argv, Some(driver), Some(&env)).unwrap_or_else(|error| {
        eprintln!("{}", error.diagnostic().message());
        error.exit_code()
    });
    if code == 0 {
        eprintln!("--- R0 pass: the final binary is byte-identical at two checkout roots ---");
    }
    let _ = std::fs::remove_dir_all(&scratch);
    std::process::exit(code);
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
