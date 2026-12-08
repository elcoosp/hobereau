//! GC contract test (milestones/HM-10.md pin A2).
//!
//! Plan pin (HM-10 A2): "GC keeps reachable blobs and removes unreachable
//! ones."

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, Get, KeyBuilder};
use hbr_fs::{Digest, PathToken};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("hbr-cas-gc-{label}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn key_for(domain: Domain, tag: &str) -> ActionKey {
    let preimage = KeyBuilder::new(domain)
        .toolchain_fingerprint("gc-test-toolchain")
        .sdk_fingerprint("gc-test-sdk")
        .arg(ArgToken::lit("tool"))
        .arg(ArgToken::Path(
            PathToken::new(format!("{tag}.bin")).expect("valid token"),
        ))
        .input(
            PathToken::new(format!("{tag}.bin")).expect("valid token"),
            Digest::of_bytes(tag.as_bytes()),
        )
        .build();
    ActionKey::of(&preimage)
}

#[test]
fn a3_mark_sweep_keeps_reachable_and_removes_unreachable() {
    let store = CasStore::open(&scratch("sweep")).expect("store opens");
    let keep = key_for(Domain::Swiftc, "keep");
    let drop_a = key_for(Domain::Swiftc, "drop-a");
    let drop_b = key_for(Domain::Link, "drop-b");
    store.put(&keep, b"keep bytes", 0).expect("put keep");
    store.put(&drop_a, b"drop a bytes", 0).expect("put drop a");
    store.put(&drop_b, b"drop b bytes", 0).expect("put drop b");

    let report = store.mark_sweep([&keep]).expect("mark-sweep succeeds");
    assert_eq!(report.kept_blobs, 1, "the reachable blob survives");
    assert_eq!(report.removed_blobs, 2, "unreachable blobs are gone");
    assert_eq!(report.removed_meta, 2, "their meta sidecars are gone too");

    assert_eq!(
        store.get(&keep).expect("get keep"),
        Get::Hit(b"keep bytes".to_vec())
    );
    assert_eq!(store.get(&drop_a).expect("get drop a"), Get::Miss);
    assert_eq!(store.get(&drop_b).expect("get drop b"), Get::Miss);
}

#[test]
fn a3_sweep_is_idempotent_and_an_empty_store_sweeps_clean() {
    let store = CasStore::open(&scratch("idempotent")).expect("store opens");
    let report = store
        .mark_sweep(std::iter::empty::<&ActionKey>())
        .expect("empty sweep");
    assert_eq!(report, hbr_cas::SweepReport::default());

    let key = key_for(Domain::Bundle, "twice");
    store.put(&key, b"twice bytes", 0).expect("put");
    store.mark_sweep([&key]).expect("first sweep keeps it");
    let second = store
        .mark_sweep([&key])
        .expect("second sweep is idempotent");
    assert_eq!(second.kept_blobs, 1);
    assert_eq!(second.removed_blobs, 0);
    assert_eq!(second.removed_meta, 0);
    assert_eq!(
        store.get(&key).expect("get"),
        Get::Hit(b"twice bytes".to_vec())
    );
}

#[test]
fn a3_sweep_preserves_the_meta_of_reachable_blobs() {
    let store = CasStore::open(&scratch("meta")).expect("store opens");
    let keep = key_for(Domain::Scan, "meta-keep");
    let sweep_out = key_for(Domain::Scan, "meta-drop");
    store.put(&keep, b"keep meta bytes", 5).expect("put keep");
    store
        .put(&sweep_out, b"drop meta bytes", 5)
        .expect("put drop");

    store.mark_sweep([&keep]).expect("sweep");
    let meta = store.meta(&keep).expect("reachable meta survives");
    assert_eq!(meta.cost_ms, 5);
    assert!(
        store.meta(&sweep_out).is_err(),
        "unreachable meta is removed with its blob"
    );
}

/// The combined sweep keeps both families in one pass: the per-family
/// sweeps each remove every blob outside their own marks (the families are
/// indistinguishable by name), so `mark_sweep_all` is the only
/// composition that garbage-collects without destroying reachable blobs
/// of the other family. Consumed by `hobereau cache gc` (HM-30).
#[test]
fn the_combined_sweep_keeps_both_families() {
    let store = CasStore::open(&scratch("combined")).expect("store opens");
    let action = key_for(Domain::Swiftc, "combined-action");
    store.put(&action, b"action bytes", 0).expect("put action");
    let content = store.put_content(b"content bytes").expect("put content");
    let orphan = key_for(Domain::Link, "combined-orphan");
    store.put(&orphan, b"orphan bytes", 0).expect("put orphan");

    let report = store
        .mark_sweep_all([&action], [&content])
        .expect("combined sweep");
    assert_eq!(
        report.kept_blobs, 2,
        "both marked blobs survive: {report:?}"
    );
    assert_eq!(
        report.removed_blobs, 1,
        "the unmarked blob is swept: {report:?}"
    );
    assert_eq!(
        store.get(&action).expect("get"),
        Get::Hit(b"action bytes".to_vec())
    );
    assert_eq!(
        store.get_content(&content).expect("get content"),
        Get::Hit(b"content bytes".to_vec())
    );
    assert!(
        matches!(store.get(&orphan).expect("get orphan"), Get::Miss),
        "the unmarked blob is gone"
    );
}
