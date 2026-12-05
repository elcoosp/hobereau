//! HM-02 `PathToken` contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-02 A1): "A `PathToken` never contains
//! an absolute path or '..'; the same file at two different worktree roots
//! yields identical tokens."

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fs::PathToken;

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-fs-token-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

#[test]
fn a1_renders_repo_relative_token() {
    let token = PathToken::new("src/main.rs").expect("relative path is a valid token");
    assert_eq!(token.to_string(), "@repo/src/main.rs");
    assert_eq!(token.as_str(), "src/main.rs");
}

#[test]
fn a1_rejects_absolute_paths_and_dotdot() {
    for bad in [
        "/etc/passwd",
        "../secrets.env",
        "src/../../escape.rs",
        "src/..",
        "..",
        ".",
        "",
    ] {
        let error = PathToken::new(bad).expect_err("must reject non-repo-relative input");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0003",
            "invalid token {bad:?} maps to HBR-0003"
        );
    }
}

#[test]
fn a1_same_file_at_two_roots_yields_identical_tokens() {
    let root_a = scratch("root-a");
    let root_b = scratch("root-b");
    for root in [&root_a, &root_b] {
        std::fs::create_dir_all(root.join("src/app")).expect("layout created");
        std::fs::write(root.join("src/app/main.swift"), "print(1)").expect("file written");
    }

    let file_in_a: &Path = &root_a.join("src/app/main.swift");
    let file_in_b: &Path = &root_b.join("src/app/main.swift");
    let token_a = PathToken::relative_to(&root_a, file_in_a).expect("file is under root");
    let token_b = PathToken::relative_to(&root_b, file_in_b).expect("file is under root");
    assert_eq!(token_a, token_b);
    assert_eq!(token_a.to_string(), "@repo/src/app/main.swift");

    // A path outside the worktree root never yields a token.
    let outside = scratch("outside").join("elsewhere.swift");
    std::fs::write(&outside, "print(2)").expect("written");
    assert!(PathToken::relative_to(&root_a, &outside).is_err());
}

#[test]
fn a1_token_ordering_is_lexicographic_and_stable() {
    let mut tokens: Vec<PathToken> = ["b.txt", "a/x.txt", "a", "10.txt", "9.txt"]
        .iter()
        .map(|p| PathToken::new(p).expect("valid relative path"))
        .collect();
    tokens.sort();
    let rendered: Vec<String> = tokens.iter().map(PathToken::to_string).collect();
    assert_eq!(
        rendered,
        [
            "@repo/10.txt",
            "@repo/9.txt",
            "@repo/a",
            "@repo/a/x.txt",
            "@repo/b.txt"
        ]
    );
}
