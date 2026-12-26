//! HM-101 fail-closed coverage for the `hbr-sdk` import pipeline: every
//! refusal path the A1 pin promises ("sdk import from a fixture archive
//! extracts into a fingerprinted directory and no export command exists")
//! must fail with the typed `HBR-26xx` diagnostic, never extract a partial
//! tree and never touch a path outside the staging root.

use std::io::Write as _;

use hbr_fixtures::xip::{XipEntry, cpio, iphoneos_sdk_tree, pbzx, write_sdk_xip};
use hbr_sdk::error::SdkError;
use hbr_sdk::{XarArchive, import_archive};

/// Builds a fixture xar around a hand-written TOC body with `heap` as the
/// payload bytes: the header is the same 28-byte shape the fixture
/// builder writes, the TOC is zlib-compressed XML.
fn xar_with_toc(toc_body: &str, heap: &[u8]) -> Vec<u8> {
    let toc = format!("<xar><toc>{toc_body}</toc></xar>");
    let mut toc_zlib = Vec::new();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut toc_zlib, flate2::Compression::default());
    encoder
        .write_all(toc.as_bytes())
        .expect("the TOC compresses");
    encoder.finish().expect("the TOC finishes");
    let mut out = Vec::new();
    out.extend_from_slice(b"xar!");
    out.extend_from_slice(&28u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(toc_zlib.len() as u64).to_be_bytes());
    out.extend_from_slice(&(toc.len() as u64).to_be_bytes());
    out.extend_from_slice(&2u32.to_be_bytes());
    out.extend_from_slice(&toc_zlib);
    out.extend_from_slice(heap);
    out
}

/// A missing archive file is refused before any decode (`HBR-2605`).
#[test]
fn a_missing_archive_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let missing = cache.path().join("does-not-exist.xip");
    let error = import_archive(&missing, cache.path()).expect_err("the missing archive refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the missing archive is an import refusal: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2605");
    assert!(
        !cache.path().join(".staging-nothing").exists(),
        "no staging tree was created"
    );
}

/// A cache root the process cannot write refuses with the extraction
/// diagnostic (`HBR-2607`) and leaves no partial tree.
#[cfg(unix)]
#[test]
fn an_unwritable_cache_root_refuses() {
    use std::os::unix::fs::PermissionsExt as _;

    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let readonly = cache.path().join("readonly");
    std::fs::create_dir(&readonly).expect("the read-only dir creates");
    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o500))
        .expect("the mode is set");

    let error = import_archive(&archive, &readonly).expect_err("the unwritable root refuses");
    assert!(
        matches!(error, SdkError::ExtractFailed { .. }),
        "the unwritable cache root is an extraction failure: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2607");

    std::fs::set_permissions(&readonly, std::fs::Permissions::from_mode(0o755))
        .expect("the mode is restored");
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    assert!(
        !readonly.join(&digest).exists(),
        "no fingerprinted directory was left behind"
    );
}

/// A cache root that is a regular file refuses with `HBR-2607` (the
/// staging directory cannot be created under it).
#[test]
fn a_cache_root_that_is_a_file_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let file_root = cache.path().join("not-a-directory");
    std::fs::write(&file_root, b"file").expect("the file root writes");

    let error = import_archive(&archive, &file_root).expect_err("the file root refuses");
    assert!(
        matches!(error, SdkError::ExtractFailed { .. }),
        "the file cache root is an extraction failure: {error:?}"
    );
}

/// A fingerprinted directory that exists without an import marker is
/// foreign content: the importer refuses to touch it (`HBR-2605`).
#[test]
fn a_destination_without_a_marker_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    std::fs::create_dir_all(cache.path().join(&digest)).expect("the foreign dir creates");

    let error = import_archive(&archive, cache.path()).expect_err("the foreign dir refuses");
    match &error {
        SdkError::ImportRefused { detail } => {
            assert!(
                detail.contains("without an import marker"),
                "the refusal names the missing marker: {detail}"
            );
        }
        other => panic!("expected ImportRefused, got {other:?}"),
    }
}

/// A marker with a foreign schema fails closed (`HBR-2607`) instead of
/// being parsed as an import record.
#[test]
fn a_foreign_schema_marker_fails_closed() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let report = import_archive(&archive, cache.path()).expect("the first import succeeds");
    let marker = cache
        .path()
        .join(&report.destination)
        .join("hobereau-sdk-import.json");
    std::fs::write(&marker, br#"{"schema":"sdk-import-v999"}"#).expect("the marker writes");

    let error = import_archive(&archive, cache.path()).expect_err("the foreign schema refuses");
    assert!(
        matches!(error, SdkError::ExtractFailed { .. }),
        "the foreign schema is an extraction failure: {error:?}"
    );
}

/// A malformed marker (not JSON) fails closed with `HBR-2607`.
#[test]
fn a_malformed_marker_fails_closed() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let report = import_archive(&archive, cache.path()).expect("the first import succeeds");
    let marker = cache
        .path()
        .join(&report.destination)
        .join("hobereau-sdk-import.json");
    std::fs::write(&marker, b"not json at all").expect("the marker writes");

    let error = import_archive(&archive, cache.path()).expect_err("the malformed marker refuses");
    assert!(
        matches!(error, SdkError::ExtractFailed { .. }),
        "the malformed marker is an extraction failure: {error:?}"
    );
}

/// A marker that misses a report field fails closed with `HBR-2607`.
#[test]
fn a_marker_missing_a_field_fails_closed() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let report = import_archive(&archive, cache.path()).expect("the first import succeeds");
    let marker = cache
        .path()
        .join(&report.destination)
        .join("hobereau-sdk-import.json");
    std::fs::write(&marker, br#"{"schema":"sdk-import-v1"}"#).expect("the marker writes");

    let error = import_archive(&archive, cache.path()).expect_err("the partial marker refuses");
    match &error {
        SdkError::ExtractFailed { detail } => {
            assert!(
                detail.contains("misses the"),
                "the refusal names the missing field: {detail}"
            );
        }
        other => panic!("expected ExtractFailed, got {other:?}"),
    }
}

/// An absolute cpio entry path is a zip-slip shape: refused before
/// anything is written (`HBR-2605`).
#[test]
fn an_absolute_cpio_path_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::file("/etc/evil.txt", b"nope"),
    ];
    let payload = pbzx(&[&cpio(&tree)]);
    let archive = source.path().join("fixture-absolute.xip");
    std::fs::write(
        &archive,
        xar_with_toc(&payload_toc(payload.len()), &payload),
    )
    .expect("the fixture writes");
    let error = import_archive(&archive, cache.path()).expect_err("the absolute path refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the absolute cpio path is an import refusal: {error:?}"
    );
}

/// A cpio entry whose name normalizes to nothing (`./`) is refused: the
/// archive names no extractable entry.
#[test]
fn an_empty_entry_path_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![XipEntry::dir("./")];
    let payload = pbzx(&[&cpio(&tree)]);
    let archive = source.path().join("fixture-empty-name.xip");
    std::fs::write(
        &archive,
        xar_with_toc(&payload_toc(payload.len()), &payload),
    )
    .expect("the fixture writes");
    let error = import_archive(&archive, cache.path()).expect_err("the empty path refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the empty entry path is an import refusal: {error:?}"
    );
}

/// The payload entry's `<data><encoding style="application/x-gzip">`
/// attribute is not the raw pbzx grammar: refused with `HBR-2602` before
/// any extraction.
#[test]
fn a_gzip_encoded_payload_entry_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let payload = pbzx(&[&cpio(&iphoneos_sdk_tree())]);
    let toc = format!(
        "<file id=\"1\"><name>payload</name><type>file</type><data>\
         <archived-checksum style=\"md5\"></archived-checksum>\
         <encoding style=\"application/x-gzip\"/>\
         <offset>0</offset><length>{}</length><size>{}</size>\
         </data></file>",
        payload.len(),
        payload.len()
    );
    let archive = source.path().join("fixture-gzip.xip");
    std::fs::write(&archive, xar_with_toc(&toc, &payload)).expect("the fixture writes");

    let error = import_archive(&archive, cache.path()).expect_err("the gzip payload refuses");
    match &error {
        SdkError::PayloadEncodingUnknown { encoding } => {
            assert_eq!(encoding, "application/x-gzip");
        }
        other => panic!("expected PayloadEncodingUnknown, got {other:?}"),
    }
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2602");
}

/// A real `Xcode.xip` names its payload entry `Content` (the pbzx stream
/// the importer decodes). The importer accepts that spelling as well as
/// the fixture grammar's `payload`.
#[test]
fn a_content_named_payload_entry_imports() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let payload = pbzx(&[&cpio(&iphoneos_sdk_tree())]);
    let toc = format!(
        "<file id=\"1\"><name>Content</name><type>file</type><data>\
         <archived-checksum style=\"md5\"></archived-checksum>\
         <encoding style=\"application/octet-stream\"/>\
         <offset>0</offset><length>{}</length><size>{}</size>\
         </data></file>",
        payload.len(),
        payload.len()
    );
    let archive = source.path().join("fixture-content.xip");
    std::fs::write(&archive, xar_with_toc(&toc, &payload)).expect("the fixture writes");

    let report = import_archive(&archive, cache.path()).expect("the Content entry imports");
    assert_eq!(report.files, 2, "the SDK tree extracted from Content");
    assert_eq!(report.top_level, vec!["iPhoneOS.sdk".to_owned()]);
}

/// A file smaller than the xar header is refused as not-an-archive
/// (`HBR-2605`).
#[test]
fn a_file_smaller_than_the_xar_header_refuses() {
    let dir = tempfile::tempdir().expect("the scratch dir creates");
    let tiny = dir.path().join("tiny.xip");
    std::fs::write(&tiny, b"xar!").expect("the tiny file writes");
    let error = XarArchive::open(&tiny).expect_err("the tiny file refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the tiny file is an import refusal: {error:?}"
    );
}

/// A header whose TOC length is out of range refuses with `HBR-2601`.
#[test]
fn a_header_with_an_out_of_range_toc_refuses() {
    let dir = tempfile::tempdir().expect("the scratch dir creates");
    let bad = dir.path().join("bad-toc.xip");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"xar!");
    bytes.extend_from_slice(&28u16.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&0u64.to_be_bytes());
    bytes.extend_from_slice(&0u64.to_be_bytes());
    bytes.extend_from_slice(&2u32.to_be_bytes());
    std::fs::write(&bad, &bytes).expect("the bad header writes");
    let error = XarArchive::open(&bad).expect_err("the empty TOC length refuses");
    assert!(
        matches!(error, SdkError::XarMalformed { .. }),
        "the out-of-range TOC is a xar refusal: {error:?}"
    );
}

/// A header whose TOC extends past the end of the file refuses with
/// `HBR-2601`.
#[test]
fn a_header_pointing_past_the_file_end_refuses() {
    let dir = tempfile::tempdir().expect("the scratch dir creates");
    let bad = dir.path().join("past-end.xip");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"xar!");
    bytes.extend_from_slice(&28u16.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&10_000u64.to_be_bytes());
    bytes.extend_from_slice(&100u64.to_be_bytes());
    bytes.extend_from_slice(&2u32.to_be_bytes());
    std::fs::write(&bad, &bytes).expect("the bad header writes");
    let error = XarArchive::open(&bad).expect_err("the past-end TOC refuses");
    assert!(
        matches!(error, SdkError::XarMalformed { .. }),
        "the past-end TOC is a xar refusal: {error:?}"
    );
}

/// A directory handed in as the archive path is unreadable as an
/// archive: refused as not-an-accepted-archive (`HBR-2605`).
#[test]
fn a_directory_as_the_archive_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let archive_dir = cache.path().join("not-an-archive");
    std::fs::create_dir(&archive_dir).expect("the archive dir creates");
    let error = import_archive(&archive_dir, cache.path()).expect_err("the directory refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the directory archive is an import refusal: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2605");
}

/// An archive truncated through its heap refuses with `HBR-2601`: the
/// TOC's heap range no longer fits the file and the checksum gate reads
/// the range as outside the file.
#[test]
fn an_archive_truncated_mid_heap_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let mut bytes = std::fs::read(&archive).expect("the fixture reads");
    bytes.truncate(bytes.len() - 16);
    let truncated = source.path().join("truncated.xip");
    std::fs::write(&truncated, &bytes).expect("the truncated archive writes");
    let error = import_archive(&truncated, cache.path()).expect_err("the truncation refuses");
    assert!(
        matches!(error, SdkError::XarMalformed { .. }),
        "the truncated heap is a xar refusal: {error:?}"
    );
}

/// A tree that collides with the import marker's own name makes the
/// marker write fail (`HBR-2607`, `EISDIR`); the failed import must still
/// remove its staging tree — the no-partial-extraction contract covers
/// the finalize step, not just the decode steps.
#[test]
fn a_marker_collision_cleans_up_the_staging_tree() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::file("./iPhoneOS.sdk/SDKSettings.plist", b"<plist/>"),
        // A top-level directory named like the marker: creating the
        // marker file fails with EISDIR after the tree extracted.
        XipEntry::dir("./hobereau-sdk-import.json"),
    ];
    let archive = write_sdk_xip(source.path(), &tree);
    let error = import_archive(&archive, cache.path()).expect_err("the marker write refuses");
    assert!(
        matches!(error, SdkError::ExtractFailed { .. }),
        "the marker collision is an extraction failure: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2607");
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    assert!(
        !cache.path().join(&digest).exists(),
        "no fingerprinted directory was left behind"
    );
    assert!(
        !cache.path().join(format!(".staging-{digest}")).exists(),
        "the staging tree was cleaned up after the finalize failure"
    );
}

/// The fixture `payload` TOC body used by the path-shape fixtures.
fn payload_toc(length: usize) -> String {
    format!(
        "<file id=\"1\"><name>payload</name><type>file</type><data>\
         <archived-checksum style=\"md5\"></archived-checksum>\
         <offset>0</offset><length>{length}</length><size>{length}</size>\
         </data></file>"
    )
}
