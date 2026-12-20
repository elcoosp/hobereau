//! HM-119 acceptance pins for `hbr-cas` (milestones/HM-119.md), each quoted
//! verbatim in a comment above the test that encodes it (ARCHITECTURE
//! testing-tiers convention): injected faults (partial write, disk full,
//! torn stored bytes) never surface corrupt output through the real store
//! seam — verify-on-read quarantines instead of serving.

use std::path::PathBuf;
use std::sync::Arc;

use hbr_cas::sim::{CasFault, ChaosFaultHook, Corruption};
use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, Get, KeyBuilder, VerifyReport};

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-cas-hm119-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A deterministic action key for a fake action (token-shaped argv only).
fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("hm119-test-toolchain")
        .sdk_fingerprint("hm119-test-sdk")
        .arg(ArgToken::lit("fake"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// The HM-119 A2 pin, store half: a *partial write* fault (the hook
/// truncates the bytes at the real write path, exactly what a torn
/// temp+rename leaves behind) must never be served later: the first
/// `get` after the fault quarantines the truncated blob and reports a
/// miss, a clean re-put restores service, and the quarantine copy is out
/// of the addressed layout.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_partial_write_is_never_served() {
    let dir = scratch("partial-write");
    let hook = Arc::new(ChaosFaultHook::new());
    hook.arm(1, CasFault::PartialWrite { keep: 8 });
    let store = CasStore::open(&dir)
        .expect("store opens")
        .with_fault_hook(Arc::clone(&hook) as Arc<dyn hbr_cas::sim::WriteFaultHook>);
    let key = key_for("partial");
    let payload: Vec<u8> = (0..64u32)
        .map(|i| u8::try_from(i % 251).expect("in range"))
        .collect();

    // The fault fires on the first blob write: the blob lands truncated
    // (the put itself cannot know better — a torn write looks like a
    // success at write time), while the meta sidecar records the digest
    // of the *full* payload.
    store
        .put(&key, &payload, 5)
        .expect("the torn write reports success at write time");
    hook.fired_and_clear("the armed fault fired exactly once");

    // The serving path must detect the mismatch and refuse: miss, never
    // the truncated bytes.
    let served = store.get(&key).expect("the read itself is infallible");
    assert_eq!(served, Get::Miss, "a partial write is never served");
    assert!(
        !store.contains(&key),
        "the quarantined blob is out of the layout"
    );
    let quarantine = store.root().join("quarantine");
    assert!(quarantine.is_dir(), "the truncated copy was quarantined");

    // A clean re-put (the fault is spent) restores the entry.
    store
        .put(&key, &payload, 5)
        .expect("the clean re-put succeeds");
    let served = store.get(&key).expect("the read succeeds");
    assert_eq!(served, Get::Hit(payload), "the clean bytes are served");
}

/// The HM-119 A2 pin, disk-full half: a *disk full* fault at the real
/// write path fails the put with the registered `HBR-0103` write
/// diagnostic, the entry stays a miss, and the store recovers on the next
/// clean put.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_disk_full_fails_then_recovers() {
    let dir = scratch("disk-full");
    let hook = Arc::new(ChaosFaultHook::new());
    hook.arm(1, CasFault::DiskFull);
    let store = CasStore::open(&dir)
        .expect("store opens")
        .with_fault_hook(Arc::clone(&hook) as Arc<dyn hbr_cas::sim::WriteFaultHook>);
    let key = key_for("diskfull");
    let payload = b"the full payload bytes".to_vec();

    let error = store
        .put(&key, &payload, 5)
        .expect_err("the disk-full fault fails the write");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0103",
        "the write failure carries the registered write diagnostic"
    );
    assert_eq!(store.get(&key).expect("read is infallible"), Get::Miss);
    hook.fired_and_clear("the armed fault fired exactly once");

    store.put(&key, &payload, 5).expect("the next put succeeds");
    assert_eq!(
        store.get(&key).expect("read is infallible"),
        Get::Hit(payload),
        "the store recovered"
    );
}

/// The HM-119 A2 pin, torn-stored-bytes half: bytes that are corrupted
/// *after* a successful put (the crash-after-rename window, injected
/// through the real on-disk layout) are quarantined on the next consult —
/// `get` misses, `clone_out` fails with the registered `HBR-0109`
/// quarantine diagnostic and `verify_keys` names the entry.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_torn_stored_bytes_are_quarantined_on_consult() {
    let dir = scratch("torn-stored");
    let store = CasStore::open(&dir).expect("store opens");
    let key = key_for("torn");
    let payload = b"a payload long enough to truncate meaningfully".to_vec();
    store
        .put(&key, &payload, 5)
        .expect("the clean put succeeds");

    Corruption::Truncate { keep: 6 }
        .apply(&hbr_cas::sim::blob_path(&store, &key))
        .expect("the corruption applies through the real layout");

    let served = store.get(&key).expect("the read itself is infallible");
    assert_eq!(served, Get::Miss, "the torn blob is never served");
    assert!(!store.contains(&key), "the torn blob was quarantined away");

    // verify_keys sweeps the store: the (re-stored, re-corrupted) entry
    // is named and quarantined, a clean neighbor is verified.
    store.put(&key, &payload, 5).expect("the re-put succeeds");
    Corruption::FlipByte { offset: 3 }
        .apply(&hbr_cas::sim::blob_path(&store, &key))
        .expect("the corruption applies");
    let neighbor = key_for("neighbor");
    store
        .put(&neighbor, b"clean neighbor bytes", 5)
        .expect("the neighbor put succeeds");
    let report = store
        .verify_keys([&key, &neighbor])
        .expect("the verify walk succeeds");
    assert_eq!(
        report,
        VerifyReport {
            verified: 1,
            quarantined: vec![key.digest_hex().to_owned()],
        },
        "exactly the corrupt entry is quarantined"
    );

    // clone_out of a corrupt entry fails with HBR-0109 instead of copying
    // corrupt bytes.
    store.put(&key, &payload, 5).expect("the re-put succeeds");
    Corruption::FlipByte { offset: 3 }
        .apply(&hbr_cas::sim::blob_path(&store, &key))
        .expect("the corruption applies");
    let dst = dir.join("clone-out-dst.bin");
    let error = store
        .clone_out(&key, &dst, &hbr_fs::FileCopy::new())
        .expect_err("clone-out refuses corrupt bytes");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0109",
        "the refusal carries the registered quarantine diagnostic"
    );
}

/// The HM-119 A2 pin, backward-compatibility half: a meta sidecar written
/// before this row (no recorded payload digest) keeps serving — the
/// verification is additive and fails open for entries that never
/// recorded a reference, so a cache populated by an older build is not
/// silently invalidated.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_a2_legacy_meta_without_digest_fails_open() {
    let dir = scratch("legacy-meta");
    let store = CasStore::open(&dir).expect("store opens");
    let key = key_for("legacy");
    let payload = b"payload written by a pre-HM-119 build".to_vec();
    store.put(&key, &payload, 5).expect("the put succeeds");

    // Rewrite the sidecar the old shape: domain, cost, created_at only.
    let meta_path = hbr_cas::sim::meta_path(&store, &key);
    std::fs::write(
        &meta_path,
        format!("{{\n  \"domain\": \"module\",\n  \"cost_ms\": 5,\n  \"created_at\": 1\n}}"),
    )
    .expect("the legacy sidecar is written");
    let served = store.get(&key).expect("the read is infallible");
    assert_eq!(
        served,
        Get::Hit(payload),
        "a sidecar without a recorded digest keeps serving (fail open)"
    );
}

/// The registry pin: `HBR-0109` stays the quarantine diagnostic the
/// verify-on-read path maps onto (append-only registry — HM-119 allocates
/// no new cas code), and the typed error carries it.
#[test]
fn hm119_registry_quarantine_code_unchanged() {
    let error = hbr_cas::CasError::VerifyMismatch {
        digest: "abc".to_owned(),
    };
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0109",
        "the quarantine diagnostic is unchanged"
    );
    let registry = hbr_diag::Registry::load(include_str!("../../hbr-diag/registry.toml"))
        .expect("the registry parses");
    let entry = registry
        .entries()
        .iter()
        .find(|entry| entry.code().to_string() == "HBR-0109")
        .expect("HBR-0109 is registered");
    assert_eq!(entry.crate_name(), "hbr-cas");
}
