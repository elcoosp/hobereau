//! The HM-119 model-based test for the `StatCache` (milestones/HM-119.md
//! scope: "model-based tests (CAS, StatCache)"): a seeded operation
//! sequence drives the real stat-guided hash cache over a real tree —
//! no-op consults, same-content rewrites, content changes — against a
//! model that tracks the bytes each file holds. The served digest must
//! equal the file's content digest after every operation (never stale),
//! the rehash counter moves only when the stat tuple can have moved, and
//! the persisted cache reloads to the same model.

use std::collections::BTreeMap;
use std::path::PathBuf;

use hbr_fs::{Digest, HashPolicy, PathToken, StatCache};

/// The replay seed of the operation sequence.
const SEED: u64 = 0x1199_00CA;

/// The seeded PRNG (xorshift64\*; self-contained, mirroring the sim's).
fn next_random(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hbr-graph-hm119-stat-model-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A cache whose racy window is closed, so freshly recorded entries are
/// immediately settled and the rehash counter is deterministic per
/// metadata change.
fn settled_cache() -> StatCache {
    StatCache::with_policy(HashPolicy::default().with_racy_window(std::time::Duration::ZERO))
}

/// The model: the bytes each file currently holds.
#[derive(Default)]
struct Model {
    contents: BTreeMap<String, Vec<u8>>,
}

impl Model {
    /// The digest the cache must serve for `file`.
    fn expected(&self, file: &str) -> Digest {
        Digest::of_bytes(
            self.contents
                .get(file)
                .expect("the model only consults written files"),
        )
    }
}

/// The HM-119 A2 scope (the model-based `StatCache` test): over a seeded
/// sequence of 600 operations the cache never serves a stale digest —
/// every consult equals the file's content digest — the rehash counter
/// moves only across operations that rewrote a file, and a save/load
/// round trip preserves the model.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_model_stat_cache_never_serves_stale_digests() {
    let root = scratch("stat");
    let files = ["m0.o", "m1.o", "m2.o", "m3.o"];
    let tokens: Vec<(String, PathToken)> = files
        .iter()
        .map(|file| {
            (
                (*file).to_owned(),
                PathToken::new(file).expect("valid token"),
            )
        })
        .collect();
    for (_, token) in &tokens {
        std::fs::write(root.join(token.as_path()), b"seed bytes")
            .expect("the seed file is written");
    }
    let mut model = Model::default();
    for (name, token) in &tokens {
        let bytes = b"seed bytes".to_vec();
        std::fs::write(root.join(token.as_path()), &bytes).expect("the file is written");
        model.contents.insert(name.clone(), bytes);
    }
    // Every recorded entry must be strictly settled before the next
    // consult (recorded_at > mtime): a two-millisecond gap after every
    // write keeps the racy-index edge out of the model's reach.
    let settle = std::time::Duration::from_millis(2);

    let cache = settled_cache();
    // Prime the cache with one consult per file (the model matches);
    // the settle gap makes every entry strictly settled first.
    std::thread::sleep(settle);
    for (name, token) in &tokens {
        let served = cache.digest(&root, token).expect("the digest");
        assert_eq!(served, model.expected(name), "the priming consult matches");
    }
    let rehashes_after_prime = cache.rehashes();
    assert_eq!(
        rehashes_after_prime,
        files.len(),
        "the priming pass hashes each file once"
    );

    let mut state = SEED;
    let mut rehashes = rehashes_after_prime;
    for step in 0..600u64 {
        let roll = next_random(&mut state) % 4;
        let index = usize::try_from(next_random(&mut state) % 4).expect("bounded");
        let (name, token) = &tokens[index];
        match roll {
            // A no-op consult: the stat tuple cannot have moved, so the
            // rehash counter must not move either.
            0 | 1 => {
                let served = cache.digest(&root, token).expect("the digest");
                assert_eq!(
                    served,
                    model.expected(name),
                    "step {step}: a no-op consult is never stale ({name})"
                );
                assert_eq!(
                    cache.rehashes(),
                    rehashes,
                    "step {step}: a no-op consult re-hashes nothing"
                );
            }
            // A same-content rewrite: the content identity is unchanged
            // and the stat tuple moved (the settle gap guarantees the
            // mtime moved), so the consult re-hashes and the served
            // digest stays the model's.
            2 => {
                let bytes = model.contents.get(name).expect("the file exists").clone();
                std::fs::write(root.join(token.as_path()), &bytes)
                    .expect("the same-content rewrite lands");
                std::thread::sleep(settle);
                let served = cache.digest(&root, token).expect("the digest");
                assert_eq!(
                    served,
                    model.expected(name),
                    "step {step}: a same-content rewrite serves the same digest"
                );
                assert!(
                    cache.rehashes() > rehashes,
                    "step {step}: the rewrite moved the stat tuple and re-hashed"
                );
                rehashes = cache.rehashes();
            }
            // A content change with a strictly different size (size is
            // part of the tuple): the digest must follow the content.
            _ => {
                let bytes = vec![
                    u8::try_from(step % 251).expect("in range");
                    64 + usize::try_from(step % 32).expect("in range")
                ];
                std::fs::write(root.join(token.as_path()), &bytes)
                    .expect("the content change lands");
                model.contents.insert(name.clone(), bytes);
                std::thread::sleep(settle);
                let served = cache.digest(&root, token).expect("the digest");
                assert_eq!(
                    served,
                    model.expected(name),
                    "step {step}: the digest follows the content ({name})"
                );
                assert!(
                    cache.rehashes() > rehashes,
                    "step {step}: the content change re-hashed"
                );
                rehashes = cache.rehashes();
            }
        }
    }

    // The persistence round trip: the saved cache reloads to the same
    // model (every consult is a stat pass, zero re-hashes).
    let save_path = root.join("stat.v1");
    cache.save(&save_path).expect("the cache saves");
    let reloaded = StatCache::load(&save_path);
    assert!(
        reloaded.diagnostics.is_empty(),
        "the persisted cache reloads clean"
    );
    std::thread::sleep(settle);
    assert_eq!(
        reloaded.cache.len(),
        files.len(),
        "the reload restores every entry"
    );
    for (name, token) in &tokens {
        let served = reloaded.cache.digest(&root, token).expect("the digest");
        assert_eq!(
            served,
            model.expected(name),
            "the reloaded cache serves the model's digest ({name})"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
