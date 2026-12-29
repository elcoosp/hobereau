//! HM-118 fuzz target: the CAS pack record scanner and index rebuild
//! (`hbr_cas::PackStore::open`).
//!
//! The input lands as a `pack-000001.pack` data segment under a fresh
//! temporary cache dir; `PackStore::open` then walks the real recovery
//! path (manifest read, record scan, torn-tail truncation, index build) —
//! the scanner's own CRC and bound checks are the exercised surface.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(cache) = tempfile::tempdir() else {
        return;
    };
    let root = cache.path().join("pack").join("v1");
    if std::fs::create_dir_all(&root).is_err() {
        return;
    }
    if std::fs::write(root.join("pack-000001.pack"), data).is_err() {
        return;
    }
    let _ = hbr_cas::PackStore::open(cache.path());

    // Exercise the append + read path over a fresh store: a payload at or
    // above the compression threshold rides the bounded zstd decode on
    // `get` (HM-123 bounded reader).
    let Ok(store_dir) = tempfile::tempdir() else {
        return;
    };
    let Ok(mut store) = hbr_cas::PackStore::open(store_dir.path()) else {
        return;
    };
    let digest = hbr_cas::Digest::of_bytes(data);
    if store.append(&[(&digest, data)]).is_ok() {
        let _ = store.get(&digest);
    }
});
