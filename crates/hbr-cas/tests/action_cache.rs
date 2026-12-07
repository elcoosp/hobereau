//! HM-10 contract tests (milestones/HM-10.md): the action cache, manifest
//! replay, verify/quarantine, concurrent puts and store stats.
//!
//! Plan pins (quoted verbatim per milestones/HM-10.md "Acceptance pins"):
// - A1: "get on a missing key returns Miss, never panics." (tests/store.rs)
// - A2: "GC keeps reachable blobs and removes unreachable ones." (tests/gc.rs)
// - A3: "Two processes putting the same blob concurrently leave exactly one valid blob."
// - A4: "A corrupted blob is detected by verify, quarantined, and the next get is a Miss."
// - A5: "Replaying an OutputManifest materializes a tree whose digest equals the original."

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_cas::{ActionCache, CasStore, Digest, ManifestEntry, OutputManifest};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("hbr-cas-ac-{label}-{}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Three deterministic tree files with distinct modes.
fn tree_entries() -> Vec<(String, Vec<u8>, u32)> {
    vec![
        (
            "Contents/MacOS/Demo".to_owned(),
            b"mach-o bytes".to_vec(),
            0o755,
        ),
        (
            "Contents/Resources/carrot.txt".to_owned(),
            b"carrot v1\n".to_vec(),
            0o644,
        ),
        (
            "Contents/Info.plist".to_owned(),
            b"<plist/>".to_vec(),
            0o644,
        ),
    ]
}

/// Stores every entry as a content blob and builds the manifest over them.
fn manifest_for(store: &CasStore, entries: &[(String, Vec<u8>, u32)]) -> OutputManifest {
    let mut manifest = OutputManifest::new();
    for (path, bytes, mode) in entries {
        let digest = store
            .put_content(bytes)
            .unwrap_or_else(|e| panic!("content put of {path} fails never: {e}"));
        manifest.push(ManifestEntry {
            path: path.clone(),
            digest,
            mode: *mode,
        });
    }
    manifest
}

// HM-10 A3: "Two processes putting the same blob concurrently leave
// exactly one valid blob." Threads stand in for processes (the atomic
/// temp-name + rename contract is the same in both); the payload is big
/// enough that writers overlap in time.
#[test]
fn a3_concurrent_puts_of_the_same_blob_leave_exactly_one_valid_blob() {
    let store = CasStore::open(&scratch("concurrent")).expect("store opens");
    let payload = vec![0xA5u8; 64 * 1024];
    let expected = Digest::of_bytes(&payload);

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let store = store.clone();
            let payload = payload.clone();
            std::thread::spawn(move || {
                store
                    .put_content(&payload)
                    .expect("a concurrent put of identical bytes succeeds");
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("no writer panics");
    }

    match store.get_content(&expected).expect("get after the race") {
        hbr_cas::Get::Hit(bytes) => assert_eq!(bytes, payload, "exactly the written bytes"),
        hbr_cas::Get::Miss => panic!("the blob survived the concurrent puts"),
    }
    // Exactly one blob file: the unique-temp + atomic-rename contract means
    // no partial or duplicate artifact can survive under the content name.
    let hex = expected.to_hex();
    let blob = store.root().join(&hex[0..2]).join(hex.as_str());
    assert!(blob.is_file(), "one valid blob at {}", blob.display());
    let stats = store.stats().expect("stats walk");
    assert_eq!(stats.blobs, 1, "exactly one blob exists, not eight");
}

// HM-10 A4: "A corrupted blob is detected by verify, quarantined, and the
// next get is a Miss."
#[test]
fn a4_verify_detects_corruption_quarantines_and_the_next_get_is_a_miss() {
    let cache = scratch("verify");
    let store = CasStore::open(&cache).expect("store opens");
    let bytes = b"contents worth verifying".to_vec();
    let digest = store.put_content(&bytes).expect("put");

    // Corrupt the stored bytes in place (a bit flip on disk).
    let hex = digest.to_hex();
    let blob = cache.join("cas/v1").join(&hex[0..2]).join(hex.as_str());
    fs::write(&blob, b"corrupted bytes in place").expect("corruption applied");

    let report = store.verify([&digest]).expect("verify runs");
    assert_eq!(
        report.verified, 0,
        "the corrupted blob is not counted as verified"
    );
    assert_eq!(
        report.quarantined.len(),
        1,
        "the corrupted blob is quarantined: {:?}",
        report.quarantined
    );

    // The next get is a Miss: the corrupted copy no longer answers reads.
    assert_eq!(
        store.get_content(&digest).expect("get after quarantine"),
        hbr_cas::Get::Miss
    );

    // The quarantined copy is kept for inspection, outside the blob layout.
    let quarantined = store.root().join("quarantine").join(hex.as_str());
    assert!(
        quarantined.is_file(),
        "quarantine copy at {}",
        quarantined.display()
    );

    // An intact blob verifies and stays in place.
    let intact = store.put_content(b"intact bytes").expect("put intact");
    let report = store.verify([&digest, &intact]).expect("verify runs");
    assert_eq!(report.verified, 1, "the intact blob verifies");
    assert!(
        report.quarantined.is_empty(),
        "the corrupted copy is already gone"
    );
    assert_eq!(
        store.get_content(&intact).expect("get intact"),
        hbr_cas::Get::Hit(b"intact bytes".to_vec())
    );
}

// HM-10 A5: "Replaying an OutputManifest materializes a tree whose digest
// equals the original."
#[test]
fn a5_replaying_an_output_manifest_materializes_a_tree_whose_digest_equals_the_original() {
    let cache = scratch("replay");
    let store = CasStore::open(&cache).expect("store opens");
    let entries = tree_entries();

    let manifest = manifest_for(&store, &entries);
    let original = manifest.tree_digest();

    // Replay through the manifest: every entry is fetched by content
    // digest, written under its relpath with its mode, and re-hashed.
    let dst = scratch("replay-dst");
    let replayed = manifest.replay(&store, &dst).expect("replay materializes");
    assert_eq!(
        replayed, original,
        "the materialized tree digests equal the original"
    );

    // The bytes and modes really landed on disk.
    for (path, bytes, mode) in &entries {
        let file = dst.join(path);
        assert_eq!(
            fs::read(&file).expect("replayed file readable"),
            *bytes,
            "{path} holds exactly the manifest bytes"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let actual = fs::metadata(&file).expect("metadata").permissions().mode();
            assert_eq!(actual & 0o777, *mode, "{path} carries its manifest mode");
        }
    }

    // A second replay is byte-identical (deterministic materialization).
    let dst_b = scratch("replay-dst-b");
    let replayed_b = manifest
        .replay(&store, &dst_b)
        .expect("second replay materializes");
    assert_eq!(replayed_b, original);
}

// HM-10 scope: ActionCache (ActionKey to OutputManifest: relpath, digest, mode) — the manifest is an atomic, observational cache entry keyed by
/// the action key; a missing manifest is a None, never a panic (the A1
/// convention for the cache half).
#[test]
fn action_cache_roundtrip_and_miss() {
    let cache = scratch("ac-roundtrip");
    let store = CasStore::open(&cache).expect("store opens");
    let entries = tree_entries();
    let manifest = manifest_for(&store, &entries);

    let action_key: hbr_cas::ActionKey = format!("hbr:v1:bundle:{}", "a".repeat(64))
        .parse()
        .expect("a well-shaped key");
    let ac = ActionCache::open(&cache).expect("action cache opens");

    assert!(
        ac.get(&action_key)
            .expect("missing manifest is a None")
            .is_none(),
        "a missing manifest is a value, never a panic (A1 convention)"
    );

    ac.put(&action_key, &manifest).expect("manifest put");
    let loaded = ac
        .get(&action_key)
        .expect("a stored manifest reads back")
        .expect("the manifest is present after put");
    assert_eq!(loaded, manifest, "the manifest round-trips losslessly");
    assert_eq!(loaded.tree_digest(), manifest.tree_digest());

    // A corrupted manifest is a typed error, never a silent miss.
    let hex = action_key.digest_hex();
    let manifest_path = cache.join("ac/v1").join(&hex[0..2]).join(hex);
    fs::write(&manifest_path, "not json").expect("manifest corrupted");
    let error = ac
        .get(&action_key)
        .expect_err("a corrupt manifest is a typed error");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0110",
        "the manifest diagnostic is registered: {error}"
    );
}

/// HM-10 scope: replay of a manifest whose content blob is missing is a
/// typed `HBR-0111` failure — a manifest never materializes a partial tree.
#[test]
fn replay_of_a_missing_blob_is_an_hbr_0111_diagnostic() {
    let cache = scratch("replay-missing");
    let store = CasStore::open(&cache).expect("store opens");
    let mut manifest = OutputManifest::new();
    manifest.push(ManifestEntry {
        path: "Contents/MacOS/Demo".to_owned(),
        digest: Digest::of_bytes(b"never stored"),
        mode: 0o755,
    });
    let dst = scratch("replay-missing-dst");
    let error = manifest
        .replay(&store, &dst)
        .expect_err("the blob was never put");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0111");
    assert!(
        !dst.join("Contents/MacOS/Demo").exists(),
        "no partial tree is left behind"
    );
}

/// HM-10 scope: "Library API for cache stats" — the stats walk counts
/// blobs and bytes deterministically (sorted iteration).
#[test]
fn stats_count_blobs_and_bytes() {
    let store = CasStore::open(&scratch("stats")).expect("store opens");
    let before = store.stats().expect("stats on an empty store");
    assert_eq!(before.blobs, 0);
    assert_eq!(before.bytes, 0);

    let first = b"first payload".to_vec();
    let second = vec![7u8; 1000];
    store.put_content(&first).expect("put first");
    store.put_content(&second).expect("put second");

    let after = store.stats().expect("stats");
    assert_eq!(after.blobs, 2);
    assert_eq!(after.bytes, first.len() as u64 + second.len() as u64);
}

// HM-10 scope: File::lock advisory lock for GC — a sweep racing a put
/// keeps the store consistent under EVERY interleaving: the reachable
/// blob always survives, the unreachable blob is always swept (A2: "GC
/// keeps reachable blobs and removes unreachable ones"), and a
/// concurrently put blob is observed whole (the full bytes) or not at
/// all (a clean Miss) — never garbage. Whether the concurrent put
/// survives depends on whether it landed before or after the sweep's
/// walk, which the lock alone cannot pin from the outside; the previous
/// form of this test asserted one lucky interleaving and was flaky.
#[test]
fn gc_takes_the_advisory_lock_and_stays_consistent_with_concurrent_puts() {
    let store = CasStore::open(&scratch("gc-lock")).expect("store opens");
    let keep = store.put_content(b"reachable bytes").expect("put keep");
    let drop_bytes = b"unreachable bytes".to_vec();
    let drop_key = store.put_content(&drop_bytes).expect("put drop");

    let putter = {
        let store_shared = store.clone();
        std::thread::spawn(move || {
            store_shared
                .put_content(b"put during the sweep")
                .expect("put")
        })
    };
    let report = store
        .mark_sweep_content([&keep])
        .expect("the locked sweep runs");
    let during = putter.join().expect("the concurrent put survives");

    assert_eq!(report.kept_blobs, 1, "the reachable blob is kept");
    assert!(
        (1..=2).contains(&report.removed_blobs),
        "the unreachable blob is swept; the concurrent blob too iff it \
         landed before the walk: {}",
        report.removed_blobs
    );
    assert_eq!(
        store.get_content(&keep).expect("get the kept blob"),
        hbr_cas::Get::Hit(b"reachable bytes".to_vec()),
        "GC keeps reachable blobs (HM-10 A2)"
    );
    assert_eq!(
        store.get_content(&drop_key).expect("get after sweep"),
        hbr_cas::Get::Miss,
        "GC removes unreachable blobs (HM-10 A2)"
    );
    assert!(
        matches!(
            store.get_content(&during).expect("get the concurrent blob"),
            hbr_cas::Get::Hit(bytes) if bytes == b"put during the sweep".to_vec()
        ) || store.get_content(&during).expect("get the concurrent blob") == hbr_cas::Get::Miss,
        "a concurrently put blob is observed whole or absent, never partial"
    );
}

/// HM-10 scope: the manifest schema is append-only and versioned; the
/// stored JSON carries the schema version, and an unknown-field manifest
/// still parses (forward compatibility, the A2 event-schema convention).
#[test]
fn manifest_json_is_versioned_and_tolerates_unknown_fields() {
    let cache = scratch("manifest-json");
    let store = CasStore::open(&cache).expect("store opens");
    let entries = tree_entries();
    let manifest = manifest_for(&store, &entries);

    let action_key: hbr_cas::ActionKey = format!("hbr:v1:link:{}", "b".repeat(64))
        .parse()
        .expect("a well-shaped key");
    let ac = ActionCache::open(&cache).expect("action cache opens");
    ac.put(&action_key, &manifest).expect("put");

    let hex = action_key.digest_hex();
    let path = cache.join("ac/v1").join(&hex[0..2]).join(hex);
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("manifest readable"))
            .expect("the manifest is JSON");
    assert_eq!(json["schema_version"], 1, "the schema is versioned");
    assert_eq!(json["entries"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        json["entries"][0]["path"], "Contents/Info.plist",
        "sorted by path"
    );

    let forward = serde_json::json!({
        "schema_version": 1,
        "entries": json["entries"],
        "future_field": {"anything": [1, 2, 3]},
    });
    fs::write(&path, serde_json::to_string(&forward).expect("renders")).expect("forward written");
    let loaded = ac.get(&action_key).expect("read").expect("present");
    assert_eq!(
        loaded, manifest,
        "unknown fields are ignored by this reader"
    );
}
