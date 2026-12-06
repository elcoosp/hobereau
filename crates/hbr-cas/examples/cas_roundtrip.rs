//! HM-03 demo (docs/ARCHITECTURE.md §12): the `hbr:v1:<domain>:<blake3-hex>`
//! [`ActionKey`], the blob store, reflink-preferred clone-out and mark-sweep GC.
//!
//! Run with: `cargo run -p hbr-cas --example cas_roundtrip`

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_cas::{ActionKey, CasStore, Domain, Get, KeyInput};
use hbr_fs::{FileCopy, PathToken, StatCache};

/// Builds a fake checkout root with one source file and the matching
/// [`KeyInput`] (absolute argv paths — exactly what a real compile action
/// produces before keying).
fn fixture(label: &str, content: &[u8]) -> (PathBuf, KeyInput) {
    let root = std::env::temp_dir().join(format!("hbr-cas-example-{label}-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src/app")).expect("example dirs");
    std::fs::write(root.join("src/app/main.swift"), content).expect("example file");

    let cache = StatCache::new();
    let token = PathToken::new("src/app/main.swift").expect("valid token");
    let digest = cache.digest(&root, &token).expect("digest").to_hex();
    let input = KeyInput {
        domain: Domain::Swiftc,
        toolchain_fingerprint: "example-toolchain".to_owned(),
        sdk_fingerprint: "example-sdk".to_owned(),
        argv: vec![
            "swiftc".to_owned(),
            root.join("src/app/main.swift").display().to_string(),
            "-o".to_owned(),
            root.join("main.o").display().to_string(),
        ],
        inputs: BTreeMap::from([(token, digest)]),
        settings: BTreeMap::new(),
    };
    (root, input)
}

fn main() {
    // Identical content at two different checkout roots → identical keys (A2).
    let (root_a, input_a) = fixture("root-a", b"print(\"hello\")");
    let (root_b, input_b) = fixture("root-b", b"print(\"hello\")");
    let key_a = ActionKey::build(&input_a, &root_a).expect("key a");
    let key_b = ActionKey::build(&input_b, &root_b).expect("key b");
    println!("root A: {}", root_a.display());
    println!("root B: {}", root_b.display());
    println!("key A:  {key_a}");
    println!("key B:  {key_b}");
    assert_eq!(key_a, key_b, "roots are rewritten away; content matches");

    // Blob store roundtrip: put → contains → get.
    let cache = std::env::temp_dir().join(format!("hbr-cas-example-cache-{}", std::process::id()));
    let store = CasStore::open(&cache).expect("store opens");
    println!("\ncontains before put: {}", store.contains(&key_a));
    store
        .put(&key_a, b"fake object bytes for the example", 12)
        .expect("put");
    println!("contains after put:  {}", store.contains(&key_a));
    match store.get(&key_a).expect("get succeeds") {
        Get::Hit(bytes) => println!("get: {:?}", String::from_utf8_lossy(&bytes)),
        Get::Miss => println!("get: miss (unexpected after put)"),
    }
    let meta = store.meta(&key_a).expect("meta");
    println!(
        "meta: domain={} cost_ms={} created_at={}",
        meta.domain, meta.cost_ms, meta.created_at
    );

    // Clone-out: reflink when the probe succeeds, std::fs::copy otherwise.
    let dst = cache.join("materialized.o");
    let mechanism = store
        .clone_out(&key_a, &dst, &FileCopy::new())
        .expect("clone out");
    match mechanism {
        hbr_fs::CopyMechanism::Reflink => println!("materialized via in-process reflink"),
        hbr_fs::CopyMechanism::Hardlink => println!("materialized via hard link"),
        hbr_fs::CopyMechanism::Fallback => println!("materialized via std::fs::copy fallback"),
    }

    // Mark-sweep GC: an unreachable second key is swept, the reachable one stays.
    let (root_gone, input_gone) = fixture("swept", b"unreachable content");
    let key_gone = ActionKey::build(&input_gone, &root_gone).expect("swept key");
    store
        .put(&key_gone, b"unreachable bytes", 3)
        .expect("put swept");
    let report = store.mark_sweep([&key_a]).expect("sweep");
    println!(
        "\nsweep: kept={} removed_blobs={} removed_meta={}",
        report.kept_blobs, report.removed_blobs, report.removed_meta
    );
    assert_eq!(store.get(&key_gone).expect("get after sweep"), Get::Miss);
    assert_eq!(
        store.get(&key_a).expect("get after sweep"),
        Get::Hit(b"fake object bytes for the example".to_vec())
    );

    let _ = std::fs::remove_dir_all(&root_a);
    let _ = std::fs::remove_dir_all(&root_b);
    let _ = std::fs::remove_dir_all(&cache);
}
