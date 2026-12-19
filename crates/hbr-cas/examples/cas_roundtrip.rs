//! Demo (A.6 / ADR-0002 / HM-10): the `hbr:v1:<domain>:<blake3-hex>`
//! [`ActionKey`] over the tagged binary TLV preimage — typed argv tokens
//! through the [`KeyRewriter`], the `explain` JSON rendering, the blob
//! store with verify, the action cache and manifest replay, and mark-sweep
//! GC.
//!
//! Run with: `cargo run -p hbr-cas --example cas_roundtrip`

use std::path::{Path, PathBuf};

use hbr_cas::{
    ActionCache, ActionKey, CasStore, Domain, Get, KeyBuilder, KeyPreimage, KeyRewriter,
};
use hbr_fs::{FileCopy, PathToken, StatCache};

/// Builds a fake checkout root with one source file and the matching
/// preimage: absolute argv paths are tokenized by the rewriter (exactly
/// what a real compile action produces before keying), the input rides as
/// a typed `(PathToken, Digest)` pair.
fn fixture(label: &str, content: &[u8]) -> (PathBuf, KeyPreimage) {
    let root = std::env::temp_dir().join(format!("hbr-cas-example-{label}-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src/app")).expect("example dirs");
    std::fs::write(root.join("src/app/main.swift"), content).expect("example file");

    let cache = StatCache::new();
    let token = PathToken::new("src/app/main.swift").expect("valid token");
    let digest = cache.digest(&root, &token).expect("digest");
    let rewriter = KeyRewriter::new(&root);
    let argv = rewriter
        .rewrite_argv(&[
            "swiftc".to_owned(),
            root.join("src/app/main.swift").display().to_string(),
            "-o".to_owned(),
            root.join("main.o").display().to_string(),
        ])
        .expect("example argv rewrites");
    let preimage = KeyBuilder::new(Domain::Swiftc)
        .toolchain_fingerprint("example-toolchain")
        .sdk_fingerprint("example-sdk")
        .setting("SWIFT_VERSION", "5")
        .input(token, digest)
        .args(argv)
        .build();
    (root, preimage)
}

/// Identical content at two different checkout roots → identical keys, the
/// TLV preimage explain rendering and the first-differing-field diff.
fn demo_keys_and_explain() -> ActionKey {
    let (root_a, preimage_a) = fixture("root-a", b"print(\"hello\")");
    let (root_b, preimage_b) = fixture("root-b", b"print(\"hello\")");
    let key_a = ActionKey::of(&preimage_a);
    let key_b = ActionKey::of(&preimage_b);
    println!("root A: {}", root_a.display());
    println!("root B: {}", root_b.display());
    println!("key A:  {key_a}");
    println!("key B:  {key_b}");
    assert_eq!(key_a, key_b, "roots are rewritten away; content matches");

    // The explain rendering: JSON of the preimage, only for humans (A.6).
    println!(
        "\nexplain: {}",
        preimage_a.explain().to_json_string().expect("renders")
    );
    println!(
        "explain_diff(A, B): {:?}",
        preimage_a
            .explain_diff(&preimage_b)
            .map(|diff| diff.to_string())
    );

    // A one-byte content change changes the key (HM-09 A2).
    let (_root_one_byte, preimage_changed) = fixture("changed", b"print(\"hello?\")");
    let key_changed = ActionKey::of(&preimage_changed);
    assert_ne!(
        key_a, key_changed,
        "a one-byte input change changes the key"
    );
    println!("changed content key: {key_changed}");
    key_a
}

/// The blob store roundtrip: put → contains → get → meta → clone-out.
fn demo_store(store: &CasStore, cache: &Path, key: &ActionKey) {
    println!("\ncontains before put: {}", store.contains(key));
    store
        .put(key, b"fake object bytes for the example", 12)
        .expect("put");
    println!("contains after put:  {}", store.contains(key));
    match store.get(key).expect("get succeeds") {
        Get::Hit(bytes) => println!("get: {:?}", String::from_utf8_lossy(&bytes)),
        Get::Miss => println!("get: miss (unexpected after put)"),
    }
    let meta = store.meta(key).expect("meta");
    println!(
        "meta: domain={} cost_ms={} created_at={}",
        meta.domain, meta.cost_ms, meta.created_at
    );

    // Clone-out: reflink when the probe succeeds, std::fs::copy otherwise.
    let dst = cache.join("materialized.o");
    let mechanism = store
        .clone_out(key, &dst, &FileCopy::new())
        .expect("clone out");
    match mechanism {
        hbr_fs::CopyMechanism::Reflink => println!("materialized via in-process reflink"),
        hbr_fs::CopyMechanism::Hardlink => println!("materialized via hard link"),
        hbr_fs::CopyMechanism::Fallback => println!("materialized via std::fs::copy fallback"),
    }
}

/// The action cache and manifest replay (HM-10): an action's outputs as a
/// versioned manifest over content blobs, replayed to a tree whose digest
/// equals the original (A5), plus verify on the stored content.
fn demo_action_cache(store: &CasStore, cache: &Path, key: &ActionKey) {
    let mut manifest = hbr_cas::OutputManifest::new();
    for (relative, bytes, mode) in [
        ("Contents/MacOS/Demo", b"mach-o bytes".to_vec(), 0o755u32),
        (
            "Contents/Resources/carrot.txt",
            b"carrot v1\n".to_vec(),
            0o644,
        ),
        ("Contents/Info.plist", b"<plist/>".to_vec(), 0o644),
    ] {
        let digest = store.put_content(&bytes).expect("content put");
        manifest.push(hbr_cas::ManifestEntry {
            path: relative.to_owned(),
            digest,
            mode,
        });
    }
    let ac = ActionCache::open(cache).expect("action cache opens");
    ac.put(key, &manifest).expect("manifest put");
    let replay_root = cache.join("replay-dst");
    let replayed = manifest
        .replay(store, &replay_root)
        .expect("replay materializes");
    println!(
        "\nmanifest: {} entries, tree digest {replayed} (original {})",
        manifest.entries().len(),
        manifest.tree_digest()
    );
    assert_eq!(replayed, manifest.tree_digest(), "the replay proves itself");
    let report = store
        .verify([&manifest.entries()[0].digest])
        .expect("verify");
    println!("verify: {} blob intact", report.verified);
    let _ = std::fs::remove_dir_all(&replay_root);
}

/// Mark-sweep GC: an unreachable second key is swept, the reachable one
/// stays (under the advisory GC lock).
fn demo_gc(store: &CasStore, key: &ActionKey) {
    let (_root_gone, preimage_gone) = fixture("swept", b"unreachable content");
    let key_gone = ActionKey::of(&preimage_gone);
    store
        .put(&key_gone, b"unreachable bytes", 3)
        .expect("put swept");
    let report = store.mark_sweep([key]).expect("sweep");
    println!(
        "\nsweep: kept={} removed_blobs={} removed_meta={}",
        report.kept_blobs, report.removed_blobs, report.removed_meta
    );
    assert_eq!(store.get(&key_gone).expect("get after sweep"), Get::Miss);
    assert_eq!(
        store.get(key).expect("get after sweep"),
        Get::Hit(b"fake object bytes for the example".to_vec())
    );
}

fn main() {
    let key_a = demo_keys_and_explain();

    let cache = std::env::temp_dir().join(format!("hbr-cas-example-cache-{}", std::process::id()));
    let store = CasStore::open(&cache).expect("store opens");
    demo_store(&store, &cache, &key_a);
    demo_action_cache(&store, &cache, &key_a);
    demo_gc(&store, &key_a);

    let _ = std::fs::remove_dir_all(&cache);
}
