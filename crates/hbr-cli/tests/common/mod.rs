//! Shared T2 fixtures for the `hbr-cli` tests (§10): the
//! `examples/hello-macos` demo app copied into scratch roots, a fake
//! developer dir on disk, and the §5.4
//! [`FakeDriver`](hbr_fixtures::FakeDriver) script that answers every
//! compile/link invocation — zero real tool invocations.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cli-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Copies the `examples/hello-macos` demo app (inputs only) into `root`.
pub fn install_demo_app(root: &Path) {
    // The demo app lives at the workspace root; tests run from the crate.
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/hello-macos")
        .canonicalize()
        .expect("the hello-macos demo app exists");
    copy_tree(&source, root);
}

/// Recursive copy used by the fixture installer and the R0 mirror.
pub fn copy_tree(source: &Path, destination: &Path) {
    for entry in walk_files(source) {
        let relative = entry.strip_prefix(source).expect("entry under source");
        let target = destination.join(relative);
        std::fs::create_dir_all(target.parent().expect("parent")).expect("dir");
        std::fs::copy(&entry, &target).expect("file copy");
    }
}

/// Every file under `root`, sorted, as absolute paths.
pub fn walk_files(root: &Path) -> Vec<PathBuf> {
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

/// The fake toolchain layout on real disk (the fingerprint reads the tool
/// binaries): `<dir>/Toolchains/XcodeDefault.xctoolchain/usr/bin/{swiftc,
/// clang,ld}` plus one `MacOSX13.0.sdk` the doctor's SDK check finds.
pub fn fake_developer_dir(label: &str) -> PathBuf {
    let dir = scratch(label);
    let usr_bin = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("usr/bin");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("tool written");
    }
    let sdk = dir.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX13.0.sdk/usr/lib");
    std::fs::create_dir_all(&sdk).expect("sdk dir");
    std::fs::write(sdk.join("libSystem.tbd"), b"fake tbd").expect("sdk file");
    // The HM-17 SDK model: the doctor's sdk check parses these settings,
    // so the fake SDK carries a valid SDKSettings.json (fail-closed
    // otherwise — an SDK without settings is a failed check).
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

/// The ld binary inside a fake developer dir (the argv's argv[0]).
pub fn ld_path(developer_dir: &Path) -> PathBuf {
    developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

/// The §5.4 script: one swiftc step per module compile and one ld step for
/// the link. The swiftc pattern is a root-invariant argv prefix (compile
/// argvs name the tool `swiftc`); the ld pattern pins the absolute ld path
/// of the SHARED fake developer dir, so one driver serves every checkout
/// root (the R0 mirror reuses it). Created files are RELATIVE, resolved
/// against the request cwd (= the checkout root).
pub fn driver(ld: &Path) -> Arc<FakeDriver> {
    let object = macho_object(b"HelloApp compile product").expect("fixture fits");
    let binary = macho_object(b"HelloApp linked binary").expect("fixture fits");
    let ld_display = ld.display().to_string();
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        // Relative to the request cwd: the deterministic
        // `build/<module>/<stem>.o` layout hbr-compile emits, plus the
        // module interface the HM-25 output-file-map declares on the
        // primary source (the action reads both into its bundle payload).
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object)
        .creates(
            "build/HelloApp/HelloApp.swiftmodule",
            b"HelloApp interface".to_vec(),
        ),
        ScriptStep::new(
            &[ld_display.as_str(), "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", binary),
        // The HM-76 `metal` doctor check probes the Metal toolchain; the
        // scripted answer keeps the CLI doctor test's report healthy.
        ScriptStep::new(
            &["metal", "--version"],
            ToolResponse::plain(0, b"metal toolchain 26.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["security", "--version"],
            ToolResponse::plain(0, b"security 5.9\n".to_vec(), Vec::new()),
        ),
    ]))
}
