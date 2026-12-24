//! Shared T2 fixtures for the `hbr-compile` fake-tool tests (§10): a
//! scratch worktree and the [`CompileConfig`] built over the driver seam —
//! zero real tool invocations. The direct-run helpers live in
//! `common/exec.rs` (files opt in with `#[path = "common/exec.rs"]
//! mod exec;` so a scheduler-only binary compiles no dead fixtures).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_compile::CompileConfig;

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-compile-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A `CompileConfig` over the given root and driver with fixed test
/// fingerprints (stable across assertions unless a test varies them). The
/// driver is the seam type, so the T2 `FakeDriver` and the T3 `RealDriver`
/// ride the same call.
pub fn config(root: &Path, driver: Arc<dyn hbr_exec::ToolDriver>) -> CompileConfig {
    CompileConfig {
        swift_module_closure: Vec::new(),
        root: root.to_path_buf(),
        driver,
        toolchain_fingerprint: "compile-test-toolchain".to_owned(),
        sdk_fingerprint: Some("compile-test-sdk".to_owned()),
        sdk_root: None,
        sdk: None,
        settings_stack: None,
        toolchain_plugins: Vec::new(),
        link_backend: hbr_compile::LinkBackend::Ld64,
        toolchain_dir: None,
        swift_incremental: hbr_compile::SwiftIncremental::Off,
        env_path: "/usr/bin:/bin".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        destination: None,
        arch: None,
        build_dir_prefix: None,
        swift_module_closure: Vec::new(),
    }
}
