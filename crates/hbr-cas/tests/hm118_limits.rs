//! HM-118 A2 limits tests for the CAS pack record scanner.
//!
//! A2 pin (quoted verbatim, enforced here through the real
//! `hbr_cas::PackStore::open` recovery path):
//!
// A2 "All parsers enforce ParseLimits and return a typed diagnostic when exceeded (tests)."

use hbr_cas::PackStore;

/// The bitwise CRC-32 the pack scanner compares records against.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// The record digest must be the blob's real content digest for the
/// index lookup (`contains`) to find it: the hex spelling decoded back.
fn digest_bytes(data: &[u8]) -> [u8; 32] {
    let hex = hbr_cas::Digest::of_bytes(data).to_hex();
    let mut out = [0_u8; 32];
    for (index, pair) in hex.as_bytes().chunks(2).enumerate() {
        let high = (pair[0] as char).to_digit(16).expect("hex high nibble");
        let low = (pair[1] as char).to_digit(16).expect("hex low nibble");
        out[index] = u8::try_from(high * 16 + low).expect("a hex byte");
    }
    out
}

fn one_record(data: &[u8]) -> Vec<u8> {
    let mut record = Vec::new();
    record.push(1_u8); // flags
    record.extend_from_slice(&digest_bytes(data)); // the blob's digest
    record.extend_from_slice(
        &u32::try_from(data.len())
            .expect("the blob fits u32")
            .to_be_bytes(),
    );
    record.extend_from_slice(data);
    let crc = crc32(&record);
    record.extend_from_slice(&crc.to_be_bytes());
    record
}

#[test]
fn torn_records_stop_the_scan_instead_of_panicking() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("pack").join("v1");
    std::fs::create_dir_all(&root).expect("layout");
    // A record header claiming more bytes than the segment carries (the
    // torn-tail case) plus trailing garbage.
    let mut segment = one_record(b"real");
    segment.extend_from_slice(&[9_u8; 37]); // truncated trailing record
    segment.extend_from_slice(b"garbage");
    std::fs::write(root.join("pack-000001.pack"), &segment).expect("segment");
    // The recovery path returns (the torn tail truncates away), never
    // panics; the typed CasError refusal is equally honest.
    let _ = PackStore::open(cache.path());
}

#[test]
fn a_whole_record_indexes_cleanly() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("pack").join("v1");
    std::fs::create_dir_all(&root).expect("layout");
    std::fs::write(root.join("pack-000001.pack"), one_record(b"blob")).expect("segment");
    let store = PackStore::open(cache.path()).expect("the record parses");
    assert!(
        store.contains(&hbr_cas::Digest::of_bytes(b"blob")),
        "the indexed digest is reachable"
    );
    assert_eq!(store.len(), 1, "exactly one record indexed");
}

#[test]
fn a_compressed_record_over_the_decompression_limit_refuses_typed() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("pack").join("v1");
    std::fs::create_dir_all(&root).expect("layout");
    // A zstd bomb: 64 MiB + 1 zero bytes compress to a few kilobytes, so
    // the stored record sits inside the segment cap while the inflated
    // payload crosses the decompression budget.
    let raw = vec![0_u8; 64 * 1024 * 1024 + 1];
    let stored = zstd::stream::encode_all(raw.as_slice(), 3).expect("zstd compresses");
    let mut record = Vec::new();
    record.push(1_u8); // payload is zstd-compressed
    record.extend_from_slice(&digest_bytes(&raw));
    record.extend_from_slice(
        &u32::try_from(stored.len())
            .expect("the compressed blob fits u32")
            .to_be_bytes(),
    );
    record.extend_from_slice(&stored);
    let crc = crc32(&record);
    record.extend_from_slice(&crc.to_be_bytes());
    std::fs::write(root.join("pack-000001.pack"), &record).expect("segment");
    let store = PackStore::open(cache.path()).expect("the record indexes");
    let error = store
        .get(&hbr_cas::Digest::of_bytes(&raw))
        .expect_err("the inflated payload crosses the decompression limit");
    let hbr_cas::CasError::Read { source, .. } = error else {
        panic!("expected a typed read refusal, found {error:?}");
    };
    let rendered = source.to_string();
    assert!(
        rendered.contains("parse limit"),
        "the refusal names the parse limit: {rendered}"
    );
}
