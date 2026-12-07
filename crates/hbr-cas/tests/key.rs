//! HM-09 contract tests (milestones/HM-09.md): the `ActionKey` v1 binary
//! canonical encoding — a tagged TLV preimage with typed argv tokens
//! (ADR-0002, decision D2), replacing the v1 canonical-JSON preimage.
//!
// Plan pins (quoted verbatim per milestones/HM-09.md "Acceptance pins"):
// - A1: "ActionKey format is hbr:v1:<domain>:<blake3-hex> and excludes absolute paths, mtimes, and non-whitelisted env."
// - A2: "Identical inputs from two different roots produce equal keys; a one-byte input change changes the key."
// - A3: "No constructor accepts an absolute path, a parent-dir component, a timestamp type, or an unsorted collection (compile-fail tests)."
// - A4: "explain_diff between two keys names the first differing preimage field."

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder, KeyRewriter};
use hbr_fs::{Digest, PathToken};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-cas-key-{label}-{}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A fake checkout root with `src/app/main.swift` holding `content`.
fn fixture_root(label: &str, content: &[u8]) -> PathBuf {
    let root = scratch(label);
    fs::create_dir_all(root.join("src/app")).expect("fixture dirs");
    fs::write(root.join("src/app/main.swift"), content).expect("fixture file");
    root
}

/// The canonical swiftc-shaped preimage for a root: absolute argv paths are
/// tokenized through the [`KeyRewriter`] (the HM-09 Rewriter), inputs ride
/// as typed `(PathToken, Digest)` pairs.
fn swiftc_preimage(root: &Path, content_digest: Digest) -> hbr_cas::KeyPreimage {
    let source = root.join("src/app/main.swift").display().to_string();
    let rewriter = KeyRewriter::new(root);
    let argv = rewriter
        .rewrite_argv(&[
            "swiftc".to_owned(),
            source,
            "-o".to_owned(),
            root.join("out.o").display().to_string(),
        ])
        .expect("fixture argv rewrites");
    let token = PathToken::new("src/app/main.swift").expect("valid token");
    KeyBuilder::new(Domain::Swiftc)
        .toolchain_fingerprint("toolchain-fake-1")
        .sdk_fingerprint("sdk-fake-1")
        .setting("SWIFT_VERSION", "5")
        .input(token, content_digest)
        .args(argv)
        .build()
}

// HM-09 A1: "ActionKey format is hbr:v1:<domain>:<blake3-hex> and excludes
// absolute paths, mtimes, and non-whitelisted env."
///
/// The format is asserted on the rendered key and its `FromStr` roundtrip.
/// The exclusions are structural: [`hbr_cas::KeyPreimage`] is the CLOSED
/// field set (domain, schema version, fingerprints, argv tokens, sorted
/// inputs, settings) — there is no field a path, mtime, env var, hostname,
/// user or wall-clock value could be placed in; the explain JSON field set
/// pins that closure.
#[test]
fn a1_key_format_is_domain_separated_blake3_hex_and_the_field_set_is_closed() {
    let root = fixture_root("format", b"format body");
    let digest = Digest::of_bytes(b"format body");
    let preimage = swiftc_preimage(&root, digest);
    let key = ActionKey::of(&preimage);

    let text = key.to_string();
    assert!(
        text.starts_with("hbr:v1:swiftc:"),
        "the key carries the hbr:v1:<domain> prefix: {text}"
    );
    let hex = text.strip_prefix("hbr:v1:swiftc:").expect("prefix checked");
    assert_eq!(hex.len(), 64, "the digest is 64 hex characters");
    assert!(
        hex.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "the digest is lowercase hex"
    );
    let parsed: ActionKey = text.parse().expect("the canonical form parses back");
    assert_eq!(parsed, key, "FromStr round-trips the canonical form");
    assert_eq!(parsed.domain(), Domain::Swiftc);

    // The closed field set: exactly these seven fields — no `env`, no
    // `mtime`, no absolute path, no host/user/clock field.
    let json = preimage
        .explain()
        .to_json_string()
        .expect("explain renders");
    for field in [
        "\"schema_version\"",
        "\"domain\"",
        "\"toolchain_fingerprint\"",
        "\"sdk_fingerprint\"",
        "\"argv\"",
        "\"inputs\"",
        "\"settings\"",
    ] {
        assert!(json.contains(field), "explain carries {field}: {json}");
    }
    assert!(
        !json.contains("env") && !json.contains("mtime") && !json.contains("/tmp/"),
        "no env, mtime or absolute path appears in the explain rendering: {json}"
    );
}

// HM-09 A2 (roots half): "Identical inputs from two different roots
// produce equal keys; a one-byte input change changes the key."
///
/// The two roots are distinct absolute directories with identical relative
/// content; the rewriter normalizes argv to `@repo/...` tokens, so the root
/// path itself never enters the preimage.
#[test]
fn a2_identical_inputs_from_two_roots_produce_equal_keys() {
    let root_a = fixture_root("root-a", b"identical body");
    let root_b = fixture_root("root-b", b"identical body");
    assert_ne!(root_a, root_b, "the two roots are distinct absolute paths");

    let key_a = ActionKey::of(&swiftc_preimage(
        &root_a,
        Digest::of_bytes(b"identical body"),
    ));
    let key_b = ActionKey::of(&swiftc_preimage(
        &root_b,
        Digest::of_bytes(b"identical body"),
    ));
    assert_eq!(
        key_a, key_b,
        "the checkout root is not part of the key (hermeticity)"
    );
    assert_eq!(key_a.digest_hex(), key_b.digest_hex());
}

// HM-09 A2 (bytes half): "a one-byte input change changes the key."
#[test]
fn a2_one_byte_input_change_changes_the_key() {
    let root = fixture_root("one-byte", b"one byte body");
    let before = ActionKey::of(&swiftc_preimage(&root, Digest::of_bytes(b"one byte body")));
    let after = ActionKey::of(&swiftc_preimage(&root, Digest::of_bytes(b"one byte bodx")));
    assert_ne!(before, after, "a one-byte input change changes the key");
    assert_ne!(before.digest_hex(), after.digest_hex());
}

/// HM-09 scope (property test): "input permutation does not change the
/// key" — argv order is semantic (it is the tool invocation), so the
/// property is stated over the SORTED input set and settings map: insertion
/// order into the builder never leaks into the TLV preimage, which encodes
/// `BTreeMap` order.
#[test]
fn property_input_and_settings_insertion_order_does_not_change_the_key() {
    let token_a = PathToken::new("a.swift").expect("valid token");
    let token_b = PathToken::new("lib/b.swift").expect("valid token");
    let token_c = PathToken::new("lib/c.h").expect("valid token");
    let digest = Digest::of_bytes(b"payload");

    let forward = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("t")
        .sdk_fingerprint("s")
        .input(token_a.clone(), digest)
        .input(token_b.clone(), digest)
        .input(token_c.clone(), digest)
        .setting("A", "1")
        .setting("B", "2")
        .setting("C", "3")
        .build();
    let shuffled = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("t")
        .sdk_fingerprint("s")
        .input(token_c.clone(), digest)
        .input(token_a.clone(), digest)
        .setting("C", "3")
        .input(token_b.clone(), digest)
        .setting("A", "1")
        .setting("B", "2")
        .build();

    assert_eq!(
        ActionKey::of(&forward),
        ActionKey::of(&shuffled),
        "insertion order is not part of the key (the preimage is sorted)"
    );
    assert_eq!(forward.encode(), shuffled.encode(), "the TLV bytes agree");
}

// HM-09 A3 (runtime half): "No constructor accepts ... a parent-dir
// component ..." — the rewriter refuses `..` and absolute-outside-root
/// argv elements with `HBR-0102`, and `PathToken` itself refuses `..`
/// (`HBR-0003`), so no path that escapes the worktree root can become a
/// token. The compile-fail half of the pin lives in the doctests on
/// [`ArgToken`] and [`KeyBuilder`] (absolute path / timestamp / unsorted
/// collection have no representable constructor).
#[test]
fn a3_rewriter_refuses_parent_dir_and_out_of_root_paths_with_hbr_0102() {
    let root = fixture_root("rejects", b"reject body");
    let rewriter = KeyRewriter::new(&root);

    let parent_dir = rewriter
        .rewrite("/tmp/nowhere/../escapee.o")
        .expect_err("a '..' component must not rewrite into a token");
    assert_eq!(
        parent_dir.diagnostic().code().to_string(),
        "HBR-0102",
        "the unrewritable-path diagnostic is HBR-0102"
    );

    let outside = rewriter
        .rewrite("/etc/passwd")
        .expect_err("an absolute path outside the root must not rewrite");
    assert_eq!(outside.diagnostic().code().to_string(), "HBR-0102");

    let error = PathToken::new("src/../escape.swift").expect_err("PathToken refuses '..'");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0003");
}

// HM-09 A4: "explain_diff between two keys names the first differing
// preimage field." The canonical field order is schema version, domain,
/// toolchain fingerprint, SDK fingerprint, argv, inputs, settings; the
/// diff names the FIRST differing field of that order, with a detail that
/// locates the difference (argv index, input token, settings key).
#[test]
fn a4_explain_diff_names_the_first_differing_preimage_field() {
    let token = PathToken::new("src/main.swift").expect("valid token");
    let digest = Digest::of_bytes(b"explain body");

    let base = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("t-1")
        .sdk_fingerprint("s-1")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::Path(token.clone()))
        .input(token.clone(), digest)
        .setting("OPT", "0")
        .build();

    // A later argv element differs (index 1 changes kind and payload).
    let argv_changed = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("t-1")
        .sdk_fingerprint("s-1")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::OutputSlot(2))
        .input(token.clone(), digest)
        .setting("OPT", "0")
        .build();
    let diff = base
        .explain_diff(&argv_changed)
        .expect("differing preimages produce a diff");
    let rendered = diff.to_string();
    assert!(
        rendered.contains("argv[1]"),
        "the diff names the first differing argv index: {rendered}"
    );

    // An earlier field (domain) differs: it wins over later fields.
    let domain_changed = KeyBuilder::new(Domain::Swiftc)
        .toolchain_fingerprint("t-1")
        .sdk_fingerprint("s-1")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::Path(token.clone()))
        .input(token.clone(), digest)
        .setting("OPT", "9")
        .build();
    let diff = base
        .explain_diff(&domain_changed)
        .expect("differing preimages produce a diff");
    assert!(
        diff.to_string().contains("domain"),
        "the canonical field order makes domain the first differing field: {diff}"
    );

    // The first differing settings key is named.
    let settings_changed = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("t-1")
        .sdk_fingerprint("s-1")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::Path(token.clone()))
        .input(token.clone(), digest)
        .setting("OPT", "2")
        .build();
    let diff = base
        .explain_diff(&settings_changed)
        .expect("differing preimages produce a diff");
    let rendered = diff.to_string();
    assert!(
        rendered.contains("settings") && rendered.contains("OPT"),
        "the diff names the differing settings key: {rendered}"
    );

    // An identical preimage has no diff.
    let same = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("t-1")
        .sdk_fingerprint("s-1")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::Path(token.clone()))
        .input(token, digest)
        .setting("OPT", "0")
        .build();
    assert!(
        base.explain_diff(&same).is_none(),
        "identical preimages do not differ"
    );
}

/// HM-09 scope: "Preimage encoding: tagged TLV with u64 length prefixes,
/// domain and schema version; deliberately not JSON." The digest is the
/// BLAKE3 hash of the encoded TLV bytes, the encoding is deterministic
/// across builds, and the header pins magic + schema version.
#[test]
fn tlv_encoding_is_deterministic_and_the_digest_hashes_it() {
    let token = PathToken::new("src/main.swift").expect("valid token");
    let build = || {
        KeyBuilder::new(Domain::Link)
            .toolchain_fingerprint("t")
            .sdk_fingerprint("s")
            .arg(ArgToken::lit("ld"))
            .arg(ArgToken::Cas(Digest::of_bytes(b"object bytes")))
            .arg(ArgToken::OutputSlot(0))
            .input(token.clone(), Digest::of_bytes(b"input bytes"))
            .setting("BACKEND", "ld64")
            .build()
    };
    let first = build();
    let second = build();
    assert_eq!(first.encode(), second.encode(), "encoding is deterministic");

    let expected = blake3::hash(&first.encode()).to_hex().to_string();
    assert_eq!(
        ActionKey::of(&first).digest_hex(),
        expected,
        "the key digest is blake3 of the TLV bytes"
    );

    let bytes = first.encode();
    assert_eq!(
        &bytes[0..4],
        b"HBRK",
        "the TLV stream starts with the HBRK magic"
    );
    assert_eq!(bytes[4], 1, "the header pins schema version 1");

    // Every typed argv kind changes the key: the preimage is token-typed,
    // not a bag of strings.
    let lit_only = KeyBuilder::new(Domain::Link)
        .toolchain_fingerprint("t")
        .sdk_fingerprint("s")
        .arg(ArgToken::lit("ld"))
        .arg(ArgToken::lit("cas-shaped"))
        .arg(ArgToken::lit("slot-0"))
        .build();
    assert_ne!(
        ActionKey::of(&first),
        ActionKey::of(&lit_only),
        "Cas and OutputSlot tokens are distinguishable from Lit"
    );

    // A different domain separates the key space.
    let other_domain = KeyBuilder::new(Domain::Scan)
        .toolchain_fingerprint("t")
        .sdk_fingerprint("s")
        .arg(ArgToken::lit("ld"))
        .build();
    assert_ne!(
        ActionKey::of(&first).domain(),
        ActionKey::of(&other_domain).domain(),
        "domains are distinct key spaces"
    );
}

/// HM-09 scope: the Rewriter handles prefix-map flags — a
/// `<flag>=<path>=<replacement>` argv element gets its embedded path
/// rewritten to a token, so the worktree root never enters a preimage
/// through it (the A.6 debug prefix-map contract, kept from the v1
/// behavior on typed-token semantics).
#[test]
fn rewriter_rewrites_prefix_map_flags_and_passes_literals_through() {
    let root = fixture_root("prefix-map", b"prefix body");
    let rewriter = KeyRewriter::new(&root);

    let flag = rewriter
        .rewrite(&format!("-fdebug-prefix-map={}=@repo", root.display()))
        .expect("prefix-map flag rewrites");
    match flag {
        ArgToken::Lit(text) => assert_eq!(
            text, "-fdebug-prefix-map=@repo=@repo",
            "the embedded worktree root becomes the @repo stem"
        ),
        other => panic!("a prefix-map flag rewrites to one literal, got {other:?}"),
    }

    let literal = rewriter.rewrite("-Onone").expect("literals pass through");
    assert!(matches!(literal, ArgToken::Lit(ref text) if text == "-Onone"));

    let path = rewriter
        .rewrite(&root.join("src/app/main.swift").display().to_string())
        .expect("an in-root absolute path rewrites");
    match path {
        ArgToken::Path(token) => {
            assert_eq!(token.as_str(), "src/app/main.swift");
            assert!(token.is_repo());
        }
        other => panic!("an in-root path rewrites to a Path token, got {other:?}"),
    }

    let malformed = rewriter
        .rewrite("-fdebug-prefix-map=only-path")
        .expect_err("a prefix-map flag without a replacement half is invalid");
    assert_eq!(malformed.diagnostic().code().to_string(), "HBR-0101");
}
