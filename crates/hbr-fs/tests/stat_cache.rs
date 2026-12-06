//! HM-04 `StatCache` contract tests.
//!
//! Plan pins from milestones/HM-04.md are quoted verbatim in plain comments
//! above each test (the testing-tiers convention). The v2 stat contract
//! (docs/ARCHITECTURE.md A.6) supersedes the v1 `(mtime, size, inode)` triple
//! with `(mtime, ctime, size, inode, dev)` outside the racy window; the
//! settled-skip test pins that successor.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use hbr_fs::{HashPolicy, PathToken, StatCache};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("hbr-fs-stat-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Full mtime timestamp (nanoseconds since the Unix epoch) of `path`.
fn mtime_stamp(path: &Path) -> i64 {
    let meta = std::fs::metadata(path).expect("meta");
    meta.mtime()
        .saturating_mul(1_000_000_000)
        .saturating_add(meta.mtime_nsec())
}

fn set_mtime(path: &Path, nanos_since_epoch: i64) {
    use std::fs::FileTimes;
    use std::time::{Duration, UNIX_EPOCH};

    let time = UNIX_EPOCH + Duration::from_nanos(nanos_since_epoch.max(0).cast_unsigned());
    let file = std::fs::File::options()
        .append(true)
        .open(path)
        .expect("open for times");
    let times = FileTimes::new().set_modified(time);
    file.set_times(times).expect("mtime set");
}

/// A cache whose racy window is closed: freshly recorded entries are
/// immediately settled, so the hot path is exercised deterministically.
fn settled_cache() -> StatCache {
    StatCache::with_policy(HashPolicy::default().with_racy_window(Duration::ZERO))
}

fn assert_send_sync<T: Send + Sync>() {}

// HM-04 A2, static half: "StatCache is Send + Sync; ..."
#[test]
fn a2_stat_cache_is_send_and_sync() {
    assert_send_sync::<StatCache>();
    assert_send_sync::<hbr_fs::Digest>();
}

// HM-04 A2, dynamic half: "... N threads hashing the same token perform
// exactly one hash."
#[test]
fn a2_n_threads_hashing_one_token_hash_exactly_once() {
    let root = scratch("threads");
    let file = root.join("shared.o");
    std::fs::write(&file, b"shared bytes").expect("file written");
    let token = PathToken::new("shared.o").expect("valid token");

    let cache = Arc::new(settled_cache());
    let barrier = Arc::new(Barrier::new(8));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let cache = Arc::clone(&cache);
        let barrier = Arc::clone(&barrier);
        let root = root.clone();
        let token = token.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            cache.digest(&root, &token).expect("digest")
        }));
    }
    let mut digests = Vec::new();
    for handle in handles {
        digests.push(handle.join().expect("thread joins"));
    }
    assert!(
        digests.iter().all(|d| *d == digests[0]),
        "every thread observes the same digest"
    );
    assert_eq!(cache.rehashes(), 1, "exactly one hash across 8 threads");
    let _ = std::fs::remove_dir_all(&root);
}

// HM-04 A1: "A file modified in place within the same timestamp tick with
// identical size and inode is re-hashed, never served stale." — under the
// default policy the whole scenario runs inside the racy window.
#[test]
fn a1_same_tick_in_place_rewrite_is_rehashed_not_served_stale() {
    let root = scratch("racy-rewrite");
    let file = root.join("input.o");
    let token = PathToken::new("input.o").expect("valid token");

    let cache = StatCache::new();
    std::fs::write(&file, b"aaaa").expect("file written");
    let first = cache.digest(&root, &token).expect("first digest");

    // In-place rewrite: identical size (4 bytes) and identical inode, within
    // the same timestamp tick as the recorded entry.
    std::fs::write(&file, b"bbbb").expect("in-place rewrite");
    let second = cache.digest(&root, &token).expect("second digest");

    assert_ne!(first, second, "never serve a stale digest");
    assert_eq!(cache.rehashes(), 2, "the racy guard re-hashed");
    let _ = std::fs::remove_dir_all(&root);
}

/// The racy window itself: an entry recorded inside the window re-hashes on
/// every lookup until it settles ("re-hashed until settled", HM-04 scope).
#[test]
fn racy_entries_rehash_until_settled() {
    let root = scratch("until-settled");
    let file = root.join("input.o");
    std::fs::write(&file, b"bytes").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let cache =
        StatCache::with_policy(HashPolicy::default().with_racy_window(Duration::from_secs(3_600)));
    let first = cache.digest(&root, &token).expect("digest");
    let second = cache.digest(&root, &token).expect("digest again");
    assert_eq!(first, second, "content unchanged");
    assert_eq!(
        cache.rehashes(),
        2,
        "inside the window every lookup re-hashes"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Settled hot path: a settled entry whose `(mtime, ctime, size, inode, dev)`
/// tuple is unchanged skips the re-hash (docs/ARCHITECTURE.md A.6).
#[test]
fn settled_entry_with_matching_stat_tuple_skips_rehash() {
    let root = scratch("settled-skip");
    let file = root.join("input.o");
    std::fs::write(&file, b"deterministic bytes").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let cache = settled_cache();
    let first = cache.digest(&root, &token).expect("first digest");
    assert_eq!(cache.rehashes(), 1, "cold entry is hashed once");
    let second = cache.digest(&root, &token).expect("second digest");
    assert_eq!(first, second);
    assert_eq!(cache.rehashes(), 1, "matching settled tuple: no re-hash");
    let _ = std::fs::remove_dir_all(&root);
}

/// A settled entry re-hashes when any tuple component changes: mtime, size,
/// or inode (v1 A2 successor, extended with ctime/dev storage).
#[test]
fn settled_entry_rehashes_when_the_stat_tuple_changes() {
    let root = scratch("tuple-change");
    let file = root.join("input.o");
    std::fs::write(&file, b"same bytes").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let cache = settled_cache();
    let first = cache.digest(&root, &token).expect("digest");
    set_mtime(&file, mtime_stamp(&file) + 1_000_000_000);
    let second = cache.digest(&root, &token).expect("digest after touch");
    assert_eq!(first, second, "content unchanged, digest unchanged");
    assert_eq!(cache.rehashes(), 2, "mtime change forces a re-hash");

    std::fs::write(&file, b"one!").expect("file grown");
    let third = cache.digest(&root, &token).expect("digest after growth");
    assert_ne!(first, third, "content changed: digest changed");
    assert_eq!(cache.rehashes(), 3, "size change forces a re-hash");
    let _ = std::fs::remove_dir_all(&root);
}

/// A missing file is the registered stat diagnostic, not a panic.
#[test]
fn missing_file_is_a_diagnostic_not_a_panic() {
    let root = scratch("missing");
    let token = PathToken::new("ghost.o").expect("valid token");
    let cache = StatCache::new();
    let error = cache.digest(&root, &token).expect_err("missing file");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0004");
    let _ = std::fs::remove_dir_all(&root);
}

// --- HM-04 A3: persistence ---------------------------------------------------

const THREE_FILES: [&str; 3] = ["alpha.bin", "beta.bin", "gamma.bin"];

fn populate(cache: &StatCache, root: &Path) -> Vec<hbr_fs::Digest> {
    THREE_FILES
        .iter()
        .map(|name| {
            let file = root.join(name);
            std::fs::write(&file, name.as_bytes()).expect("file written");
            let token = PathToken::new(name).expect("valid token");
            cache.digest(root, &token).expect("digest")
        })
        .collect()
}

// HM-04 A3: "A persisted cache round-trips; ..."
#[test]
fn a3_persisted_cache_round_trips() {
    let root = scratch("roundtrip");
    let path = root.join(".hobereau/stat-cache.v1");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("state dir");

    let cache = settled_cache();
    let digests = populate(&cache, &root);
    cache.save(&path).expect("save");

    let loaded = StatCache::load_with(
        &path,
        HashPolicy::default().with_racy_window(Duration::ZERO),
    );
    assert!(
        loaded.diagnostics.is_empty(),
        "a well-formed file loads without diagnostics"
    );
    assert_eq!(loaded.cache.len(), THREE_FILES.len(), "entries round-trip");
    let token = PathToken::new("alpha.bin").expect("valid token");
    let served = loaded
        .cache
        .digest(&root, &token)
        .expect("digest after load");
    assert_eq!(
        served, digests[0],
        "persisted digest is served, never wrong"
    );
    assert_eq!(
        loaded.cache.rehashes(),
        0,
        "the warm entry is settled and skips the re-hash"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// HM-04 A3: "... a truncated or corrupted cache file yields an empty cache
// plus a diagnostic, never a panic or a wrong digest."
#[test]
fn a3_truncated_cache_file_yields_empty_cache_plus_diagnostic() {
    let root = scratch("truncated");
    let path = root.join("stat-cache.v1");
    let cache = settled_cache();
    populate(&cache, &root);
    cache.save(&path).expect("save");

    let raw = std::fs::read(&path).expect("saved bytes");
    std::fs::write(&path, &raw[..raw.len() / 2]).expect("truncated");

    let loaded = StatCache::load(&path);
    assert_eq!(loaded.cache.len(), 0, "empty cache, never a wrong digest");
    assert_eq!(loaded.diagnostics.len(), 1, "exactly one diagnostic");
    assert_eq!(loaded.diagnostics[0].code().to_string(), "HBR-0010");
    let _ = std::fs::remove_dir_all(&root);
}

/// Corrupted content (checksum mismatch) behaves like truncation.
#[test]
fn a3_corrupted_cache_file_yields_empty_cache_plus_diagnostic() {
    let root = scratch("corrupted");
    let path = root.join("stat-cache.v1");
    let cache = settled_cache();
    populate(&cache, &root);
    cache.save(&path).expect("save");

    let mut raw = std::fs::read(&path).expect("saved bytes");
    let mid = raw.len() / 2;
    raw[mid] ^= 0xFF;
    std::fs::write(&path, &raw).expect("corrupted");

    let loaded = StatCache::load(&path);
    assert_eq!(loaded.cache.len(), 0);
    assert_eq!(loaded.diagnostics[0].code().to_string(), "HBR-0010");
    let _ = std::fs::remove_dir_all(&root);
}

/// A version-mismatched file is an empty cache plus a diagnostic.
#[test]
fn a3_version_mismatched_file_yields_empty_cache_plus_diagnostic() {
    let root = scratch("version");
    let path = root.join("stat-cache.v1");
    let cache = settled_cache();
    populate(&cache, &root);
    cache.save(&path).expect("save");

    let mut raw = std::fs::read(&path).expect("saved bytes");
    // The version field sits right after the 8-byte magic.
    raw[8..12].copy_from_slice(&99u32.to_le_bytes());
    std::fs::write(&path, &raw).expect("version bumped");

    let loaded = StatCache::load(&path);
    assert_eq!(loaded.cache.len(), 0);
    assert_eq!(loaded.diagnostics[0].code().to_string(), "HBR-0011");
    let _ = std::fs::remove_dir_all(&root);
}

/// A missing cache file is the normal first run: empty cache, no diagnostics.
#[test]
fn missing_cache_file_is_empty_without_diagnostics() {
    let root = scratch("missing-file");
    let loaded = StatCache::load(&root.join("never-written.v1"));
    assert_eq!(loaded.cache.len(), 0);
    assert_eq!(loaded.diagnostics.len(), 0);
}

/// Garbage at the path (not even the magic) is a corrupt diagnostic.
#[test]
fn garbage_magic_yields_corrupt_diagnostic() {
    let root = scratch("garbage");
    let path = root.join("stat-cache.v1");
    std::fs::write(&path, b"not a cache at all").expect("garbage written");
    let loaded = StatCache::load(&path);
    assert_eq!(loaded.cache.len(), 0);
    assert_eq!(loaded.diagnostics[0].code().to_string(), "HBR-0010");
    let _ = std::fs::remove_dir_all(&root);
}
