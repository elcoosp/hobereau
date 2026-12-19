//! HM-07 A1 — the repository-wide spawn seam check.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Walks the repository source tree and asserts that no file outside the
/// sanctioned spawn site spawns a process directly.
///
/// The sanctioned zone is `crates/hbr-exec/src/**` (the [`RealDriver`]) —
/// the one place `std::process::Command` may appear, together with
/// `std::os::unix::process::CommandExt::process_group` for group control.
#[test]
fn a1_no_direct_process_spawns_outside_hbr_exec() {
    let repo = repo_root();
    let mut offenders: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for path in rust_sources(&repo) {
        // Skip the sanctioned zone (the trait, RealDriver, the tool source).
        if path.starts_with(repo.join("crates/hbr-exec").as_path()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            let spawn_call = line.contains(concat!("Command", "::", "new("));
            let spawn_import = line.contains(concat!("process", "::", "Command"));
            if spawn_call || spawn_import {
                offenders
                    .entry(path.display().to_string())
                    .or_default()
                    .push((index + 1, line.trim().to_owned()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "HM-07 A1 violation: process spawns outside crates/hbr-exec were found \
         (route them through hbr_exec::ToolDriver):\n{offenders:#?}"
    );
}

/// The repository root: this test lives at `crates/hbr-exec/tests/`, so the
/// workspace root is two levels up from the crate manifest's parent.
fn repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

/// Every `.rs` file under the product crates and xtask (src, tests, benches,
/// examples) — the whole workspace surface that could spawn a process.
fn rust_sources(repo: &Path) -> Vec<PathBuf> {
    let mut roots = vec![repo.join("crates"), repo.join("xtask")];
    // The zip/deliverable check runs from a dirty tree; keep the walk
    // deterministic and sorted.
    roots.sort();
    let mut found = Vec::new();
    for root in roots {
        collect_rust_files(&root, &mut found);
    }
    found.sort();
    found
}

/// Recursive `.rs` collector that skips `target/` build output.
fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            collect_rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}
