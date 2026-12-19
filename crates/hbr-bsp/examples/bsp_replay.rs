//! The HM-106 runnable demo (uses fakes on Linux — no sourcekit-lsp
//! needed): loads the recorded-session fixture, replays it through the
//! REAL session (the sample workspace lowered through the real importers)
//! and prints the verdict plus the transcript shape.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p hbr-bsp --example bsp_replay
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_bsp::replay::RecordedSession;
use hbr_bsp::{BspSession, BspSessionConfig};

fn main() {
    // The demo checkout: the pinned sample copied into a scratch root so
    // the session's absolute-path resolution runs against a root this
    // process owns.
    let manifest = env!("CARGO_MANIFEST_DIR");
    let source = Path::new(manifest).join("../../examples/hello-macos");
    let root = std::env::temp_dir().join(format!("hbr-bsp-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_tree(&source, &root);

    let config = BspSessionConfig {
        workspace_root: root.clone(),
        configuration: String::from("Debug"),
        sdk_root: Some(PathBuf::from("/fake-sdk/MacOSX.sdk")),
        derived_root: None,
        toolchain_fingerprint: String::from("hm106-fp"),
        platform: hbr_bsp::session::SessionPlatform::MacOs,
        socket_dir: None,
        env: BTreeMap::new(),
    };
    let mut session = BspSession::open(&config).expect("session opens");

    // The recorded session: the sourcekit-lsp-shaped transcript (the real
    // capture rides the nightly macOS job; this fixture is the scripted
    // stand-in the replay tests pin).
    let recorded =
        RecordedSession::load(&Path::new(manifest).join("tests/fixtures/hm106_session_v1.jsonl"))
            .expect("fixture loads");
    let produced = hbr_bsp::replay_session(&mut session, &recorded);
    // The produced frames normalize the same way the recording was
    // anchored (checkout → @repo, SDK → @sdk) before the comparison.
    let actual = produced
        .iter()
        .map(|message| {
            hbr_bsp::normalize_roots(message, &root, Some(Path::new("/fake-sdk/MacOSX.sdk")))
        })
        .collect::<Vec<_>>();
    println!(
        "replayed {} client frames → {} server frames",
        recorded.client.len(),
        actual.len()
    );
    for message in &actual {
        let (kind, method) = match message {
            hbr_bsp::Message::Request { method, .. } => ("request", method.as_str()),
            hbr_bsp::Message::Response { .. } => ("response", "-"),
            hbr_bsp::Message::Notification { method, .. } => ("notification", method.as_str()),
        };
        println!("  {kind:12} {method}");
    }
    if let Err(error) = hbr_bsp::replay::compare_replay(&actual, &recorded.server) {
        eprintln!("verdict: the replay diverged: {error}");
        std::process::exit(1);
    }
    println!("verdict: the replay produced the recorded responses");
}

fn copy_tree(source: &Path, destination: &Path) {
    for entry in walk_sorted(source) {
        let relative = entry.strip_prefix(source).expect("in-tree path");
        let target = destination.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).expect("mkdir");
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("mkdir parents");
            }
            std::fs::copy(entry, &target).expect("copy file");
        }
    }
}

fn walk_sorted(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("read dir")
            .map(|entry| entry.expect("dir entry").path())
            .collect();
        entries.sort();
        for entry in entries {
            if entry.is_dir() {
                stack.push(entry.clone());
            }
            out.push(entry);
        }
    }
    out.sort();
    out
}
