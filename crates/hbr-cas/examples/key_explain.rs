//! HM-09 demo (milestones/HM-09.md deliverable): the `ActionKey` explain
//! rendering and `explain_diff` — the JSON is the human-facing view of the
//! binary TLV preimage, and the diff names the first differing preimage
//! field (feeds `why`, HM-31/HM-108).
//!
//! Run with: `cargo run -p hbr-cas --example key_explain`

use hbr_cas::{ActionKey, Domain, KeyBuilder, KeyRewriter};
use hbr_fs::{Digest, PathToken};

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-cas-key-explain-{}", std::process::id()));

    // A raw argv (absolute paths — what a real action holds before keying)
    // is rewritten into typed tokens by the KeyRewriter: the only
    // sanctioned bridge from strings to the typed preimage.
    let rewriter = KeyRewriter::new(&root);
    let argv = rewriter
        .rewrite_argv(&[
            "clang".to_owned(),
            root.join("src/main.swift").display().to_string(),
            format!("-fdebug-prefix-map={}=@repo", root.display()),
            "-o".to_owned(),
            root.join("build/main.o").display().to_string(),
        ])
        .expect("demo argv rewrites");

    let base = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("macos-26.0-toolchain")
        .sdk_fingerprint("macosx26.0-sdk")
        .input(
            PathToken::new("src/main.swift").expect("valid token"),
            Digest::of_bytes(b"swift source bytes"),
        )
        .input(
            PathToken::new("src/header.h").expect("valid token"),
            Digest::of_bytes(b"header bytes"),
        )
        .setting("MACOSX_DEPLOYMENT_TARGET", "13.0")
        .args(argv)
        .build();

    let key = ActionKey::of(&base);
    println!("key:     {key}");
    println!("\nexplain (the TLV preimage as JSON):");
    println!("{}", base.explain().to_json_string().expect("renders"));

    // A changed setting: explain_diff names the FIRST differing field.
    let opt_changed = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("macos-26.0-toolchain")
        .sdk_fingerprint("macosx26.0-sdk")
        .input(
            PathToken::new("src/main.swift").expect("valid token"),
            Digest::of_bytes(b"swift source bytes"),
        )
        .input(
            PathToken::new("src/header.h").expect("valid token"),
            Digest::of_bytes(b"header bytes"),
        )
        .setting("MACOSX_DEPLOYMENT_TARGET", "14.0")
        .args(
            rewriter
                .rewrite_argv(&[
                    "clang".to_owned(),
                    root.join("src/main.swift").display().to_string(),
                    format!("-fdebug-prefix-map={}=@repo", root.display()),
                    "-o".to_owned(),
                    root.join("build/main.o").display().to_string(),
                ])
                .expect("demo argv rewrites"),
        )
        .build();

    let diff = base
        .explain_diff(&opt_changed)
        .expect("a changed setting differs");
    println!("\nchanged deployment target -> {diff}");
    println!(
        "keys differ: {}",
        ActionKey::of(&base) != ActionKey::of(&opt_changed)
    );

    // A changed input digest: the diff names the input token.
    let source_changed = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("macos-26.0-toolchain")
        .sdk_fingerprint("macosx26.0-sdk")
        .input(
            PathToken::new("src/main.swift").expect("valid token"),
            Digest::of_bytes(b"CHANGED swift source bytes"),
        )
        .input(
            PathToken::new("src/header.h").expect("valid token"),
            Digest::of_bytes(b"header bytes"),
        )
        .setting("MACOSX_DEPLOYMENT_TARGET", "13.0")
        .args(
            rewriter
                .rewrite_argv(&[
                    "clang".to_owned(),
                    root.join("src/main.swift").display().to_string(),
                    format!("-fdebug-prefix-map={}=@repo", root.display()),
                    "-o".to_owned(),
                    root.join("build/main.o").display().to_string(),
                ])
                .expect("demo argv rewrites"),
        )
        .build();
    let diff = base
        .explain_diff(&source_changed)
        .expect("a changed source digest differs");
    println!("changed source bytes  -> {diff}");

    // Identical preimages: no diff at all.
    let same = base.clone();
    println!(
        "identical preimages    -> {:?}",
        base.explain_diff(&same).map(|diff| diff.to_string())
    );
}
