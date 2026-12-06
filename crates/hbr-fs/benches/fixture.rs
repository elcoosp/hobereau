//! The deterministic bench fixture tree, shared by the `fs` bench and the
//! HM-03 A3 integration test ("the hbr-fs bench fixture builds every
//! directory it writes into").

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static SEQ: AtomicU32 = AtomicU32::new(0);

/// Builds a small deterministic fixture tree once per process.
///
/// # Panics
///
/// Panics when the fixture tree cannot be created or written; benches and
/// tests cannot proceed without their fixture.
pub fn fixture_root() -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("hbr-fs-bench-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(root.join("src/app")).expect("fixture dirs");
    std::fs::create_dir_all(root.join("src/lib")).expect("fixture dirs");
    std::fs::write(root.join("src/app/main.swift"), b"print(\"hello\")").expect("fixture file");
    std::fs::write(root.join("src/lib/util.swift"), b"func f() -> Int { 1 }")
        .expect("fixture file");
    root
}
