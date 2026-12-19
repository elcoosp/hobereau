//! HM-04 `Digest` contract tests.
//!
//! Plan pin (milestones/HM-04.md A4): "Digest renders as 64 lowercase hex
//! chars and parses back; invalid input is a typed HBR diagnostic."

use std::time::Duration;

use hbr_fs::{Digest, HashPolicy, StreamingDigest};

/// HM-04 A4: "Digest renders as 64 lowercase hex chars and parses back."
#[test]
fn a4_digest_renders_64_lowercase_hex_and_parses_back() {
    let digest = Digest::of_bytes(b"hobereau");
    let hex = digest.to_hex();
    assert_eq!(hex.len(), 64, "64 hex chars");
    assert!(
        hex.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "lowercase hex only: {hex}"
    );
    let parsed: Digest = hex.parse().expect("round-trips through FromStr");
    assert_eq!(parsed, digest);
    assert_eq!(parsed.to_string(), hex, "Display matches to_hex");
}

/// HM-04 A4: "... invalid input is a typed HBR diagnostic."
#[test]
fn a4_invalid_digest_input_is_a_typed_diagnostic() {
    for bad in ["", "z", "A", "ab", &"a".repeat(63)[..], &"g".repeat(64)[..]] {
        let error = bad.parse::<Digest>().expect_err(bad);
        assert_eq!(
            error.diagnostic().code().to_string(),
            "HBR-0009",
            "invalid input {bad:?} maps to HBR-0009"
        );
        assert!(
            !error.diagnostic().remediation().is_empty(),
            "remediation present"
        );
    }
}

/// `Digest::of_bytes` is deterministic BLAKE3; the domain-separated keyed
/// constructor differs per context and from the undomained digest.
#[test]
fn of_bytes_is_deterministic_and_domain_separated() {
    let plain = Digest::of_bytes(b"input");
    assert_eq!(plain, Digest::of_bytes(b"input"), "deterministic");
    assert_ne!(plain, Digest::of_bytes(b"other"));
    let a = Digest::domain("hobereau:test/a", b"input");
    let b = Digest::domain("hobereau:test/b", b"input");
    assert_ne!(a, b, "contexts separate domains");
    assert_ne!(a, plain, "domaining changes the digest");
}

/// The streaming hasher matches the one-shot digest for split inputs.
#[test]
fn streaming_digest_matches_one_shot() {
    let (part1, part2) = (b"hello ".as_slice(), b"hobereau".as_slice());
    let mut stream = StreamingDigest::new();
    stream.update(part1);
    stream.update(part2);
    assert_eq!(
        stream.finalize(),
        Digest::of_bytes(b"hello hobereau"),
        "streamed == one-shot"
    );
}

/// File hashing matches in-memory hashing, on both the small-buffer path and
/// the large-file (rayon chunk) path of the [`HashPolicy`].
#[test]
fn of_file_matches_of_bytes_on_both_hash_paths() {
    let dir = std::env::temp_dir().join(format!("hbr-fs-digest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch");
    let path = dir.join("blob.bin");
    let content: Vec<u8> = (0..64_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &content).expect("file written");

    let small = Digest::of_file(&path).expect("default policy");
    assert_eq!(small, Digest::of_bytes(&content));

    let large_policy = HashPolicy::default()
        .with_large_file_threshold(1_024)
        .with_large_chunk_bytes(8_192);
    let large = Digest::of_file_with(&path, &large_policy).expect("rayon path");
    assert_eq!(large, Digest::of_bytes(&content), "rayon path is identical");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `Digest` orders lexicographically and serializes as its hex string.
#[test]
fn digest_orders_and_serializes_as_hex() {
    let a = Digest::from_raw([0u8; 32]);
    let mut b_bytes = [0u8; 32];
    b_bytes[31] = 1;
    let b = Digest::from_raw(b_bytes);
    assert!(a < b, "Ord follows the raw bytes");
    let json = serde_json::to_string(&a).expect("serialize");
    assert_eq!(json, format!("\"{}\"", a.to_hex()), "serde renders hex");
    let back: Digest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, a);

    let settled = HashPolicy::default().with_racy_window(Duration::ZERO);
    assert_eq!(settled.racy_window, Duration::ZERO, "policy builder");
}
