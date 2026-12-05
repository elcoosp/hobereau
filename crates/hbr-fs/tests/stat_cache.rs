//! HM-02 `StatCache` contract tests.
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-02 A2): "`StatCache` skips re-hash
//! iff (mtime,size,inode) unchanged and re-hashes otherwise."

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fs::{PathToken, StatCache};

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

#[test]
fn a2_cache_skips_rehash_when_stat_triple_is_unchanged() {
    let root = scratch("skip");
    let file = root.join("input.o");
    std::fs::write(&file, b"deterministic bytes").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let mut cache = StatCache::new();
    let first = cache.digest(&root, &token).expect("first digest");
    assert_eq!(cache.rehashes(), 1, "cold entry is hashed once");

    let second = cache.digest(&root, &token).expect("second digest");
    assert_eq!(first, second);
    assert_eq!(
        cache.rehashes(),
        1,
        "(mtime,size,inode) unchanged: no re-hash"
    );
}

#[test]
fn a2_cache_rehashes_when_mtime_changes() {
    let root = scratch("mtime");
    let file = root.join("input.o");
    std::fs::write(&file, b"same bytes").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let mut cache = StatCache::new();
    let first = cache.digest(&root, &token).expect("digest");
    set_mtime(&file, mtime_stamp(&file) + 1_000_000_000);

    let second = cache.digest(&root, &token).expect("digest after touch");
    assert_eq!(first, second, "content is unchanged, digest is unchanged");
    assert_eq!(cache.rehashes(), 2, "mtime change forces a re-hash");
}

#[test]
fn a2_cache_rehashes_when_size_changes() {
    let root = scratch("size");
    let file = root.join("input.o");
    std::fs::write(&file, b"one").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let mut cache = StatCache::new();
    let first = cache.digest(&root, &token).expect("digest");
    std::fs::write(&file, b"one!").expect("file grown");

    let second = cache.digest(&root, &token).expect("digest after growth");
    assert_ne!(first, second, "content changed: digest changed");
    assert_eq!(cache.rehashes(), 2, "size change forces a re-hash");
}

#[test]
fn a2_cache_rehashes_when_inode_changes() {
    let root = scratch("inode");
    let file = root.join("input.o");
    std::fs::write(&file, b"stable content").expect("file written");
    let token = PathToken::new("input.o").expect("valid token");

    let mut cache = StatCache::new();
    let first = cache.digest(&root, &token).expect("digest");
    let mtime = mtime_stamp(&file);

    // Swap in a new inode with identical content and identical mtime/size.
    let swap = root.join("swap.o");
    std::fs::write(&swap, b"stable content").expect("swap written");
    set_mtime(&swap, mtime);
    std::fs::rename(&swap, &file).expect("inode swapped");
    set_mtime(&file, mtime);

    let second = cache.digest(&root, &token).expect("digest after swap");
    assert_eq!(first, second, "content is identical");
    assert_eq!(cache.rehashes(), 2, "inode change forces a re-hash");
}

#[test]
fn a2_missing_file_is_a_diagnostic_not_a_panic() {
    let root = scratch("missing");
    let token = PathToken::new("ghost.o").expect("valid token");
    let mut cache = StatCache::new();
    let error = cache.digest(&root, &token).expect_err("missing file");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0004");
}
