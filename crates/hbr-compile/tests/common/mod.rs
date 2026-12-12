//! Shared T2 fixtures for the `hbr-compile` fake-tool tests (§10): a
//! scratch worktree, source writers and the [`CompileConfig`] built over the
//! `hbr-fixtures` [`FakeDriver`] — zero real tool invocations.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_compile::CompileConfig;
use hbr_events::{Event, EventSink};
use hbr_fixtures::FakeDriver;

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-compile-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Writes `root`/`rel` with `text`, creating parent directories.
pub fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dir is creatable");
    std::fs::write(&path, text).expect("fixture file is writable");
}

/// A `CompileConfig` over the given root and driver with fixed test
/// fingerprints (stable across assertions unless a test varies them). The
/// driver is the seam type, so the T2 `FakeDriver` and the T3 `RealDriver`
/// ride the same call.
pub fn config(root: &Path, driver: Arc<dyn hbr_exec::ToolDriver>) -> CompileConfig {
    CompileConfig {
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
    }
}

/// The no-op sink for direct `Action::run` drives: the assertions read
/// tool behavior, not journal output.
struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: Event) {}
}

/// A minimal `ExecCtx` for driving `Action::run` directly (HM-13: the
/// context carries the driver, the sink and the cancellation token).
pub fn exec_ctx(root: &Path) -> hbr_graph::ExecCtx {
    hbr_graph::ExecCtx {
        build_id: "compile-test".to_owned(),
        scratch_dir: root.join("build/tmp"),
        driver: Arc::new(FakeDriver::new(Vec::new())),
        sink: Arc::new(NullSink),
        cancel: hbr_graph::CancelToken::new(),
    }
}
