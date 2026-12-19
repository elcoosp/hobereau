//! HM-02 demo (docs/ARCHITECTURE.md §12): `PathToken`, `StatCache`, atomic
//! write, reflink-with-fallback copy and the sorted walk.
//!
//! Run with: `cargo run -p hbr-fs --example fs_tokens`

use std::path::PathBuf;

use hbr_fs::{CopyMechanism, FileCopy, StatCache, walk_sorted, write_atomic};

fn main() {
    let seq = 0u32;
    let root = std::env::temp_dir().join(format!("hbr-fs-example-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(root.join("src/app")).expect("example dirs");
    write_atomic(&root.join("src/app/main.swift"), b"print(\"hello\")").expect("atomic write");
    write_atomic(&root.join("src/app/util.swift"), b"func f() -> Int { 1 }").expect("atomic write");

    // Sorted walk → PathTokens (identical at any worktree root).
    let tokens = walk_sorted(&root).expect("sorted walk");
    println!("sorted tokens under {}", root.display());
    for token in &tokens {
        println!("  {token}");
    }

    // StatCache: BLAKE3 Digest, re-hashed only when the stat tuple moves or
    // the entry is inside the racy window (HM-04). Files only: directories
    // contribute no content bytes.
    let cache = StatCache::new();
    for token in &tokens {
        if !root.join(token.as_path()).is_file() {
            continue;
        }
        let digest = cache.digest(&root, token).expect("digest");
        println!("{token} -> {}", &digest.to_hex()[..16]);
    }

    // Reflink copy with copy fallback: in-process clonefile/FICLONE when
    // the volume supports it, `std::fs::copy` otherwise (HM-05: zero
    // process spawns on the reflink path).
    let file_copy = FileCopy::new();
    let src = root.join("src/app/main.swift");
    let dst = root.join("src/app/main.swift.copy");
    let mechanism = file_copy.copy_file(&src, &dst).expect("copy");
    match mechanism {
        CopyMechanism::Reflink => println!("copied via in-process reflink"),
        CopyMechanism::Hardlink => println!("copied via hard link"),
        CopyMechanism::Fallback => println!("copied via std::fs::copy fallback"),
    }

    let _ = PathBuf::from(&root); // keep root handle tidy
    let _ = std::fs::remove_dir_all(&root);
}
