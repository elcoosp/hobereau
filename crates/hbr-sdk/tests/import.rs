//! The HM-101 A1 pin tests: the sdk import exercises the real container
//! grammar (xar + pbzx + cpio) over fixture archives built by
//! `hbr_fixtures::xip` — the same encoders real tooling uses (xz for the
//! pbzx chunks, zlib for the xar TOC), so the decoders run round-trip,
//! never against a mock stream.

use std::io::Write as _;

use hbr_fixtures::xip::{XipEntry, cpio, iphoneos_sdk_tree, pbzx, write_sdk_xip, xip};
use hbr_sdk::error::SdkError;
use hbr_sdk::{IMPORT_SCHEMA, import_archive};

/// HM-101 A1: "sdk import from a fixture archive extracts into a
/// fingerprinted directory and no export command exists."
///
/// The import extracts the real container grammar into a directory named
/// by the archive's content digest, and a second import reuses it.
#[test]
fn sdk_import_extracts_into_a_fingerprinted_directory() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");

    let archive = write_sdk_xip(source.path(), &iphoneos_sdk_tree());
    let report = import_archive(&archive, cache.path()).expect("the import succeeds");

    // The destination directory IS the fingerprint: the archive digest.
    let expected = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    assert_eq!(
        report.archive_digest, expected,
        "the report names the digest"
    );
    assert_eq!(
        report.destination, expected,
        "the directory name is the digest"
    );
    let destination = cache.path().join(&expected);
    assert!(destination.is_dir(), "the fingerprinted directory exists");

    // The tree landed under the digest: the plist byte-identical, the
    // symlink a symlink, the report counts honest.
    let plist = destination.join("iPhoneOS.sdk/SDKSettings.plist");
    assert_eq!(
        std::fs::read(&plist).expect("the plist reads"),
        b"<?xml version=\"1.0\"?><plist><dict>\
          <key>Version</key><string>26.4</string>\
          </dict></plist>",
        "the extracted file is byte-identical"
    );
    let link = destination.join("iPhoneOS.sdk/usr/lib/libinternal.dylib");
    let link_metadata = std::fs::symlink_metadata(&link).expect("the symlink exists");
    assert!(
        link_metadata.file_type().is_symlink(),
        "the archive's symlink extracted as a symlink"
    );
    assert_eq!(report.files, 2, "two regular files extracted");
    assert_eq!(report.directories, 1, "one directory extracted");
    assert_eq!(report.symlinks, 1, "one symlink extracted");
    assert_eq!(report.top_level, vec!["iPhoneOS.sdk".to_owned()]);
    assert!(!report.reused, "the first import is a fresh extraction");
    assert_eq!(
        report.archive_bytes,
        std::fs::metadata(&archive)
            .expect("the metadata reads")
            .len()
    );

    // The marker is present and schema-versioned.
    let marker = destination.join("hobereau-sdk-import.json");
    let marker_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(marker).expect("the marker reads"))
            .expect("the marker parses");
    assert_eq!(marker_json["schema"], IMPORT_SCHEMA);

    // A second import of the SAME archive is a no-op reuse.
    let again = import_archive(&archive, cache.path()).expect("the re-import succeeds");
    assert!(
        again.reused,
        "the re-import reuses the fingerprinted directory"
    );
    assert_eq!(again.destination, expected);
    assert_eq!(again.files, report.files, "the reuse re-records the report");

    // A different archive lands in a different fingerprinted directory.
    let other_tree = vec![XipEntry::dir("./Other.sdk")];
    let other = write_sdk_xip(source.path(), &other_tree);
    let other_report = import_archive(&other, cache.path()).expect("the other import succeeds");
    assert_ne!(
        other_report.destination, expected,
        "distinct archives fingerprint to distinct directories"
    );
}

/// The negative half of A1: the crate exposes no export surface. The
/// pinned public module set is the import grammar only; the CLI-level
/// refusal of an `sdk export` argv rides the hbr-cli suite.
#[test]
fn no_export_surface_exists() {
    let lib = std::fs::read_to_string(format!("{}/src/lib.rs", env!("CARGO_MANIFEST_DIR")))
        .expect("lib.rs reads");
    for line in lib.lines().filter(|line| line.starts_with("pub use")) {
        assert!(
            !line.to_lowercase().contains("export"),
            "an export surface appeared in the public API: {line}"
        );
    }
}

/// A sha1-checksummed archive (Apple's own XIP checksum style) verifies
/// and lands.
#[test]
fn sha1_checksummed_archive_verifies() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let payload = cpio(&iphoneos_sdk_tree());
    let archive = source.path().join("fixture-sha1.xip");
    std::fs::write(&archive, xip(&pbzx(&[&payload]), "sha1")).expect("the fixture writes");
    let report = import_archive(&archive, cache.path()).expect("the sha1 import succeeds");
    assert_eq!(report.files, 2, "the tree extracted");
}

/// A stored checksum that does not match the payload bytes refuses the
/// archive before any extraction (`HBR-2601`).
#[test]
fn checksum_mismatch_refuses_the_archive() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let payload = cpio(&iphoneos_sdk_tree());
    let mut bytes = xip(&pbzx(&[&payload]), "sha256");
    // Flip one payload byte in the heap: the TOC checksum no longer
    // matches the stored bytes.
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    let archive = source.path().join("fixture-tampered.xip");
    std::fs::write(&archive, &bytes).expect("the fixture writes");
    let error = import_archive(&archive, cache.path()).expect_err("the tampered archive refuses");
    assert!(
        matches!(error, SdkError::XarMalformed { .. }),
        "the checksum mismatch is an xar refusal: {error:?}"
    );
    assert!(
        error.diagnostic().message().contains("checksum"),
        "the diagnostic names the checksum: {}",
        error.diagnostic().message()
    );
}

/// A file without the xar magic is refused as not-an-Apple-archive
/// (`HBR-2605`), and so is an xar with no payload entry.
#[test]
fn non_xar_and_payloadless_inputs_refuse() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");

    let not_xar = source.path().join("archive.zip");
    std::fs::write(&not_xar, b"PK\x03\x04 this is a zip archive").expect("the fixture writes");
    let error = import_archive(&not_xar, cache.path()).expect_err("a zip refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "a non-xar input is an import refusal: {error:?}"
    );

    // A valid xar whose TOC names no payload entry.
    let toc = "<xar><toc><file id=\"1\"><name>header.xml</name><type>file</type>\
               <data><offset>0</offset><length>4</length><size>4</size></data></file></toc></xar>";
    let mut toc_zlib = Vec::new();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut toc_zlib, flate2::Compression::default());
    encoder
        .write_all(toc.as_bytes())
        .expect("the TOC compresses");
    encoder.finish().expect("the TOC finishes");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"xar!");
    bytes.extend_from_slice(&28u16.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&(toc_zlib.len() as u64).to_be_bytes());
    bytes.extend_from_slice(&(toc.len() as u64).to_be_bytes());
    bytes.extend_from_slice(&2u32.to_be_bytes());
    bytes.extend_from_slice(&toc_zlib);
    bytes.extend_from_slice(b"JUNK");
    let payloadless = source.path().join("payloadless.xip");
    std::fs::write(&payloadless, &bytes).expect("the fixture writes");
    let error = import_archive(&payloadless, cache.path()).expect_err("a payloadless xar refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the missing payload entry is an import refusal: {error:?}"
    );
}

/// A corrupt pbzx chunk refuses with `HBR-2603` and leaves no staging
/// tree behind (the no-partial-extraction contract).
#[test]
fn corrupt_pbzx_chunk_refuses_and_cleans_up() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let payload = cpio(&iphoneos_sdk_tree());
    // The `md5` checksum style is recorded by the TOC but not verifiable
    // by the importer, so the corruption below reaches the pbzx decoder
    // instead of tripping the checksum gate first.
    let mut bytes = xip(&pbzx(&[&payload]), "md5");
    // Flip a byte inside the first chunk's xz stream: the chunk header
    // still names the right lengths, the stream no longer inflates.
    let magic_pos = bytes
        .windows(4)
        .position(|window| window == b"pbzx")
        .expect("the fixture payload carries the pbzx magic");
    bytes[magic_pos + 16] ^= 0xff;
    let archive = source.path().join("fixture-corrupt.xip");
    std::fs::write(&archive, &bytes).expect("the fixture writes");
    let error = import_archive(&archive, cache.path()).expect_err("the corrupt chunk refuses");
    assert!(
        matches!(error, SdkError::PayloadCorrupt { .. }),
        "a failing chunk is a payload refusal: {error:?}"
    );
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    assert!(
        !cache.path().join(&digest).exists(),
        "no fingerprinted directory was created"
    );
    assert!(
        !cache.path().join(format!(".staging-{digest}")).exists(),
        "the staging tree was cleaned up"
    );
}

/// A multi-chunk pbzx payload decodes chunk-by-chunk: the second chunk
/// is a legal empty stream that adds nothing to the tree.
#[test]
fn multi_chunk_pbzx_payload_extracts() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let payload = cpio(&iphoneos_sdk_tree());
    let archive = source.path().join("fixture-two-chunks.xip");
    std::fs::write(&archive, xip(&pbzx(&[&payload, b""]), "sha256")).expect("the fixture writes");
    let report = import_archive(&archive, cache.path()).expect("the two-chunk import succeeds");
    assert_eq!(
        report.payload_bytes,
        payload.len() as u64,
        "only the tree chunk's bytes count as payload"
    );
    assert_eq!(
        report.files, 2,
        "the tree extracted across the chunk boundary"
    );
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    let plist = cache
        .path()
        .join(digest)
        .join("iPhoneOS.sdk/SDKSettings.plist");
    assert!(plist.is_file(), "the extracted tree is intact");
}

/// A cpio entry path escaping the tree (`..`) is refused: the importer
/// never writes outside the staging tree.
#[test]
fn path_escape_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::file("../escape.txt", b"nope"),
    ];
    let payload = cpio(&tree);
    let archive = source.path().join("fixture-escape.xip");
    std::fs::write(&archive, xip(&pbzx(&[&payload]), "sha256")).expect("the fixture writes");
    let error = import_archive(&archive, cache.path()).expect_err("the escape refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the parent-directory path is an import refusal: {error:?}"
    );
}

/// The cpio reader alone: entries decode in order, the trailer ends the
/// stream, and each kind carries the right body.
#[test]
fn cpio_reader_walks_entries_in_order() {
    let payload = cpio(&iphoneos_sdk_tree());
    let mut reader = hbr_sdk::CpioReader::new(std::io::Cursor::new(payload));
    let mut paths = Vec::new();
    while let Some(entry) = reader.next_entry().expect("the entries decode") {
        paths.push(entry.path.clone());
        match entry.kind() {
            hbr_sdk::CpioKind::File => {
                assert!(!entry.data.is_empty(), "a file entry carries bytes");
            }
            hbr_sdk::CpioKind::Directory => {
                assert!(entry.data.is_empty(), "a directory carries none");
            }
            hbr_sdk::CpioKind::Symlink => {
                assert_eq!(entry.data, b"libSystem.tbd", "the target rides");
            }
            hbr_sdk::CpioKind::Other => panic!("the fixture carries no exotic entries"),
        }
    }
    assert_eq!(
        paths,
        vec![
            "./iPhoneOS.sdk",
            "./iPhoneOS.sdk/SDKSettings.plist",
            "./iPhoneOS.sdk/usr/lib/libSystem.tbd",
            "./iPhoneOS.sdk/usr/lib/libinternal.dylib",
        ],
        "the entries decode in archive order"
    );
}

/// A truncated cpio body (the header claims more than the stream holds)
/// refuses with `HBR-2604`.
#[test]
fn truncated_cpio_body_refuses() {
    let full = cpio(&iphoneos_sdk_tree());
    let truncated = full[..full.len() / 2].to_vec();
    let mut reader = hbr_sdk::CpioReader::new(std::io::Cursor::new(truncated));
    let mut failure = None;
    while failure.is_none() {
        match reader.next_entry() {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(error) => failure = Some(error),
        }
    }
    let error = failure.expect("the truncated stream refuses");
    assert!(
        matches!(error, SdkError::CpioMalformed { .. }),
        "the truncation is a cpio refusal: {error:?}"
    );
}

/// An entry stored with an exotic mode (a fifo) is recorded as skipped,
/// never written silently.
#[test]
fn exotic_entries_are_recorded_not_written() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry {
            path: "./iPhoneOS.sdk/.fifo".to_owned(),
            mode: 0o010_644, // S_IFIFO
            data: Vec::new(),
        },
        XipEntry::file("./iPhoneOS.sdk/SDKSettings.plist", b"<plist/>"),
    ];
    let payload = cpio(&tree);
    let archive = source.path().join("fixture-fifo.xip");
    std::fs::write(&archive, xip(&pbzx(&[&payload]), "sha256")).expect("the fixture writes");
    let report = import_archive(&archive, cache.path()).expect("the import succeeds");
    assert_eq!(report.skipped, vec!["./iPhoneOS.sdk/.fifo".to_owned()]);
    assert_eq!(report.files, 1, "the regular file extracted");
}

/// HM-101 A4: "A go/no-go ADR with the supported (Swift, SDK) matrix is
/// recorded before implementation." The ADR exists, names a go decision,
/// and carries the matrix the pair check consults (HBR-2606).
#[test]
fn the_go_no_go_adr_records_the_matrix() {
    let adr = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/adr/0031-linux-sdk-go-no-go.md"
    ))
    .expect("the ADR-0031 file exists");
    assert!(adr.contains("## Decision"), "the ADR names a decision");
    assert!(adr.contains("**GO**"), "the decision is go");
    assert!(
        adr.contains("Supported (Swift, SDK) matrix"),
        "the ADR carries the matrix section"
    );
    assert!(
        adr.contains("T4-required"),
        "the matrix tiers the rows the hardware lane must verify"
    );
    assert!(
        adr.contains("No SDK bundling or distribution"),
        "the FENCE line rides the ADR's evidence section"
    );
}
