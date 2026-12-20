//! HM-123 slice b — the A2 archive-extraction hardening pins for the
//! xip/xar grammar (the hbr-sdk import pipeline).
//!
//! Plan pin, quoted verbatim from `milestones/HM-123.md`:
//!
//! > **A2** "Archive extraction rejects path traversal, absolute paths
//! > and symlink escapes (tests for zip, tar, xip, xar)."
//!
//! The fixtures are real containers built by `hbr_fixtures::xip` (the
//! same encoders real tooling uses), so every refusal below is the real
//! extraction path refusing, not a mock.

use hbr_fixtures::xip::{XipEntry, cpio, pbzx, write_sdk_xip, xip};
use hbr_sdk::error::SdkError;
use hbr_sdk::import_archive;

/// Builds a fixture archive whose payload carries `tree` and writes it
/// into `source`.
fn fixture(source: &std::path::Path, name: &str, tree: &[XipEntry]) -> std::path::PathBuf {
    let payload = cpio(tree);
    let archive = source.join(name);
    std::fs::write(&archive, xip(&pbzx(&[&payload]), "sha256")).expect("the fixture writes");
    archive
}

/// The A2 pin over the xip grammar: a symlink whose target is an
/// absolute path is a symlink escape — extraction refuses before the
/// link lands, and nothing writes outside the staging tree.
#[test]
fn a2_xip_symlink_absolute_target_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::dir("./iPhoneOS.sdk/usr"),
        XipEntry::dir("./iPhoneOS.sdk/usr/lib"),
        XipEntry::file("./iPhoneOS.sdk/usr/lib/keep.tbd", b"stay"),
        XipEntry::symlink("./iPhoneOS.sdk/usr/lib/evil.dylib", "/etc/passwd"),
    ];
    let archive = fixture(source.path(), "fixture-abs-link.xip", &tree);
    let error = import_archive(&archive, cache.path()).expect_err("the escape refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the absolute symlink target is an import refusal: {error:?}"
    );
    // Nothing landed: the staging tree never reached the cache.
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    let destination = cache.path().join(&digest);
    assert!(
        !destination.join("iPhoneOS.sdk/usr/lib/evil.dylib").exists(),
        "the escaping link never extracted"
    );
    assert!(
        std::fs::read_link(destination.join("iPhoneOS.sdk/usr/lib/evil.dylib")).is_err(),
        "no symlink outside the tree was created"
    );
}

/// The A2 pin over the xip grammar: a symlink whose target climbs out of
/// the extraction root with `..` components is the same escape shape.
#[test]
fn a2_xip_symlink_parent_target_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::dir("./iPhoneOS.sdk/usr"),
        XipEntry::dir("./iPhoneOS.sdk/usr/lib"),
        XipEntry::symlink("./iPhoneOS.sdk/usr/lib/evil.dylib", "../../../etc/passwd"),
    ];
    let archive = fixture(source.path(), "fixture-rel-link.xip", &tree);
    let error = import_archive(&archive, cache.path()).expect_err("the escape refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the climbing symlink target is an import refusal: {error:?}"
    );
}

/// The A2 pin over the xar container grammar: the container reader
/// surfaces the payload entry the same way for a bare xar (no pbzx
/// wrapper is not a shape the sdk import accepts — the xar checksum and
/// TOC grammar is what the escape lands in); here the same hostile tree
/// rides the real container into the importer and refuses.
#[test]
fn a2_xar_container_symlink_escape_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    // `write_sdk_xip` is the canonical SDK-shaped xar container builder;
    // the hostile link rides the same grammar as the absolute-target
    // shape, so the xar -> pbzx -> cpio pipeline is covered end to end.
    let tree = vec![
        XipEntry::dir("./MacOSX.sdk"),
        XipEntry::symlink("./MacOSX.sdk/abs", "/etc"),
    ];
    let archive = write_sdk_xip(source.path(), &tree);
    let error = import_archive(&archive, cache.path()).expect_err("the escape refuses");
    assert!(
        matches!(error, SdkError::ImportRefused { .. }),
        "the xar-carried escape is an import refusal: {error:?}"
    );
}

/// The A2 second-order shape: an in-tree symlinked directory (a link a
/// real packager could carry), followed by a regular file that would
/// write THROUGH it. The file lane refuses the symlinked ancestor
/// before any byte lands behind the link — real SDK trees record real
/// paths, never writes routed through links.
#[test]
fn a2_xip_write_through_symlinked_directory_refuses() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::dir("./iPhoneOS.sdk/usr"),
        XipEntry::symlink("./iPhoneOS.sdk/escape", "usr"),
        XipEntry::file("./iPhoneOS.sdk/escape/passwd", b"nope"),
    ];
    let archive = fixture(source.path(), "fixture-link-dir.xip", &tree);
    let error = import_archive(&archive, cache.path()).expect_err("the write-through refuses");
    match &error {
        SdkError::ImportRefused { detail } => {
            assert!(
                detail.contains("symlinked ancestor"),
                "the refusal names the symlinked ancestor: {detail}"
            );
        }
        other => panic!("expected ImportRefused, got {other:?}"),
    }
}

/// The positive half: a legitimate in-tree sibling symlink still
/// extracts (the SDK tree's `libinternal.dylib -> libSystem.tbd` shape),
/// so the hardening never over-refuses real SDK content.
#[test]
fn a2_xip_sibling_symlink_still_extracts() {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source = tempfile::tempdir().expect("the source dir creates");
    let tree = vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::dir("./iPhoneOS.sdk/usr"),
        XipEntry::dir("./iPhoneOS.sdk/usr/lib"),
        XipEntry::file("./iPhoneOS.sdk/usr/lib/libSystem.tbd", b"tbd bytes"),
        XipEntry::symlink("./iPhoneOS.sdk/usr/lib/libinternal.dylib", "libSystem.tbd"),
    ];
    let archive = fixture(source.path(), "fixture-ok-link.xip", &tree);
    let report = import_archive(&archive, cache.path()).expect("the import succeeds");
    assert_eq!(report.symlinks, 1, "the sibling symlink extracted");
    let digest = hbr_fs::Digest::of_file(&archive)
        .expect("the digest hashes")
        .to_hex();
    let link = cache
        .path()
        .join(&digest)
        .join("iPhoneOS.sdk/usr/lib/libinternal.dylib");
    assert!(
        std::fs::symlink_metadata(&link)
            .expect("the link exists")
            .file_type()
            .is_symlink(),
        "the in-tree link is a symlink"
    );
}
