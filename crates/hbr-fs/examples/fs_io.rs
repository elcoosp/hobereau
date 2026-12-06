//! HM-05 demo: in-process reflink copy with per-volume capabilities,
//! deterministic `copy_tree`, symlink policies, durability-leveled atomic
//! writes, `@cas/` tokens, case-fold collision detection and the streaming
//! sorted walk. Uses the real backends on this host (fakes are only needed
//! for CI hosts without clonefile; the API is identical).
//!
//! Run with: `cargo run -p hbr-fs --example fs_io`

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use hbr_fs::{
    CaseFoldSet, CopyMechanism, Durability, FileCopy, MaterializePolicy, PathToken, SymlinkPolicy,
    VolumeCache, WalkOptions, copy_tree, real_sync, walk_sorted_with, write_atomic_with,
};

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-fs-io-example-{}", std::process::id()));
    // The copy destination is a sibling of the source: copy_tree refuses a
    // destination inside the source tree (the mirror-loop guard).
    let dst_root =
        std::env::temp_dir().join(format!("hbr-fs-io-example-dst-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src/deep")).expect("example dirs");
    std::fs::write(root.join("src/main.swift"), b"print(\"hello\")").expect("file");
    std::fs::write(root.join("src/deep/util.swift"), b"func f() -> Int { 1 }").expect("file");
    #[cfg(unix)]
    std::os::unix::fs::symlink("main.swift", root.join("src/link.swift")).expect("link");

    // Per-volume capabilities, probed by a real attempt under an
    // unpredictable create_new scratch name, memoized per device id (A2).
    let volumes = VolumeCache::new_in(root.join(".probe-cache"));
    let dev = std::fs::metadata(&root).expect("stat").dev();
    let caps = volumes.caps_for(dev).expect("caps");
    println!(
        "volume {dev}: reflink={} case_sensitive={}",
        caps.reflink, caps.case_sensitive
    );

    // Materialize the tree: symlinks are recorded (never followed out of
    // the root, A4); modes are normalized deterministically.
    let stats = copy_tree(
        &root,
        &dst_root,
        MaterializePolicy::Reflink,
        &SymlinkPolicy::Record,
        &FileCopy::new(),
    )
    .expect("tree copy");
    println!(
        "copied tree: {} files, {} dirs, {} symlinks recorded",
        stats.files, stats.dirs, stats.symlinks
    );

    // The mechanism one file used (zero process spawns on the reflink
    // path, A1).
    let mechanism = FileCopy::new()
        .copy_file(&root.join("src/main.swift"), &dst_root.join("again.swift"))
        .expect("copy");
    match mechanism {
        CopyMechanism::Reflink => println!("again.swift materialized via in-process reflink"),
        CopyMechanism::Hardlink => println!("again.swift materialized via hard link"),
        CopyMechanism::Fallback => println!("again.swift materialized via plain copy fallback"),
    }

    // Durability levels through the real sync seam (A5): scratch skips the
    // fsync, state syncs file and parent directory.
    write_atomic_with(
        &root.join("scratch.bin"),
        b"fast",
        Durability::None,
        &real_sync(),
    )
    .expect("scratch write");
    std::fs::create_dir_all(root.join("state")).expect("state dir");
    write_atomic_with(
        &root.join("state/state.json"),
        b"{}",
        Durability::FileAndParentDir,
        &real_sync(),
    )
    .expect("state write");
    println!("wrote scratch (no fsync) and state (file + parent dir fsynced)");

    // `@cas/<digest>` tokens alongside `@repo/` tokens; both parse back.
    let hex = format!("{:064x}", 0xa);
    let cas_token = PathToken::cas(&hex).expect("digest text");
    println!(
        "cas token: {cas_token} (repo sibling: {})",
        PathToken::new("src/main.swift").expect("t")
    );

    // Case-fold collision detection for case-insensitive volumes (A3).
    let mut tokens = CaseFoldSet::new(caps.case_sensitive);
    for rel in ["src/App.swift", "src/app.swift", "src/util.swift"] {
        match tokens.insert(PathToken::new(rel).expect("token")) {
            Ok(()) => println!("registered {rel}"),
            Err(error) => println!("collision detected: {}", error.diagnostic().message()),
        }
    }

    // Streaming sorted walk with ignore rules; a `.ignore` file hides the
    // probe cache from token enumeration.
    std::fs::write(root.join(".ignore"), b".probe-cache\n").expect("ignore file");
    let options = WalkOptions {
        respect_ignore_rules: true,
        ..WalkOptions::default()
    };
    let streamed: Vec<String> = walk_sorted_with(&root, &options)
        .expect("walk")
        .into_iter()
        .map(|token| token.to_string())
        .collect();
    println!(
        "streamed {} tokens (ignore rules respected)",
        streamed.len()
    );
    for token in streamed.iter().take(6) {
        println!("  {token}");
    }

    let _ = Path::new(&root); // keep the root handle tidy
    let _ = PathBuf::from(&root);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&dst_root);
}
