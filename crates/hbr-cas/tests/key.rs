//! HM-03 key contract tests (docs/ARCHITECTURE.md §12).
//!
//! Plan pins:
//! - A1: "`ActionKey` format is hbr:v1:<domain>:<blake3-hex> and excludes absolute paths, mtimes, and non-whitelisted env."
//! - A2: "Identical inputs from two different roots produce equal keys; a one-byte input change changes the key."

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_cas::{ActionKey, Domain, KeyInput};
use hbr_fs::{PathToken, StatCache};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-cas-key-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Creates a fake checkout root with `src/app/main.swift` holding `content`
/// and returns a [`KeyInput`] whose argv and inputs reference it by absolute
/// path / content digest — the shape a real compile action produces.
fn fixture(label: &str, content: &[u8]) -> (PathBuf, KeyInput) {
    let root = scratch(label);
    std::fs::create_dir_all(root.join("src/app")).expect("fixture dirs");
    std::fs::write(root.join("src/app/main.swift"), content).expect("fixture file");
    let cache = StatCache::new();
    let token = PathToken::new("src/app/main.swift").expect("valid token");
    let digest = cache.digest(&root, &token).expect("digest").to_hex();
    let input = KeyInput {
        domain: Domain::Swiftc,
        toolchain_fingerprint: "toolchain-fake-1".to_owned(),
        sdk_fingerprint: "sdk-fake-1".to_owned(),
        argv: vec![
            "swiftc".to_owned(),
            root.join("src/app/main.swift").display().to_string(),
            "-o".to_owned(),
            root.join("out.o").display().to_string(),
        ],
        inputs: BTreeMap::from([(token, digest)]),
        settings: BTreeMap::from([("SWIFT_VERSION".to_owned(), "5".to_owned())]),
    };
    (root, input)
}

#[test]
fn a1_key_format_is_domain_separated_blake3_hex() {
    let (root, input) = fixture("format", b"format bytes");
    let key = ActionKey::build(&input, &root).expect("key builds");
    let text = key.to_string();
    let prefix = "hbr:v1:swiftc:";
    assert!(text.starts_with(prefix), "key is {text:?}");
    let hex = &text[prefix.len()..];
    assert_eq!(hex.len(), 64, "blake3 hex digest is 64 chars: {text:?}");
    assert!(
        hex.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "digest is lowercase hex: {text:?}"
    );
    let parsed: ActionKey = text.parse().expect("round-trips");
    assert_eq!(parsed, key);
}

#[test]
fn a1_every_domain_renders_and_parses() {
    assert_eq!(Domain::all().len(), 8, "§5.2 domain set is closed");
    for domain in Domain::all() {
        let parsed: Domain = domain.to_string().parse().expect("domain parses");
        assert_eq!(parsed, domain);
    }
    assert!("nonsense".parse::<Domain>().is_err());
}

#[test]
fn a1_malformed_keys_are_rejected_as_hbr_0101() {
    for bad in [
        "",
        "cas:v1:swiftc:aa",
        "hbr:v2:swiftc:aa",
        "hbr:v1:link:aa",
        "hbr:v1:unknown-domain:aa",
        "hbr:v1:swiftc",
        "hbr:v1:swiftc:0123",
        "hbr:v1:swiftc:0123456789abcdef0123456789abcdef0123456789abcdef0123456789ABCDEF",
    ] {
        let error = bad
            .parse::<ActionKey>()
            .expect_err("malformed keys never parse");
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0101",
            "code for {bad:?}"
        );
    }
}

#[test]
fn a1_preimage_is_canonical_json_with_only_the_documented_fields() {
    let (root, input) = fixture("canonical", b"canonical bytes");
    let preimage = ActionKey::preimage(&input, &root).expect("preimage builds");
    let value: serde_json::Value = serde_json::from_str(&preimage).expect("canonical JSON");
    let keys: Vec<String> = value
        .as_object()
        .expect("preimage is a JSON object")
        .keys()
        .cloned()
        .collect();
    // The closed §5.2 field set, in sorted (canonical) key order. There is no
    // field mtimes, env, hostname, username or wall-clock could live in.
    assert_eq!(
        keys,
        vec![
            "argv",
            "domain",
            "inputs",
            "sdk_fingerprint",
            "settings",
            "toolchain_fingerprint",
        ],
        "canonical preimage field set: {keys:?}"
    );

    // Absolute argv paths are rewritten to @repo tokens; the root itself and
    // any absolute path must not appear anywhere in the preimage.
    let argv = value["argv"].as_array().expect("argv is an array");
    assert!(
        argv.contains(&serde_json::Value::String(
            "@repo/src/app/main.swift".to_owned()
        )),
        "absolute input was rewritten to a token: {argv:?}"
    );
    assert!(
        argv.contains(&serde_json::Value::String("-o".to_owned())),
        "non-path argv elements pass through: {argv:?}"
    );
    assert!(
        !preimage.contains(&root.display().to_string()),
        "the checkout root must not leak into the preimage: {preimage:?}"
    );
    assert!(
        !preimage.contains("/tmp/"),
        "no absolute paths in the preimage: {preimage:?}"
    );
}

#[test]
fn a1_absolute_path_outside_root_is_an_hbr_0102_diagnostic() {
    let (root, mut input) = fixture("outside-root", b"outside bytes");
    input.argv = vec!["/etc/passwd".to_owned()];
    let error = ActionKey::build(&input, &root).expect_err("absolute path cannot be rewritten");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0102");
    assert!(
        error.to_string().contains("/etc/passwd"),
        "the offending path is named: {error}"
    );
}

#[test]
fn a1_parent_dir_escape_is_an_hbr_0102_diagnostic() {
    let (root, mut input) = fixture("parent-escape", b"escape bytes");
    input.argv = vec![root.join("..").join("escapee").display().to_string()];
    let error = ActionKey::build(&input, &root).expect_err("'..' must never become a token");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0102");
}

#[test]
fn a2_identical_inputs_from_two_roots_produce_equal_keys() {
    let (root_a, input_a) = fixture("root-a", b"identical bytes");
    let (root_b, input_b) = fixture("root-b", b"identical bytes");
    assert_ne!(root_a, root_b, "the roots really are different paths");
    let key_a = ActionKey::build(&input_a, &root_a).expect("key a");
    let key_b = ActionKey::build(&input_b, &root_b).expect("key b");
    assert_eq!(key_a, key_b, "checkout roots are rewritten away (A2)");
}

#[test]
fn a2_one_byte_input_change_changes_the_key() {
    let (root, input) = fixture("one-byte", b"payload-A");
    let key_a = ActionKey::build(&input, &root).expect("key a");

    std::fs::write(root.join("src/app/other.swift"), b"payload-B").expect("one-byte sibling");
    let token = PathToken::new("src/app/other.swift").expect("valid token");
    let cache = StatCache::new();
    let digest = cache.digest(&root, &token).expect("digest").to_hex();
    let mut input_b = input;
    input_b.inputs = BTreeMap::from([(token, digest)]);
    let key_b = ActionKey::build(&input_b, &root).expect("key b");
    assert_ne!(key_a, key_b, "a one-byte input change changes the key");
}

#[test]
fn a2_stat_triple_change_with_same_content_does_not_change_the_key() {
    // §5.1: "mtime is a cache heuristic ONLY — it NEVER enters an ActionKey."
    // Touching the file's mtime (same size, inode and content) forces the
    // StatCache to re-hash; the digest — the only thing keys see — is stable.
    let (root, input) = fixture("mtime", b"same content");
    let key_a = ActionKey::build(&input, &root).expect("key a");

    let path = root.join("src/app/main.swift");
    let file = std::fs::File::options()
        .append(true)
        .open(&path)
        .expect("open");
    file.set_times(std::fs::FileTimes::new().set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_234_567),
    ))
    .expect("mtime touched");
    drop(file);

    let token = PathToken::new("src/app/main.swift").expect("valid token");
    let cache = StatCache::new();
    let digest = cache
        .digest(&root, &token)
        .expect("digest after touch")
        .to_hex();
    let mut input_b = input;
    input_b.inputs = BTreeMap::from([(token, digest)]);
    let key_b = ActionKey::build(&input_b, &root).expect("key b");
    assert_eq!(key_a, key_b, "mtime never enters the key");
}
