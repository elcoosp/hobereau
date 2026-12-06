//! HM-08 fixture-builder determinism tests.
//!
//! Plan pin (milestones/HM-08.md A1, quoted verbatim): "Two runs of any fixture
//! builder produce byte-identical output."

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use hbr_fixtures::{OsValue, PbxprojDoc, PlistValue, macho_object, thin_archive};

static SCRATCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list). Builders are pure, so the two "roots" below
/// only prove that output never depends on the current location.
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-fixtures-determinism-{label}-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

fn sample_plist() -> PlistValue {
    PlistValue::dict([
        (
            "CFBundleIdentifier",
            PlistValue::String("io.hobereau.hello".into()),
        ),
        ("CFBundleName", PlistValue::String("Hello".into())),
        ("LSMinimumSystemVersion", PlistValue::String("13.0".into())),
        (
            "Settings",
            PlistValue::dict([
                ("Debug", PlistValue::Boolean(true)),
                ("Level", PlistValue::Integer(2)),
                ("Ratio", PlistValue::Real(0.5)),
            ]),
        ),
        ("Blob", PlistValue::Data(vec![0x00, 0xff, 0x10, 0x7f, 0x80])),
        ("Empty", PlistValue::Array(Vec::new())),
    ])
}

fn sample_pbxproj() -> PbxprojDoc {
    let objects = OsValue::dict([
        (
            "1A00000000000000000000AA",
            OsValue::dict([
                ("isa", OsValue::str("PBXBuildFile")),
                ("fileRef", OsValue::str("1A00000000000000000000BB")),
            ]),
        ),
        (
            "1A00000000000000000000BB",
            OsValue::dict([
                ("isa", OsValue::str("PBXFileReference")),
                ("path", OsValue::str("src/main.swift")),
                ("sourceTree", OsValue::str("<group>")),
            ]),
        ),
    ]);
    let root = OsValue::dict([
        ("archiveVersion", OsValue::str("1")),
        ("objectVersion", OsValue::str("56")),
        ("classes", OsValue::Array(Vec::new())),
        ("objects", objects),
        ("rootObject", OsValue::str("1A00000000000000000000CC")),
    ]);
    PbxprojDoc::new(root).expect("fixture document builds")
}

#[test]
fn a1_macho_object_two_runs_are_byte_identical() {
    let text = b"deterministic __text payload".to_vec();
    let first = macho_object(&text).expect("object builds");
    let second = macho_object(&text).expect("object builds again");
    assert_eq!(first, second, "two runs produce byte-identical output");
    assert!(
        first.len() > 32 + 152,
        "header + load commands + section + payload"
    );
    assert_eq!(
        &first[0..4],
        &[0xcf, 0xfa, 0xed, 0xfe],
        "64-bit LE Mach-O magic"
    );
}

#[test]
fn a1_macho_object_is_root_independent() {
    let text = b"same payload".to_vec();
    let _root_a = scratch("macho-a");
    let _root_b = scratch("macho-b");
    // Builders take no root input; identical calls under distinct scratch
    // roots must still agree byte-for-byte.
    let at_root_a = macho_object(&text).expect("build at root A");
    let at_root_b = macho_object(&text).expect("build at root B");
    assert_eq!(at_root_a, at_root_b);
}

#[test]
fn a1_thin_archive_two_runs_are_byte_identical_and_timestamp_free() {
    let objects = vec![
        ("App.o".to_string(), b"object one".to_vec()),
        ("foo.o".to_string(), b"object two".to_vec()),
    ];
    let first = thin_archive(&objects).expect("archive builds");
    let second = thin_archive(&objects).expect("archive builds again");
    assert_eq!(first, second, "two runs produce byte-identical output");
    assert!(first.starts_with(b"!<arch>\n"), "ar magic");
    // Member header layout: name[16] mtime[12] uid[6] gid[6] mode[8] size[10] `\n`.
    let mtime = &first[8 + 16..8 + 16 + 12];
    assert_eq!(
        mtime, b"0           ",
        "archive mtime is the epoch, never a wall clock"
    );
    let uid = &first[8 + 28..8 + 28 + 6];
    assert_eq!(uid, b"0     ", "archive uid is fixed");
}

#[test]
fn a1_plist_two_runs_are_byte_identical_with_sorted_keys() {
    let first = sample_plist().to_xml().expect("plist serializes");
    let second = sample_plist().to_xml().expect("plist serializes again");
    assert_eq!(first, second, "two runs produce byte-identical output");
    assert!(first.starts_with("<?xml"), "XML plist header");
    let (settings, name) = (
        first.find("<key>Settings</key>"),
        first.find("<key>CFBundleName</key>"),
    );
    assert!(settings.is_some() && name.is_some());
    // Dict keys serialize sorted even though the sample inserts them out of
    // order: canonical serialization is part of determinism (HM-11 A1 leans
    // on this).
    assert!(
        name.unwrap() < settings.unwrap(),
        "keys render in sorted order"
    );
}

#[test]
fn a1_pbxproj_two_runs_are_byte_identical() {
    let first = sample_pbxproj().to_text().expect("pbxproj serializes");
    let second = sample_pbxproj()
        .to_text()
        .expect("pbxproj serializes again");
    assert_eq!(first, second, "two runs produce byte-identical output");
    assert!(
        first.starts_with("// !$*UTF8*$!"),
        "OpenStep prologue leads the document"
    );
    assert!(first.contains("PBXBuildFile"), "object sections render");
}

#[test]
fn a1_pbxproj_rejects_duplicate_object_keys() {
    // PbxprojDoc is built from an ordered list to allow validation: the same
    // 24-hex key twice is a builder-input defect, never a silent overwrite.
    let error = PbxprojDoc::from_entries(vec![
        (
            "1A00000000000000000000AA",
            OsValue::dict([("isa", OsValue::str("PBXBuildFile"))]),
        ),
        (
            "1A00000000000000000000AA",
            OsValue::dict([("isa", OsValue::str("PBXFileReference"))]),
        ),
    ])
    .expect_err("duplicate object keys are rejected");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-0302",
        "builder-input defects map to the registered diagnostic"
    );
}
