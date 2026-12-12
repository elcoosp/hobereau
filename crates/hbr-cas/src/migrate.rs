//! The loose-store migration (HM-63 A2): the v1 loose store
//! (`<cache>/cas/v1/<2-hex>/<64-hex>` blob files, both the action-key and
//! the content family) migrates into the pack store with digest-verified
//! equivalence.
//!
//! The two blob families share the one layout but differ in what their
//! file name means: content blobs (`put_content`) carry no `.meta` sidecar
//! and are named by their own BLAKE3 digest; action-key blobs (put) carry
//! a `.meta` sidecar and are named by the action-key digest (the digest
//! of the key preimage, not of the bytes). The migration keys every pack
//! entry by the file-name digest — the loose store's identity — and
//! verifies equivalence by reading each appended digest back through the
//! pack and comparing byte-for-byte with the loose bytes. For the content
//! family the name-vs-content hash agreement is additionally checked (a
//! blob whose bytes do not hash to its name is reported and left exactly
//! where it was — the migration never guesses); the action-key family has
//! no content-hash claim to check, so its equivalence is the pack
//! read-back itself. Quarantined blobs are not migrated.
//!
//! The migration is idempotent: an interrupted run leaves some blobs in
//! both stores (harmless — the pack's re-append is digest-idempotent),
//! and a re-run verifies and clears the leftovers. After a complete
//! migration the loose store is empty; readers that only consult the
//! loose store miss — the pack store is the new read path.

use std::path::Path;

use hbr_fs::Digest;

use crate::error::{CasResult, io_read};
use crate::pack::PackStore;
use crate::store::{CasStore, Get};

/// The aggregate result of one migration run (HM-63 A2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MigrateReport {
    /// Loose blob files examined (verified-or-corrupt).
    pub scanned: usize,
    /// Blobs appended to the pack (an interrupted-run leftover counts —
    /// the append is idempotent).
    pub migrated: usize,
    /// Blobs re-read through the pack and compared byte-for-byte.
    pub verified: usize,
    /// Blobs whose bytes do not hash to their file name — never migrated,
    /// never removed.
    pub corrupt: usize,
    /// Verified blobs whose loose files could not be removed (the pack
    /// still holds them; removal is retried by the next run).
    pub left_in_place: usize,
    /// Loose bytes reclaimed by removing verified blobs.
    pub bytes_reclaimed: u64,
}

/// Migrates the v1 loose store under `cache_dir` into the pack store,
/// digest-verified (HM-63 A2).
///
/// # Errors
///
/// [`crate::CasError::Write`] (`HBR-0103`) when the stores cannot be
/// opened or a pack append fails; [`crate::CasError::Read`]
/// (`HBR-0104`) when a loose blob or a pack verification read fails.
pub fn migrate_loose_to_packs(cache_dir: &Path) -> CasResult<MigrateReport> {
    let loose = CasStore::open(cache_dir)?;
    let mut pack = PackStore::open(cache_dir)?;
    let mut report = MigrateReport::default();
    for path in loose_blob_files(&loose)? {
        let bytes = std::fs::read(&path).map_err(|e| io_read(&path, e))?;
        report.scanned += 1;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        // The file-name digest is the loose store's identity for BOTH
        // families (content blobs name their content; action-key blobs
        // name their key preimage).
        let Some(identity) = decode_hex_digest(name) else {
            report.corrupt += 1;
            continue;
        };
        let has_meta = meta_sidecar(&path).is_file();
        if !has_meta && name != Digest::of_bytes(&bytes).to_hex() {
            // Content family: the name claims to be the content digest.
            // A blob whose bytes do not hash to its name cannot be
            // verified — never migrated, never removed.
            report.corrupt += 1;
            continue;
        }
        pack.append(&[(&identity, bytes.as_slice())])?;
        report.migrated += 1;
        // Digest-verified equivalence: the pack must read back exactly
        // the loose bytes under the same identity before the loose copy
        // is removed.
        match pack.get(&identity)? {
            Get::Hit(stored) if stored == bytes => {
                report.verified += 1;
            }
            _ => {
                return Err(io_read(
                    &path,
                    std::io::Error::other(
                        "the pack does not read back the migrated blob byte-for-byte",
                    ),
                ));
            }
        }
        let meta_len = meta_bytes(&path);
        let blob_len = u64::try_from(bytes.len()).unwrap_or(0);
        let meta_path = meta_sidecar(&path);
        if std::fs::remove_file(&path).is_ok() {
            report.bytes_reclaimed += blob_len + meta_len;
            // The observational sidecar goes with its blob (best-effort).
            let _ = std::fs::remove_file(&meta_path);
        } else {
            report.left_in_place += 1;
        }
    }
    Ok(report)
}

/// The loose blob files under the store root: files named by a 64-hex
/// digest inside the 2-hex buckets, sorted (all iteration is sorted,
/// C.3). `.meta` sidecars and the quarantine directory are not blobs.
fn loose_blob_files(loose: &CasStore) -> CasResult<Vec<std::path::PathBuf>> {
    let mut files = Vec::new();
    let root = loose.root();
    let buckets = std::fs::read_dir(root).map_err(|e| io_read(root, e))?;
    for bucket in buckets.flatten() {
        let path = bucket.path();
        if !path.is_dir() {
            continue; // stray files are not the blob layout
        }
        if path.file_name().and_then(|n| n.to_str()) == Some("quarantine") {
            continue; // quarantined blobs are not migrated
        }
        let entries = std::fs::read_dir(&path).map_err(|e| io_read(&path, e))?;
        for entry in entries.flatten() {
            let file = entry.path();
            if file.is_file()
                && file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| {
                        name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
                    })
            {
                files.push(file);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Decodes 64 lowercase hex characters into a [`Digest`].
fn decode_hex_digest(hex: &str) -> Option<Digest> {
    if hex.len() != 64 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        let high = u8::from_str_radix(&hex[(2 * i)..=(2 * i)], 16).ok()?;
        let low = u8::from_str_radix(&hex[(2 * i + 1)..=(2 * i + 1)], 16).ok()?;
        *byte = (high << 4) | low;
    }
    Some(Digest::from_raw(bytes))
}

/// The `.meta` sidecar path for a loose blob file.
fn meta_sidecar(blob: &Path) -> std::path::PathBuf {
    let mut name = blob
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    name.push_str(".meta");
    blob.with_file_name(name)
}

/// The `.meta` sidecar's size (0 when absent).
fn meta_bytes(blob: &Path) -> u64 {
    std::fs::metadata(meta_sidecar(blob)).map_or(0, |m| m.len())
}
