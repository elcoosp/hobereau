//! Bakes the release git sha (`HBR_BUILD_SHA`) into the crate (HM-32 A2):
//! `src/version.rs` reads it with `env!` and the `--version --json` report
//! carries it. The sha is resolved from `.git` by the shared
//! `build_info` module — no process spawns, no external tools.

use std::path::PathBuf;

#[path = "src/build_info.rs"]
mod build_info;

fn main() {
    // The manifest dir is crates/hbr-cli; the checkout root is two levels
    // up.
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf)
        .expect("crate lives inside a checkout");
    let sha = build_info::resolve_git_sha(&repo_root).unwrap_or_else(|| String::from("unknown"));
    println!("cargo:rustc-env=HBR_BUILD_SHA={sha}");

    // Rebuild when the resolved sources change so the sha tracks HEAD:
    // the HEAD file, the ref it names (loose) and the packed-refs
    // fallback.
    let head = repo_root.join(".git/HEAD");
    if head.exists() {
        println!("cargo:rerun-if-changed={}", head.display());
        if let Some(loose) = std::fs::read_to_string(&head)
            .ok()
            .and_then(|content| content.trim().strip_prefix("ref: ").map(str::to_owned))
            .map(|reference| repo_root.join(reference.trim()))
            .filter(|loose| loose.exists())
        {
            println!("cargo:rerun-if-changed={}", loose.display());
        }
    }
    let packed = repo_root.join(".git/packed-refs");
    if packed.exists() {
        println!("cargo:rerun-if-changed={}", packed.display());
    }
}
