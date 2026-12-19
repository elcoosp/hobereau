//! HM-08 acceptance pins (A1/A3/A4) and the `object`-crate parseability
//! proof for the deterministic builders. A2 lives in `tests/driver.rs`
//! (the scripted `FakeDriver` contract, kept from the v1-era suite and now
//! quoting the HM-08 pin).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_fixtures::{
    FixtureSet, FixtureTree, GoldenMode, OsValue, PbxprojDoc, PlistValue, golden_check_str_with,
    macho_object, thin_archive,
};

static SCRATCH_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A unique scratch directory per call (no `tempfile` crate: not on the
/// approved dependency list).
fn scratch(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hbr-fixtures-hm08-{label}-{}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// Every deterministic builder HM-08 covers: Mach-O objects, thin
/// archives, XML plists, pbxproj text, tbd stubs and the composite
/// `FixtureSet`.
fn build_all() -> Vec<(&'static str, Vec<u8>)> {
    let plist = PlistValue::dict([
        (
            "CFBundleIdentifier",
            PlistValue::String("io.hobereau.demo".to_owned()),
        ),
        ("CFBundleShortVersion", PlistValue::String("1.0".to_owned())),
    ]);
    // Object ids are 24-char hex keys (the pbxproj fixture contract).
    let pbxproj = PbxprojDoc::from_entries([
        ("0A1B2C3D4E5F60718293A4B5", OsValue::str("Demo.app")),
        ("0F0E0D0C0B0A090807060504", OsValue::str("macosx")),
    ])
    .expect("fixed pbxproj entries build");
    let fixture_set = FixtureSet::build().expect("fixed fixture inputs build");
    vec![
        (
            "macho_object",
            macho_object(b"hobereau HM-08 A1").expect("fixed input"),
        ),
        (
            "thin_archive",
            thin_archive(&[("member.o".to_owned(), b"bytes".to_vec())]).expect("fixed input"),
        ),
        (
            "plist_xml",
            plist
                .to_xml()
                .expect("fixed plist entries render")
                .into_bytes(),
        ),
        (
            "pbxproj_text",
            pbxproj
                .to_text()
                .expect("fixed pbxproj renders")
                .into_bytes(),
        ),
        ("tbd_stub", fixture_set.tbd.clone().into_bytes()),
        ("fixture_set_object", fixture_set.object),
        ("fixture_set_archive", fixture_set.archive),
    ]
}

/// HM-08 A1: "Two runs of any fixture builder produce byte-identical
/// output."
#[test]
fn a1_two_runs_of_every_builder_are_byte_identical() {
    let first = build_all();
    let second = build_all();
    assert_eq!(first.len(), second.len(), "the builder roster is stable");
    for ((name_first, bytes_first), (name_second, bytes_second)) in first.iter().zip(second.iter())
    {
        assert_eq!(name_first, name_second);
        assert_eq!(
            bytes_first, bytes_second,
            "two runs of {name_first} produce byte-identical output"
        );
        assert!(!bytes_first.is_empty(), "{name_first} produces real bytes");
    }
}

/// HM-08 A4: "Every fixture tree can be built under two roots and the
/// outputs are identical modulo the root prefix."
///
/// Covers a hand-assembled tree plus the named builders (`xcodeproj`,
/// `swiftpm_package`); the walk enumerates what actually landed on disk.
#[test]
fn a4_every_fixture_tree_places_identically_under_two_roots() {
    let trees = vec![
        (
            "hand-assembled",
            FixtureTree::new()
                .add_file("src/main.swift", b"print(\"hello\")".to_vec())
                .add_file("src/lib/util.swift", b"func f() -> Int { 1 }".to_vec())
                .add_text("hobereau.toml", "[build]\njobs = 4\n")
                .add_file("Resources/Assets.car", b"\x00\x01\x02\x03".to_vec()),
        ),
        ("xcodeproj", FixtureTree::xcodeproj("Demo")),
        ("swiftpm", FixtureTree::swiftpm_package("Demo")),
    ];

    let root_a = scratch("roots-a");
    let root_b = scratch("roots-b");
    for (name, tree) in &trees {
        tree.place(&root_a)
            .unwrap_or_else(|e| panic!("{name} places under root A: {e}"));
        tree.place(&root_b)
            .unwrap_or_else(|e| panic!("{name} places under root B: {e}"));
    }

    // Walk both placements and compare relative paths + bytes: identical
    // modulo the root prefix.
    let walk = |root: &Path| -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
        {
            let relative = entry.path().strip_prefix(root).expect("under root");
            files.insert(
                relative.to_path_buf(),
                fs::read(entry.path()).expect("fixture file readable"),
            );
        }
        files
    };
    let under_a = walk(&root_a);
    let under_b = walk(&root_b);
    assert_eq!(
        under_a, under_b,
        "the two placements differ only by their root prefix"
    );

    // Every declared file of every tree landed on disk under root A.
    let expected: Vec<String> = trees.iter().flat_map(|(_, tree)| tree.paths()).collect();
    let landed: std::collections::BTreeSet<String> = under_a
        .keys()
        .filter_map(|path| path.to_str())
        .map(ToOwned::to_owned)
        .collect();
    for relative in &expected {
        assert!(
            landed.contains(relative),
            "tree file {relative} is missing from the placement"
        );
    }
}

/// HM-08 A3: "Goldens update only when `HBR_UPDATE_GOLDENS=1`."
///
/// The process-env reading is covered by the golden harness contract
/// (`GoldenMode::from_env`); this test pins the explicit-mode behavior the
/// env path delegates to, without mutating the process environment: a
/// compare-mode mismatch fails and leaves the file untouched, an
/// update-mode run overwrites, and a compare-mode run then passes.
#[test]
fn a3_goldens_update_only_in_update_mode() {
    let path = scratch("golden").join("render.ndjson");

    // Update mode writes the file.
    golden_check_str_with(&path, "first render", GoldenMode::Update).expect("update writes");
    let first = fs::read_to_string(&path).expect("golden written");
    assert_eq!(
        first, "first render\n",
        "the harness writes a trailing newline"
    );

    // Compare mode passes on identical content.
    golden_check_str_with(&path, "first render", GoldenMode::Compare)
        .expect("compare passes on identical content");

    // Compare mode fails on a mismatch and leaves the file untouched.
    let error = golden_check_str_with(&path, "second render", GoldenMode::Compare)
        .expect_err("a differing render fails in compare mode");
    assert!(
        error.to_string().contains("golden"),
        "the mismatch names the golden harness: {error}"
    );
    assert_eq!(
        fs::read_to_string(&path).expect("golden untouched"),
        "first render\n",
        "a compare-mode failure never rewrites the golden"
    );

    // Update mode is the only way the golden changes.
    golden_check_str_with(&path, "second render", GoldenMode::Update).expect("update overwrites");
    assert_eq!(
        fs::read_to_string(&path).expect("golden updated"),
        "second render\n",
        "only HBR_UPDATE_GOLDENS=1 (GoldenMode::Update) changes goldens"
    );
}

/// The deterministic Mach-O builders parse as real Mach-O with the
/// `object` crate (HM-08 scope: builders "via the object crate" — the
/// parseability proof), so fake compiles and links consume realistic
/// inputs.
#[test]
fn builders_parse_as_real_mach_o() {
    use object::read::Object as _;
    let object_bytes = macho_object(b"hobereau object parse").expect("fixed input");
    let parsed = object::read::macho::MachOFile64::<object::LittleEndian>::parse(&object_bytes[..])
        .expect("the Mach-O object parses");
    assert_eq!(
        parsed.architecture(),
        object::Architecture::Aarch64,
        "the fixture object is a real arm64 Mach-O"
    );

    let member = macho_object(b"hobereau archive member").expect("fixed input");
    let archive_bytes = thin_archive(&[("probe.o".to_owned(), member)]).expect("fixed input");
    let archive = object::read::archive::ArchiveFile::parse(&archive_bytes[..])
        .expect("the thin archive parses");
    let members: Vec<&str> = archive
        .members()
        .filter_map(Result::ok)
        .filter_map(|member| std::str::from_utf8(member.name()).ok())
        .collect();
    assert_eq!(
        members,
        vec!["probe.o"],
        "the archive holds exactly its deterministic member"
    );
}
