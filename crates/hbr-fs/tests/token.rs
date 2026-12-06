//! HM-02 `PathToken` contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-02 A1): "A `PathToken` never contains
//! an absolute path or '..'; the same file at two different worktree roots
//! yields identical tokens."

use std::path::{Path, PathBuf};
use std::str::FromStr;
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

/// The `@cas/<digest>` variant renders and parses round-trip; anything that
/// is not 64 lowercase hex characters is refused with `HBR-0009`.
#[test]
fn cas_variant_round_trips_and_validates_the_digest() {
    let hex = "a".repeat(64);
    let token = PathToken::cas(&hex).expect("a valid digest text");
    assert_eq!(token.to_string(), format!("@cas/{hex}"));
    assert!(token.is_cas());
    assert!(!token.is_repo());
    assert_eq!(token.as_str(), hex, "storage stays the digest text");
    assert_eq!(
        PathToken::from_str(&token.to_string()).expect("parses back"),
        token
    );

    for bad in ["nothex", &"A".repeat(64), &"a".repeat(63), &"a".repeat(65)] {
        let error = PathToken::cas(bad).expect_err("non-canon digest text");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0009",
            "digest text validation keeps its registry code"
        );
    }
}

/// A3: on a case-insensitive volume two paths differing only by case yield a
/// typed collision diagnostic instead of two tokens.
#[test]
fn a3_case_fold_collision_is_a_typed_diagnostic() {
    // "Two paths differing only by case on a case-insensitive volume produce
    // a typed collision diagnostic instead of two tokens."
    let mut set = hbr_fs::CaseFoldSet::new(false);
    set.insert(PathToken::new("src/App.swift").expect("first token"))
        .expect("first insert");
    let error = set
        .insert(PathToken::new("src/app.swift").expect("second token"))
        .expect_err("fold collision");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-0012");
    assert!(
        diagnostic.message().contains("src/App.swift")
            && diagnostic.message().contains("src/app.swift"),
        "the diagnostic names both colliding tokens: {}",
        diagnostic.message()
    );

    // Distinct paths (beyond case) still coexist.
    set.insert(PathToken::new("src/other.swift").expect("third token"))
        .expect("no collision");
}

/// On a case-sensitive volume the same pair is two distinct tokens.
#[test]
fn case_sensitive_volume_keeps_both_case_variants() {
    let mut set = hbr_fs::CaseFoldSet::new(true);
    set.insert(PathToken::new("src/App.swift").expect("first"))
        .expect("insert");
    set.insert(PathToken::new("src/app.swift").expect("second"))
        .expect("case-sensitive volume distinguishes the pair");
}
