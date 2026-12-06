//! HM-06 probe contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-06 A1): "When `DEVELOPER_DIR` is
//! set, the probe reads it directly and never spawns `xcrun` (`FakeDriver`
//! asserts zero xcrun calls)."

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fixtures::{FakeDriver, ScriptStep, ToolResponse};
use hbr_toolchain::probe;

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-toolchain-probe-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A fake developer-dir layout: toolchain binary dir, tools, and one SDK.
fn fake_developer_dir(label: &str) -> PathBuf {
    let root = scratch(label);
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    for tool in ["swiftc", "clang", "ld"] {
        std::fs::write(bin.join(tool), format!("{tool} fake binary")).expect("tool written");
    }
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX14.0.sdk");
    std::fs::create_dir_all(sdk.join("usr/include")).expect("sdk is creatable");
    std::fs::write(sdk.join("SDKSettings.plist"), b"plist bytes").expect("sdk settings written");
    root
}

fn env_with(developer_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "DEVELOPER_DIR".to_string(),
        developer_dir.display().to_string(),
    );
    env
}

#[test]
fn a1_developer_dir_set_reads_directly_with_zero_tool_calls() {
    let root = fake_developer_dir("direct");
    // An empty script: any tool invocation would fail loudly with HBR-0301.
    let driver = FakeDriver::new(Vec::new());

    let layout = probe(&env_with(&root), &driver).expect("probe reads DEVELOPER_DIR directly");

    assert_eq!(layout.developer_dir, root, "DEVELOPER_DIR is used verbatim");
    assert_eq!(
        layout.toolchain_dir,
        root.join("Toolchains/XcodeDefault.xctoolchain")
    );
    assert!(
        layout
            .sdk_root
            .as_deref()
            .unwrap_or(Path::new(""))
            .ends_with("MacOSX14.0.sdk"),
        "the MacOSX SDK under Platforms is discovered: {:?}",
        layout.sdk_root
    );
    assert!(
        driver.invocations().is_empty(),
        "zero xcrun AND zero xcode-select calls when DEVELOPER_DIR is set"
    );
}

#[test]
fn a1_developer_dir_unset_falls_back_to_one_xcode_select_call() {
    let root = fake_developer_dir("fallback");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["xcode-select", "-p"],
        ToolResponse {
            exit: 0,
            stdout: format!("{}\n", root.display()).into_bytes(),
            stderr: Vec::new(),

            ..Default::default()
        },
    )]);

    let empty: BTreeMap<String, String> = BTreeMap::new();
    let layout = probe(&empty, &driver).expect("xcode-select resolves the developer dir");
    assert_eq!(layout.developer_dir, root);

    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "exactly one xcode-select call");
    assert_eq!(invocations[0].argv, ["xcode-select", "-p"]);
    assert!(
        invocations
            .iter()
            .all(|req| !req.argv.iter().any(|arg| arg.contains("xcrun"))),
        "the probe never spawns xcrun"
    );
}

#[test]
fn probe_fails_closed_when_developer_dir_does_not_exist() {
    let missing = scratch("missing").join("nowhere");
    let driver = FakeDriver::new(Vec::new());

    let error = probe(&env_with(&missing), &driver).expect_err("missing dir fails closed");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0305");
    assert!(
        diagnostic.message().contains("toolchain probe failed"),
        "named condition: {:?}",
        diagnostic.message()
    );
}

#[test]
fn probe_fails_closed_when_xcode_select_fails() {
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["xcode-select", "-p"],
        ToolResponse {
            exit: 69,
            stdout: Vec::new(),
            stderr: b"unable to get active developer directory\n".to_vec(),

            ..Default::default()
        },
    )]);
    let empty: BTreeMap<String, String> = BTreeMap::new();

    let error = probe(&empty, &driver).expect_err("failing xcode-select fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0305");
}

#[test]
fn probe_reports_missing_tools_without_failing() {
    let root = scratch("tools");
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&bin).expect("toolchain bin is creatable");
    std::fs::write(bin.join("clang"), b"clang fake binary").expect("clang written");
    let driver = FakeDriver::new(Vec::new());

    let layout = probe(&env_with(&root), &driver).expect("layout resolves");
    assert_eq!(
        layout.missing_tools,
        ["ld", "swiftc"],
        "missing tools are listed sorted"
    );
}
