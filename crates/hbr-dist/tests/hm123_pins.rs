//! HM-123 slice b — the A2 archive-extraction hardening pins for the
//! zip grammar (the `hbr-dist` container engine).
//!
//! Plan pin, quoted verbatim from `milestones/HM-123.md`:
//!
//! > **A2** "Archive extraction rejects path traversal, absolute paths
//! > and symlink escapes (tests for zip, tar, xip, xar)."
//!
//! The reader is the container boundary every zip extractor builds on:
//! a record layer that refuses hostile names and escaping symlink
//! targets refuses them for every consumer downstream. The traversal
//! and absolute-name shapes ride the in-crate unit tests (the hostile
//! names are exactly what the honest writer refuses to produce); the
//! symlink shapes here are exercised through the real writer/reader
//! round-trip over real trees.

use std::path::PathBuf;

use hbr_dist::{DistError, read_zip, write_zip};

/// The per-test scratch root (the suite never writes outside the
/// tempdir it cleans up).
fn scratch_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-dist-hm123-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root creates");
    root
}

/// The positive half: the honest tree (files, directories, an in-tree
/// symlink) reads back with its records intact — the hardening never
/// over-refuses containers hobereau writes.
#[test]
fn a2_zip_honest_container_reads_back() {
    let root = scratch_root("ok");
    let app = root.join("MyApp.app");
    std::fs::create_dir_all(app.join("MacOS")).expect("the app dir creates");
    std::fs::write(app.join("MacOS/run"), b"binary bytes").expect("the binary writes");
    std::fs::write(app.join("Info.plist"), b"<plist/>").expect("the plist writes");
    #[cfg(unix)]
    std::os::unix::fs::symlink("MacOS/run", app.join("latest")).expect("the link creates");

    let zip_path = root.join("out.zip");
    write_zip(&zip_path, &root, "Payload").expect("the zip writes");
    let records = read_zip(&zip_path).expect("the honest container reads back");
    let names: Vec<&str> = records.iter().map(|record| record.name.as_str()).collect();
    assert!(
        names.contains(&"Payload/MyApp.app/MacOS/run"),
        "the file record rides: {names:?}"
    );
    #[cfg(unix)]
    {
        let link = records
            .iter()
            .find(|record| record.name == "Payload/MyApp.app/latest")
            .expect("the link record rides");
        assert_eq!(
            link.data.as_deref(),
            Some(b"MacOS/run".as_slice()),
            "the in-tree symlink target rides"
        );
    }
}

/// The A2 pin over the zip grammar, symlink half: a symlink record whose
/// target is an absolute path is the escape shape — the reader refuses
/// before any consumer could extract through it.
#[cfg(unix)]
#[test]
fn a2_zip_absolute_symlink_target_refuses() {
    let root = scratch_root("abslink");
    let app = root.join("MyApp.app");
    std::fs::create_dir_all(&app).expect("the app dir creates");
    std::fs::write(app.join("Info.plist"), b"<plist/>").expect("the plist writes");
    std::os::unix::fs::symlink("/etc/passwd", app.join("evil")).expect("the link creates");
    let zip_path = root.join("out.zip");
    write_zip(&zip_path, &root, "Payload").expect("the container writes");
    let error = read_zip(&zip_path).expect_err("the escape refuses");
    match &error {
        DistError::ZipEntryUnsafe { detail } => {
            assert!(
                detail.contains("symlink") && detail.contains("absolute"),
                "the refusal names the escaping link: {detail}"
            );
        }
        other => panic!("expected ZipEntryUnsafe, got {other:?}"),
    }
}

/// The A2 pin over the zip grammar, symlink half: a `..`-climbing
/// symlink target is the same escape shape.
#[cfg(unix)]
#[test]
fn a2_zip_parent_symlink_target_refuses() {
    let root = scratch_root("rellink");
    let app = root.join("MyApp.app");
    std::fs::create_dir_all(&app).expect("the app dir creates");
    std::fs::write(app.join("Info.plist"), b"<plist/>").expect("the plist writes");
    std::os::unix::fs::symlink("../../etc/passwd", app.join("evil")).expect("the link creates");
    let zip_path = root.join("out.zip");
    write_zip(&zip_path, &root, "Payload").expect("the container writes");
    let error = read_zip(&zip_path).expect_err("the escape refuses");
    assert!(
        matches!(error, DistError::ZipEntryUnsafe { .. }),
        "the climbing link is an unsafe-entry refusal: {error:?}"
    );
}

/// The unused-import guard for the non-unix compile (the symlink pins
/// are unix-shaped; the record boundary's mode check is cross-platform
/// and rides the unit tests).
#[cfg(not(unix))]
#[test]
fn a2_zip_reader_surface_exists_on_every_platform() {
    let root = scratch_root("surface");
    let zip_path = root.join("absent.zip");
    let error = read_zip(&zip_path).expect_err("an absent container refuses");
    assert!(
        matches!(error, DistError::ZipContainerUnreadable { .. }),
        "the reader surface answers on every platform: {error:?}"
    );
}
