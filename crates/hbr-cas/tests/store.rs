//! Store contract tests (milestones/HM-10.md pin A1).
//!
//! Plan pin (HM-10 A1): "get on a missing key returns Miss, never panics."
//! GC lives in `tests/gc.rs`. Also pins the A.6 store layout
//! (`<cache>/cas/v1/<hh>/<hash>` + observational `.meta` sidecar) and the
//! reflink-preferred clone-out ("Materialization prefers a reflink and
//! falls back to a plain copy").

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, Get, KeyBuilder};
use hbr_fs::{CopyMechanism, Digest, FileCopy, PathToken};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-cas-store-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A deterministic key tagged by `tag` and `domain` (no filesystem needed:
/// the input digest is derived from the tag itself). Built through the
/// HM-09 [`KeyBuilder`]: typed argv tokens, a typed input digest.
fn key_for(domain: Domain, tag: &str) -> ActionKey {
    let token = PathToken::new(format!("{tag}.bin")).expect("valid token");
    let preimage = KeyBuilder::new(domain)
        .toolchain_fingerprint("store-test-toolchain")
        .sdk_fingerprint("store-test-sdk")
        .arg(ArgToken::lit("tool"))
        .arg(ArgToken::Path(
            PathToken::new(format!("{tag}.src")).expect("valid token"),
        ))
        .input(token, Digest::of_bytes(tag.as_bytes()))
        .build();
    ActionKey::of(&preimage)
}

#[test]
fn a3_get_on_missing_key_returns_miss_never_panics() {
    let store = CasStore::open(&scratch("missing")).expect("store opens");
    let key = key_for(Domain::Link, "never-put");
    let get = store
        .get(&key)
        .expect("get on a missing key is not an error");
    assert_eq!(get, Get::Miss, "missing keys return Miss, never panic");
    assert!(!store.contains(&key));
}

#[test]
fn put_get_contains_roundtrip() {
    let store = CasStore::open(&scratch("roundtrip")).expect("store opens");
    let key = key_for(Domain::Scan, "roundtrip");
    assert!(!store.contains(&key), "fresh store misses the key");

    store.put(&key, b"stored payload", 42).expect("put");
    assert!(store.contains(&key));
    assert_eq!(
        store.get(&key).expect("get"),
        Get::Hit(b"stored payload".to_vec())
    );

    let meta = store.meta(&key).expect("meta");
    assert_eq!(meta.domain, "scan");
    assert_eq!(meta.cost_ms, 42);
}

#[test]
fn put_is_idempotent_for_identical_bytes() {
    let store = CasStore::open(&scratch("idempotent")).expect("store opens");
    let key = key_for(Domain::Bundle, "idempotent");
    store.put(&key, b"same bytes", 1).expect("first put");
    store
        .put(&key, b"same bytes", 2)
        .expect("second put is idempotent");
    assert_eq!(
        store.get(&key).expect("get"),
        Get::Hit(b"same bytes".to_vec())
    );
}

#[test]
fn put_same_key_different_bytes_is_an_hbr_0105_diagnostic() {
    let store = CasStore::open(&scratch("mismatch")).expect("store opens");
    let key = key_for(Domain::Clang, "mismatch");
    store.put(&key, b"first generation", 1).expect("first put");
    let error = store
        .put(&key, b"second generation", 1)
        .expect_err("one key maps to exactly one content");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0105");
}

#[test]
fn store_layout_is_cas_v1_bucketed_by_two_hex_chars() {
    // §5.2: "<cache>/cas/v1/<hash[0..2]>/<hash>` blobs + `<hash>.meta`".
    let cache = scratch("layout");
    let store = CasStore::open(&cache).expect("store opens");
    let key = key_for(Domain::Module, "layout");
    store.put(&key, b"layout bytes", 7).expect("put");

    let digest = key.digest_hex();
    let blob = cache.join("cas/v1").join(&digest[0..2]).join(digest);
    assert!(blob.is_file(), "blob at {}", blob.display());
    let meta = cache
        .join("cas/v1")
        .join(&digest[0..2])
        .join(format!("{digest}.meta"));
    assert!(meta.is_file(), "meta sidecar at {}", meta.display());

    let meta_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&meta).expect("meta readable"))
            .expect("meta is JSON");
    assert_eq!(meta_json["domain"], "module");
    assert_eq!(meta_json["cost_ms"], 7);
    assert!(meta_json["created_at"].is_u64(), "created_at is present");
    assert_eq!(store.root(), cache.join("cas/v1"));
}

#[test]
fn clone_out_materializes_the_blob_bytes() {
    let store = CasStore::open(&scratch("clone")).expect("store opens");
    let key = key_for(Domain::Resource, "clone");
    store.put(&key, b"resource bytes", 3).expect("put");
    let dst = scratch("clone-dst").join("out.bin");

    let mechanism = store
        .clone_out(&key, &dst, &FileCopy::new())
        .expect("clone out");
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"resource bytes");
    assert!(
        mechanism == CopyMechanism::Reflink || mechanism == CopyMechanism::Fallback,
        "materialization uses one of the two defined mechanisms"
    );
}

#[test]
fn clone_out_prefers_reflink_and_falls_back_to_copy() {
    // §5.2: "Materialization prefers reflink (`cp -c`), falls back to copy."
    // Faked probe (HM-05 A1/A2 pattern): a reflink-capable probe routes
    // through the recording in-process clone; a reflink-less probe takes
    // the std::fs::copy fallback and never clones.
    let store = CasStore::open(&scratch("clone-reflink")).expect("store opens");
    let key = key_for(Domain::Resource, "reflink");
    store.put(&key, b"reflink payload", 0).expect("put");
    let expected_src = store
        .root()
        .join(&key.digest_hex()[0..2])
        .join(key.digest_hex());

    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&calls);
    let file_copy = FileCopy::custom(
        Arc::new(|_dev: u64, _scratch: &std::path::Path| hbr_fs::VolumeCaps {
            reflink: true,
            case_sensitive: true,
        }),
        Arc::new(move |src: &std::path::Path, dst: &std::path::Path| {
            recorder.lock().expect("recorder lock").push(format!(
                "clone {} {}",
                src.display(),
                dst.display()
            ));
            Ok(())
        }),
    );
    let dst = scratch("clone-reflink-dst").join("reflink.bin");
    let mechanism = store
        .clone_out(&key, &dst, &file_copy)
        .expect("clone out via reflink");
    assert_eq!(mechanism, CopyMechanism::Reflink);
    assert_eq!(
        *calls.lock().expect("calls lock"),
        vec![format!(
            "clone {} {}",
            expected_src.display(),
            dst.display()
        )],
        "the in-process clone received exactly the blob and destination paths"
    );

    // Fallback: probe says no reflink → std::fs::copy materializes the
    // bytes, the clone never runs.
    let calls_fallback: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder_fallback = Arc::clone(&calls_fallback);
    let file_copy = FileCopy::custom(
        Arc::new(|_dev: u64, _scratch: &std::path::Path| hbr_fs::VolumeCaps {
            reflink: false,
            case_sensitive: true,
        }),
        Arc::new(move |_src: &std::path::Path, _dst: &std::path::Path| {
            recorder_fallback
                .lock()
                .expect("recorder lock")
                .push("clone ran".to_owned());
            Ok(())
        }),
    );
    let dst = scratch("clone-fallback-dst").join("fallback.bin");
    let mechanism = store
        .clone_out(&key, &dst, &file_copy)
        .expect("clone out via fallback");
    assert_eq!(mechanism, CopyMechanism::Fallback);
    assert_eq!(std::fs::read(&dst).expect("dst read"), b"reflink payload");
    assert!(
        calls_fallback.lock().expect("calls lock").is_empty(),
        "the clone was never invoked on the fallback path"
    );
}

#[test]
fn clone_out_missing_blob_is_an_hbr_0104_diagnostic() {
    let store = CasStore::open(&scratch("clone-missing")).expect("store opens");
    let key = key_for(Domain::Clang, "missing-clone");
    let dst = scratch("clone-missing-dst").join("out.bin");
    let error = store
        .clone_out(&key, &dst, &FileCopy::new())
        .expect_err("nothing to materialize");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0104");
}
