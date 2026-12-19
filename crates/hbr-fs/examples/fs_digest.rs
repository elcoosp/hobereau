//! HM-04 demo: the [`Digest`] newtype and the racy-safe, concurrent,
//! persistent [`StatCache`].
//!
//! Run with: `cargo run -p hbr-fs --example fs_digest`

use std::time::Duration;

use hbr_fs::{CacheLoad, Digest, HashPolicy, PathToken, StatCache};

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-fs-digest-example-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).expect("example dirs");
    std::fs::write(root.join("src/main.swift"), b"print(\"hello\")").expect("example file");

    // Digest: one-shot, streaming, domain-separated.
    let one_shot = Digest::of_bytes(b"hobereau");
    let mut stream = Digest::streaming();
    stream.update(b"hob");
    stream.update(b"ereau");
    println!("digest          = {one_shot}");
    let streamed = stream.finalize();
    println!("streamed        = {streamed}");
    let domained = Digest::domain("hobereau:demo/docs", b"hobereau");
    println!("domain (doc)    = {domained}");

    // Digest renders as 64 lowercase hex chars and parses back (A4).
    let round_tripped: Digest = one_shot.to_hex().parse().expect("hex parses back");
    assert_eq!(round_tripped, one_shot);

    // StatCache: cold pass, then a warm pass that skips every re-hash.
    let policy = HashPolicy::default().with_racy_window(Duration::ZERO);
    let cache = StatCache::with_policy(policy);
    let token = PathToken::new("src/main.swift").expect("valid token");
    let cold = cache.digest(&root, &token).expect("cold digest");
    let warm = cache.digest(&root, &token).expect("warm digest");
    let same = cold == warm;
    println!("cold == warm    = {same} (rehashes: {})", cache.rehashes());

    // Persistence: save, then load into a fresh cache (A3).
    let path = root.join(".hobereau/stat-cache.v1");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("state dir");
    cache.save(&path).expect("save");
    let CacheLoad {
        cache: loaded,
        diagnostics,
    } = StatCache::load_with(&path, policy);
    assert!(diagnostics.is_empty(), "well-formed cache loads cleanly");
    let served = loaded.digest(&root, &token).expect("digest after load");
    println!(
        "persisted       = {served} (entries: {}, rehashes after load: {})",
        loaded.len(),
        loaded.rehashes()
    );

    let _ = std::fs::remove_dir_all(&root);
}
