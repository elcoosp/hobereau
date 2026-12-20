//! Shared T2 fixtures for the HM-122 pins tests: a scratch worktree, the
//! fake toolchain layout the probe reads, and the §5.4
//! [`FakeDriver`](hbr_fixtures::FakeDriver) script — zero real tool
//! invocations (mirrors the `hbr-cli` tests' common module; `xtask` is
//! repo automation and carries no product dependency on the binary).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xtask-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The fake toolchain layout on real disk (the probe reads the tool
/// binaries and the SDK settings): `<dir>/Toolchains/XcodeDefault.
/// xctoolchain/usr/bin/{swiftc,clang,ld}` plus one `MacOSX13.0.sdk` with
/// a valid `SDKSettings.json` (fail-closed otherwise).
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

/// The ld binary inside a fake developer dir (the link argv's argv[0]).
pub fn ld_path(developer_dir: &Path) -> PathBuf {
    developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

/// The §5.4 script: one swiftc step per module compile and one ld step for
/// the link — the same shape the `hbr-cli` tests drive (the deterministic
/// `build/<module>/...` layout hbr-compile emits). Created files are
/// RELATIVE, resolved against the request cwd (the checkout root).
pub fn driver(ld: &Path) -> Arc<FakeDriver> {
    let object = macho_object(b"HM-122 compile product").expect("fixture fits");
    let binary = macho_object(b"HM-122 linked binary").expect("fixture fits");
    let ld_display = ld.display().to_string();
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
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
    ]))
}

/// The §7 env contract: `HBR_DEVELOPER_DIR` (probe) and `HBR_CACHE_DIR`
/// (per-root cache), as the pipeline tests inject them.
pub fn dev_env(developer_dir: &Path, cache_dir: &Path) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ])
}
