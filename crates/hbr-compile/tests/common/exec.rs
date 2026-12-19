//! Shared exec-path fixtures for the `hbr-compile` tests that drive
//! `Action::run` directly: the fixture writer and the minimal no-op-sink
//! `ExecCtx` (HM-13). Files that only ride the graph scheduler (like the
//! HM-67 pins) do not compile this module.

use std::path::Path;
use std::sync::Arc;

use hbr_events::{Event, EventSink};
use hbr_fixtures::FakeDriver;

/// Writes `root`/`rel` with `text`, creating parent directories.
pub fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).expect("parent dir is creatable");
    std::fs::write(&path, text).expect("fixture file is writable");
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
