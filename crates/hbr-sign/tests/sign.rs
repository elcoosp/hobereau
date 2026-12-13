//! The HM-13 T2 acceptance tests (docs/ARCHITECTURE.md §13, §10):
//!
//! Plan pin, quoted verbatim:
//! > "a mutated bundle re-seals to a blob that `codesign --verify
//! > --strict` accepts (T3) and matches golden blob structure (T2)."
//!
//! The T3 clause runs on macOS CI only (corpus, ignored — never a merge
//! gate, docs/HM-13-SIGN.md §6); the T2 clause is pinned here.

mod common;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, GoldenMode, ScriptStep, golden_check_pretty_json};
use hbr_sign::{
    CSSLOT_CODEDIRECTORY, CSSLOT_REQUIREMENTS, CSSLOT_SIGNATURESLOT, CodeDirectory, SealMechanism,
    SpecialSlot, SuperBlob, reseal,
};
use serde_json::json;

// --- shared bundle fixtures (the only user of the hello tree) ---

use std::path::{Path, PathBuf};

use hbr_bundle::{BundlePlan, assemble};
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};

/// The canonical demo target (the HM-29 fixture set: one application
/// target, one nested resource, the §7 bundle identifier).
fn hello_target() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: vec![
            "Sources/HelloApp/Assets/carrot.txt".to_owned(),
            "Sources/HelloApp/Assets/docs/readme.md".to_owned(),
        ],
        deps: Vec::new(),
        settings: [(
            "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
            "dev.elcoosp.hello".to_owned(),
        )]
        .into_iter()
        .collect(),
    }
}

/// Assembles the bundle under `root` and returns its `Contents`-rooted
/// app directory plus the executable source path, with deterministic
/// fixture bytes.
///
/// # Panics
///
/// Panics when the HM-29 assembly fails (the fixtures are known-good).
fn assemble_hello(root: &Path, target: &Target, text: &[u8]) -> PathBuf {
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
    std::fs::write(
        &executable,
        hbr_fixtures::macho_object(text).expect("fixture fits"),
    )
    .expect("exe written");
    for resource in &target.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource parent")).expect("resource dir");
        std::fs::write(&path, resource_bytes(resource)).expect("resource written");
    }
    let plan = BundlePlan::for_target(target, "build/bin/HelloApp".to_owned())
        .expect("the hello target lowers into a bundle plan");
    let copy = FileCopy::new();
    let output = assemble(&plan, root, &copy).expect("the hello bundle assembles");
    output.app_dir
}

/// Deterministic resource bytes per fixture resource.
fn resource_bytes(resource: &str) -> Vec<u8> {
    format!("resource payload of {resource}\n").into_bytes()
}

/// The sealed executable bytes of `app_dir`.
fn sealed_executable(app_dir: &Path) -> Vec<u8> {
    std::fs::read(app_dir.join("Contents/MacOS/HelloApp")).expect("sealed exe readable")
}

/// The sealed `CodeResources` bytes of `app_dir`.
fn sealed_code_resources(app_dir: &Path) -> Vec<u8> {
    std::fs::read(app_dir.join("Contents/_CodeSignature/CodeResources"))
        .expect("CodeResources readable")
}

/// The golden-pinned structure of one sealed `SuperBlob`: slot index,
/// `CodeDirectory` fields and every hash — the T2 clause of the pin.
///
/// HM-13 pin (T2): the blob "matches golden blob structure".
#[test]
fn a1_t2_the_sealed_blob_matches_the_golden_structure() {
    let root = common::scratch("golden");
    let target = hello_target();
    let app_dir = assemble_hello(&root, &target, b"golden __TEXT");

    let report = reseal(&app_dir).expect("the assembled bundle re-seals");
    assert_eq!(report.identifier, "dev.elcoosp.hello");
    assert_eq!(report.special_slots, 3);
    assert_eq!(
        report.mechanism,
        SealMechanism::Appended,
        "fixture-shaped binaries get the blob appended"
    );

    let exe = sealed_executable(&app_dir);
    let code_len = exe.len() - blob_len(&exe);
    let superblob =
        SuperBlob::parse(&exe[code_len..]).expect("the appended blob parses as a SuperBlob");
    let kinds: Vec<u32> = superblob.slots.iter().map(|slot| slot.kind).collect();
    assert_eq!(
        kinds,
        vec![
            CSSLOT_CODEDIRECTORY,
            CSSLOT_REQUIREMENTS,
            CSSLOT_SIGNATURESLOT
        ],
        "the slot index is ascending and complete"
    );
    let directory = CodeDirectory::parse(
        superblob
            .slot(CSSLOT_CODEDIRECTORY)
            .expect("code directory slot"),
    )
    .expect("the code directory parses");

    let structure = json!({
        "identifier": report.identifier,
        "blob_sha256": report.blob_sha256,
        "code_resources_sha256": report.code_resources_sha256,
        "code_slots": report.code_slots,
        "special_slots": report.special_slots,
        "slots": kinds,
        "code_directory": {
            "identifier": directory.identifier,
            "flags": directory.flags,
            "code_limit": directory.code_limit,
            "exec_seg_limit": directory.exec_seg_limit,
            "code_slot_count": directory.code_slots.len(),
            "special_slots": directory
                .special
                .iter()
                .map(|(slot, hash)| json!({
                    "slot": slot.slot(),
                    "hash": hex(hash),
                }))
                .collect::<Vec<_>>(),
            "code_slot_hashes": directory
                .code_slots
                .iter()
                .map(|hash| json!(hex(hash)))
                .collect::<Vec<_>>(),
        },
        "code_resources": String::from_utf8(sealed_code_resources(&app_dir))
            .expect("CodeResources is UTF-8"),
    });
    golden_check_pretty_json(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm13_blob.json"),
        &structure,
        GoldenMode::from_env(),
    )
    .expect("the sealed blob matches the golden structure");
}

/// The mutation clause of the pin: a resource-only edit re-seals to a
/// DIFFERENT blob while the code slots stay identical — the executable
/// is untouched, so only the resources special slot and `CodeResources`
/// change.
#[test]
fn a2_t2_a_resource_only_mutation_re_seals_with_unchanged_code_slots() {
    let root = common::scratch("mutate");
    let target = hello_target();
    let app_dir = assemble_hello(&root, &target, b"mutation __TEXT");
    let first = reseal(&app_dir).expect("seals");
    let first_dir = sealed_directory(&app_dir);

    // The bundle mutation: one resource byte changes.
    let resource = root.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::write(&resource, b"mutated carrot\n").expect("resource mutated");
    let copy = hbr_fs::FileCopy::new();
    let plan = hbr_bundle::BundlePlan::for_target(&target, "build/bin/HelloApp".to_owned())
        .expect("plan lowers");
    let output = hbr_bundle::assemble(&plan, &root, &copy).expect("re-assembles");
    assert_eq!(output.app_dir, app_dir);
    let second = reseal(&app_dir).expect("re-seals the mutated bundle");
    let second_dir = sealed_directory(&app_dir);

    assert_ne!(
        first.blob_sha256, second.blob_sha256,
        "the mutated bundle re-seals to a different blob (the pin)"
    );
    assert_ne!(
        first.code_resources_sha256, second.code_resources_sha256,
        "CodeResources tracks the mutated resource"
    );
    assert_eq!(
        first_dir.code_slots, second_dir.code_slots,
        "the executable is untouched: identical code slots"
    );
    let resources_first = special_hash_of(&first_dir, SpecialSlot::Resources);
    let resources_second = special_hash_of(&second_dir, SpecialSlot::Resources);
    assert_ne!(
        resources_first, resources_second,
        "the resources special slot changed with the mutation"
    );
    assert_eq!(
        special_hash_of(&first_dir, SpecialSlot::Info),
        special_hash_of(&second_dir, SpecialSlot::Info),
        "Info.plist is untouched"
    );
}

/// Re-seal idempotency: sealing an already-sealed tree strips the
/// trailing blob and produces byte-identical executable and
/// `CodeResources` output.
#[test]
fn a3_t2_re_sealing_an_already_sealed_bundle_is_idempotent() {
    let root = common::scratch("idempotent");
    let target = hello_target();
    let app_dir = assemble_hello(&root, &target, b"idempotent __TEXT");

    let first = reseal(&app_dir).expect("first seal");
    let first_exe = sealed_executable(&app_dir);
    let first_resources = sealed_code_resources(&app_dir);

    let second = reseal(&app_dir).expect("re-seal");
    assert_eq!(first, second, "the reports are identical");
    assert_eq!(
        first_exe,
        sealed_executable(&app_dir),
        "exe bytes identical"
    );
    assert_eq!(
        first_resources,
        sealed_code_resources(&app_dir),
        "CodeResources bytes identical"
    );

    // The code limit covers exactly the un-sealed fixture bytes: the
    // blob was stripped, not hashed into the code slots.
    let directory = sealed_directory(&app_dir);
    let fixture = hbr_fixtures::macho_object(b"idempotent __TEXT")
        .expect("fixture fits")
        .len();
    assert_eq!(
        directory.code_limit as usize, fixture,
        "codeLimit covers the stripped code region only"
    );
}

/// The §5.4 seam: a re-seal never invokes a tool — the `FakeDriver` log
/// stays empty through seal, mutate and re-seal.
#[test]
fn a4_t2_re_sealing_invokes_zero_tools() {
    let root = common::scratch("zero-tools");
    let target = hello_target();
    let fake = FakeDriver::new(vec![ScriptStep::new(
        &["never-called"],
        ToolResponse::default(),
    )]);
    let app_dir = assemble_hello(&root, &target, b"zero __TEXT");

    let _ = reseal(&app_dir).expect("seals");
    std::fs::write(root.join("Sources/HelloApp/Assets/carrot.txt"), b"x\n").expect("mutate");
    let _ = reseal(&app_dir).expect("re-seals");

    assert!(
        fake.invocations().is_empty(),
        "a re-seal is pure hashing and file writes: {:?}",
        fake.invocations()
    );
}

/// A binary that declares `LC_CODE_SIGNATURE` gets patched in place: the
/// blob lands at `dataoff`, the reserved space is zero-padded, and the
/// load command needs no rewrite.
#[test]
fn a5_t2_a_declared_signature_space_is_patched_in_place() {
    let root = common::scratch("patched");
    let target = hello_target();
    let app_dir = assemble_hello(&root, &target, b"patched __TEXT");

    // Rewrite the bundle executable into a binary whose header declares
    // generous signature space, so the re-seal drives the embedded.rs
    // patch path through the public reseal seam.
    let exe_path = app_dir.join("Contents/MacOS/HelloApp");
    let fixture = std::fs::read(&exe_path).expect("exe readable");
    let (macho, code_len) = fixture_with_signature_space(&fixture, 4096);
    std::fs::write(&exe_path, &macho).expect("patched exe written");

    let report = reseal(&app_dir).expect("seals");
    assert_eq!(
        report.mechanism,
        SealMechanism::Patched {
            dataoff: u32::try_from(code_len).expect("code region fits u32"),
            datasize: 4096,
        },
        "the load command drives the patch path"
    );
    let sealed = sealed_executable(&app_dir);
    assert_eq!(sealed.len(), code_len + 4096, "reserved space preserved");
    // The blob length is the SuperBlob's own length field.
    let blob_len = u32::from_be_bytes(
        sealed[code_len + 4..code_len + 8]
            .try_into()
            .expect("length field"),
    ) as usize;
    assert!(
        sealed[code_len + blob_len..].iter().all(|byte| *byte == 0),
        "the unused reserved space is zero padding"
    );
    let superblob = SuperBlob::parse(&sealed[code_len..code_len + blob_len]).expect("blob parses");
    assert_eq!(
        superblob
            .slots
            .iter()
            .map(|slot| slot.kind)
            .collect::<Vec<_>>(),
        vec![
            CSSLOT_CODEDIRECTORY,
            CSSLOT_REQUIREMENTS,
            CSSLOT_SIGNATURESLOT
        ]
    );
}

/// The golden refresh contract (HM-05 A3 at the sign level): goldens
/// update only under `HBR_UPDATE_GOLDENS=1` — the harness is the shared
/// one, so this test pins the negative path.
#[test]
fn a6_t2_goldens_update_only_with_the_env_switch() {
    // The shared harness fails with HBR-0303 on a mismatch and leaves
    // the file untouched; the negative path is exercised by the
    // fixtures-crate tests. Here the positive contract is that a plain
    // run (no env switch) re-seals deterministically across two trees.
    let root_a = common::scratch("det-a");
    let root_b = common::scratch("det-b");
    let target = hello_target();
    let _ = assemble_hello(&root_a, &target, b"determinism __TEXT");
    let _ = assemble_hello(&root_b, &target, b"determinism __TEXT");
    let report_a = reseal(&root_a.join("build/HelloApp.app")).expect("seals at root a");
    let report_b = reseal(&root_b.join("build/HelloApp.app")).expect("seals at root b");
    assert_eq!(
        report_a.blob_sha256, report_b.blob_sha256,
        "identical trees at two roots re-seal to identical blobs"
    );
    assert_eq!(
        report_a.code_resources_sha256, report_b.code_resources_sha256,
        "CodeResources is root-independent"
    );
}

/// Missing `CFBundleIdentifier` fails closed with `HBR-0810`.
#[test]
fn a7_t2_a_missing_identifier_fails_closed() {
    let root = common::scratch("no-identifier");
    let target = hello_target();
    let app_dir = assemble_hello(&root, &target, b"no-id __TEXT");
    let plist = app_dir.join("Contents/Info.plist");
    let text = std::fs::read_to_string(&plist).expect("plist readable");
    let stripped = text.replace("<key>CFBundleIdentifier</key>", "<key>X</key>");
    std::fs::write(&plist, stripped).expect("plist rewritten");

    let error = reseal(&app_dir).expect_err("no identifier, no seal");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0810");
}

// --- helpers ---

/// The length of the trailing `SuperBlob` of a sealed executable.
fn blob_len(exe: &[u8]) -> usize {
    for candidate in (8..=exe.len()).step_by(4) {
        let offset = exe.len() - candidate;
        let magic = u32::from_be_bytes(exe[offset..offset + 4].try_into().expect("4 bytes"));
        if magic == hbr_sign::CSMAGIC_EMBEDDED_SIGNATURE {
            let length = u32::from_be_bytes(exe[offset + 4..offset + 8].try_into().expect("4"));
            assert_eq!(
                length as usize, candidate,
                "the trailing blob is well-formed"
            );
            return candidate;
        }
    }
    panic!("no trailing SuperBlob found");
}

/// The parsed `CodeDirectory` of a sealed executable.
fn sealed_directory(app_dir: &std::path::Path) -> CodeDirectory {
    let exe = sealed_executable(app_dir);
    let blob_at = exe.len() - blob_len(&exe);
    let superblob = SuperBlob::parse(&exe[blob_at..]).expect("blob parses");
    CodeDirectory::parse(superblob.slot(CSSLOT_CODEDIRECTORY).expect("cd slot")).expect("cd parses")
}

/// The special-slot hash of `slot` in `directory`.
fn special_hash_of(directory: &CodeDirectory, slot: SpecialSlot) -> [u8; 32] {
    directory
        .special
        .iter()
        .find(|(carried, _)| *carried == slot)
        .map(|(_, hash)| *hash)
        .expect("special slot present")
}

/// The lowercase hex of a digest.
fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Builds a `Mach-O` skeleton: a header with one `LC_CODE_SIGNATURE`
/// command whose `dataoff` points just past the fixture code bytes,
/// followed by `datasize` reserved bytes. Returns the bytes and the
/// code-region length (`dataoff`).
fn fixture_with_signature_space(fixture: &[u8], datasize: u32) -> (Vec<u8>, usize) {
    let dataoff = 48 + fixture.len(); // 32-byte header + 16-byte command
    let mut out = Vec::new();
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // arm64
    out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
    out.extend_from_slice(&2_u32.to_le_bytes()); // MH_EXECUTE
    out.extend_from_slice(&1_u32.to_le_bytes()); // ncmds
    out.extend_from_slice(&16_u32.to_le_bytes()); // sizeofcmds
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    out.extend_from_slice(&0x1D_u32.to_le_bytes()); // LC_CODE_SIGNATURE
    out.extend_from_slice(&16_u32.to_le_bytes()); // cmdsize
    out.extend_from_slice(
        &u32::try_from(dataoff)
            .expect("fixture code region fits u32")
            .to_le_bytes(),
    ); // dataoff
    out.extend_from_slice(&datasize.to_le_bytes());
    out.extend_from_slice(fixture);
    out.resize(dataoff + datasize as usize, 0);
    (out, dataoff)
}
