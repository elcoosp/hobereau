//! The HM-78 T2 acceptance tests (`milestones/HM-78.md`, tiers T1/T2):
//!
//! Plan pins, quoted verbatim:
//! > **A1** "A mutated bundle re-seals to a blob that codesign --verify
//! > --strict accepts (T3) and matches golden blob structure (T2)."
//! > **A2** "Re-signing is deterministic: ad-hoc signatures contain no
//! > timestamps."
//! > **A3** "Parsing then re-serializing an existing superblob without
//! > changes is byte-identical."
//! > **A4** "An injected page-hash mismatch is reported by hbr-sign
//! > verify."
//!
//! The T3 clause of A1 runs on macOS CI only (`corpus`, cfg'd out — never
//! a merge gate, docs/HM-13-SIGN.md §6); the T2 clause is pinned here.

use hbr_fixtures::GoldenMode;
use hbr_sign::{
    AdhocSigner, CS_ADHOC, CS_RUNTIME, CSSLOT_CODEDIRECTORY, CSSLOT_DER_ENTITLEMENTS,
    CSSLOT_ENTITLEMENTS, CSSLOT_REQUIREMENTS, CSSLOT_SIGNATURESLOT, CodeDirectory, SealMechanism,
    Signer, SigningIdentity, Slot, SpecialSlot, SuperBlob, VerifyMismatch, page_hashes,
    special_hash, strip_signature, verify_image,
};

/// The identity used across the pin tests (deterministic payloads).
fn identity() -> SigningIdentity {
    SigningIdentity {
        identifier: "dev.elcoosp.hello".to_owned(),
        info_plist: b"<plist><dict/></plist>".to_vec(),
        requirements: hbr_sign::empty_requirements(),
        code_resources: Some(b"<plist version=\"1.0\"/>".to_vec()),
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    }
}

/// The identity of the round-trip test: entitlements and DER entitlements
/// present (the −5 / −7 special slots, with −4 and −6 zero-filled).
fn identity_with_entitlements() -> SigningIdentity {
    SigningIdentity {
        entitlements: Some(entitlements_blob()),
        der_entitlements: Some(vec![
            0x30, 0x0A, 0x02, 0x01, 0x01, 0x02, 0x01, 0x02, 0x02, 0x01, 0x03, 0x05,
        ]),
        ..identity()
    }
}

/// A plist-shaped entitlements blob: the real payload is the XML plist
/// `codesign` embeds behind the `0xfade7171` magic.
fn entitlements_blob() -> Vec<u8> {
    let xml = b"<plist><dict><key>key</key><true/></dict></plist>";
    let mut out = Vec::with_capacity(xml.len() + 8);
    out.extend_from_slice(&0xFADE_7171_u32.to_be_bytes());
    out.extend_from_slice(
        &u32::try_from(xml.len() + 8)
            .expect("blob fits u32")
            .to_be_bytes(),
    );
    out.extend_from_slice(xml);
    out
}

/// The DER entitlements payload (a bare DER SEQUENCE, no blob header).
fn der_entitlements() -> Vec<u8> {
    vec![
        0x30, 0x0A, 0x02, 0x01, 0x01, 0x02, 0x01, 0x02, 0x02, 0x01, 0x03, 0x05,
    ]
}

/// A3: "Parsing then re-serializing an existing superblob without changes
/// is byte-identical."
///
/// The fixture is a real-shaped ad-hoc embedded signature: the
/// `CodeDirectory` slot, the requirements set, the entitlements blob
/// (slot 5), the DER entitlements (slot 7) and the empty CMS wrapper —
/// every slot kind the HM-78 scope carries. Parse keeps the raw slot
/// bytes; emit re-serializes the canonical layout; the round trip must be
/// the identity.
#[test]
fn a3_t2_parsing_then_re_serializing_a_superblob_is_byte_identical() {
    let directory_slot = Slot {
        kind: CSSLOT_CODEDIRECTORY,
        bytes: CodeDirectory::adhoc(
            "dev.elcoosp.hello",
            4096,
            vec![
                (SpecialSlot::Info, special_hash(b"<plist><dict/></plist>")),
                (
                    SpecialSlot::Requirements,
                    special_hash(&hbr_sign::empty_requirements()),
                ),
                (
                    SpecialSlot::Resources,
                    special_hash(b"<plist version=\"1.0\"/>"),
                ),
            ],
            page_hashes(&[0x42; 4096]),
        )
        .encode(),
    };
    let original = SuperBlob {
        slots: vec![
            directory_slot,
            Slot {
                kind: CSSLOT_REQUIREMENTS,
                bytes: hbr_sign::empty_requirements(),
            },
            Slot {
                kind: CSSLOT_ENTITLEMENTS,
                bytes: entitlements_blob(),
            },
            Slot {
                kind: CSSLOT_DER_ENTITLEMENTS,
                bytes: der_entitlements(),
            },
            Slot {
                kind: CSSLOT_SIGNATURESLOT,
                bytes: hbr_sign::empty_adhoc_wrapper(),
            },
        ],
    }
    .emit();

    let parsed = SuperBlob::parse(&original).expect("the entitlement-bearing blob parses");
    let re_emitted = parsed.emit();
    assert_eq!(
        re_emitted, original,
        "parse → emit is the identity on a canonical blob"
    );
    assert_eq!(
        parsed.slot(CSSLOT_ENTITLEMENTS).map(<[u8]>::to_vec),
        Some(entitlements_blob()),
        "the entitlements slot is carried raw"
    );
    // The DER entitlements slot is bare DER with no length header: the
    // extent runs to the next slot's offset, so the parsed bytes carry
    // the inter-slot padding as part of the hashed extent.
    let carried = parsed
        .slot(CSSLOT_DER_ENTITLEMENTS)
        .expect("the DER slot is carried");
    assert!(
        carried.starts_with(&der_entitlements()),
        "the DER bytes open the slot extent"
    );
}

/// A3, the directory half: `parse(encode(cd))` is the identity — with
/// entitlements special slots present, the zero-filled gap slots (−4, −6)
/// round-trip through the canonical re-encode.
#[test]
fn a3_t2_the_code_directory_round_trips_through_encode_and_parse() {
    let directory = CodeDirectory::adhoc(
        "dev.elcoosp.hello",
        4096,
        identity_with_entitlements().special_hashes(),
        page_hashes(&[0x11; 4096]),
    );
    let encoded = directory.encode();
    let parsed = CodeDirectory::parse(&encoded).expect("the directory parses back");
    assert_eq!(
        parsed.encode(),
        encoded,
        "the re-encode of the parsed directory is byte-identical"
    );
    assert_eq!(parsed, directory, "encode → parse is the identity");
}

/// A2: "Re-signing is deterministic: ad-hoc signatures contain no
/// timestamps."
///
/// Two `seal` calls on the same image and identity are byte-identical;
/// the CMS slot is the empty wrapper (never a signed timestamp), and the
/// runtime variant carries `CS_RUNTIME` next to `CS_ADHOC`.
#[test]
fn a2_t2_re_signing_is_deterministic_and_ad_hoc_signatures_carry_no_timestamps() {
    let signer = AdhocSigner;
    let image = macho_execute_image(b"sealed __LINKEDIT payload\n");

    let first = signer.seal(&image, &identity()).expect("the image seals");
    let second = signer.seal(&image, &identity()).expect("the image seals");
    assert_eq!(
        first.sealed, second.sealed,
        "re-signing is deterministic: identical inputs, identical bytes"
    );

    let superblob = SuperBlob::parse(
        first
            .image_info
            .expect("the sealed image is a Mach-O")
            .signature_bytes(&first.sealed)
            .expect("the signature extent"),
    )
    .expect("the sealed blob parses");
    assert_eq!(
        superblob.slot(CSSLOT_SIGNATURESLOT).map(<[u8]>::to_vec),
        Some(hbr_sign::empty_adhoc_wrapper()),
        "the ad-hoc CMS slot is the empty wrapper: no timestamp, no CMS payload"
    );
    let directory = CodeDirectory::parse(
        superblob
            .slot(CSSLOT_CODEDIRECTORY)
            .expect("code directory slot"),
    )
    .expect("the directory parses");
    assert_eq!(directory.flags, CS_ADHOC, "the ad-hoc flag is set");

    let hardened = SigningIdentity {
        runtime: true,
        ..identity()
    };
    let sealed_runtime = signer
        .seal(&image, &hardened)
        .expect("the hardened variant seals");
    let runtime_directory = CodeDirectory::parse(
        SuperBlob::parse(
            sealed_runtime
                .image_info
                .expect("the sealed image is a Mach-O")
                .signature_bytes(&sealed_runtime.sealed)
                .expect("the signature extent"),
        )
        .expect("the sealed blob parses")
        .slot(CSSLOT_CODEDIRECTORY)
        .expect("code directory slot"),
    )
    .expect("the directory parses");
    assert_eq!(
        runtime_directory.flags,
        CS_ADHOC | CS_RUNTIME,
        "the runtime flag rides next to the ad-hoc flag"
    );
}

/// A4: "An injected page-hash mismatch is reported by hbr-sign verify."
///
/// A byte flipped inside a code page is caught by the page-hash
/// verification with the exact page index; a clean seal verifies clean.
#[test]
fn a4_t2_an_injected_page_hash_mismatch_is_reported_by_verify() {
    let signer = AdhocSigner;
    let mut image = macho_execute_image(&[0x90_u8; 4096]); // header page + payload page
    let sealed = signer.seal(&image, &identity()).expect("the image seals");
    let clean = verify_image(&sealed.sealed).expect("the clean seal verifies");
    assert!(
        clean.mismatches.is_empty(),
        "a clean seal has no mismatches"
    );

    image[4096 + 17] ^= 0xFF; // page 1, byte 17
    let resealed = signer
        .seal(&image, &identity())
        .expect("the image re-seals");
    let mut tampered = resealed.sealed.clone();
    tampered[4096 + 17] ^= 0xFF; // inject the mismatch under the seal
    let report = verify_image(&tampered).expect("the structure still parses");
    assert_eq!(
        report.mismatches,
        vec![VerifyMismatch::Page { page: 1 }],
        "the flipped byte is reported as the page-hash mismatch it is"
    );
}

/// A1 (T2 clause): "A mutated bundle re-seals to a blob that codesign
/// --verify --strict accepts (T3) and matches golden blob structure
/// (T2)."
///
/// The T2 half: a Mach-O executable image is mutated (the
/// `CodeResources` payload of the identity changes) and re-seals through
/// the strip → re-append path; the structure golden pins the load
/// command, the resized `__LINKEDIT` segment and the blob shape. The T3
/// half is the macOS `corpus` lane (`codesign --verify --strict`),
/// cfg'd out here.
#[test]
fn a1_t2_a_mutated_image_re_seals_through_the_load_command_path_to_the_golden_structure() {
    let signer = AdhocSigner;
    let image = macho_execute_image(b"executable payload bytes\n");
    let sealed = signer.seal(&image, &identity()).expect("the image seals");
    assert_eq!(
        sealed.mechanism,
        SealMechanism::ReAppended,
        "an execute image without reserved space re-appends the load command"
    );

    // The mutation: different code-resources bytes re-seal to a different
    // blob over the same code extent.
    let mutated = SigningIdentity {
        code_resources: Some(b"<plist version=\"2.0\"/>".to_vec()),
        ..identity()
    };
    let resealed = signer
        .seal(&image, &mutated)
        .expect("the mutation re-seals");
    assert_ne!(
        sealed.sealed, resealed.sealed,
        "the mutation changes the sealed bytes"
    );
    assert_eq!(
        resealed.image_info.as_ref().expect("Mach-O").dataoff,
        sealed.image_info.as_ref().expect("Mach-O").dataoff,
        "the code extent is stable across the mutation"
    );

    // Structure: the load command declares the appended blob, the
    // `__LINKEDIT` segment covers it, and the blob parses to the pinned
    // shape.
    let info = resealed
        .image_info
        .as_ref()
        .expect("the sealed image is a Mach-O");
    assert_eq!(
        info.ncmds, 3,
        "the two segment commands plus the inserted signature command"
    );
    let structure = serde_json::json!({
        "identifier": "dev.elcoosp.hello",
        "mechanism": format!("{:?}", resealed.mechanism),
        "dataoff": info.dataoff,
        "datasize": info.datasize,
        "ncmds": info.ncmds,
        "sizeofcmds": info.sizeofcmds,
        "linkedit": {
            "fileoff": info.linkedit_fileoff,
            "filesize": info.linkedit_filesize,
            "vmsize": info.linkedit_vmsize,
        },
        "code_slots": page_hashes(&image[..info.dataoff as usize]).len(),
        "special_slots": 3,
    });
    hbr_fixtures::golden_check_pretty_json(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/goldens/hm78_sealed_image_v1.json"),
        &structure,
        GoldenMode::from_env(),
    )
    .expect("the re-sealed structure matches the golden");
    let blob_bytes = info
        .signature_bytes(&resealed.sealed)
        .expect("the signature extent");
    let kinds: Vec<u32> = SuperBlob::parse(blob_bytes)
        .expect("the appended blob parses")
        .slots
        .iter()
        .map(|slot| slot.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![
            CSSLOT_CODEDIRECTORY,
            CSSLOT_REQUIREMENTS,
            CSSLOT_SIGNATURESLOT
        ]
    );
}

/// A1 (T3 clause): the recorded `codesign --verify --strict` oracle over
/// a sealed image. macOS CI `corpus` lane only; never a merge gate.
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host codesign; run with --ignored on macOS"]
fn a1_t3_codesign_verify_strict_accepts_the_sealed_image() {
    use hbr_exec::ToolDriver as _;

    /// The corpus-only scratch root (the T3 lane is the sole user, so no
    /// dead code surfaces in the default build).
    fn corpus_scratch(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hbr-sign-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
        dir
    }
    let probe_root = corpus_scratch("a1-t3-probe");
    let driver = hbr_exec::RealDriver::new();
    let probe = driver.run(&hbr_exec::ToolRequest::new(
        &["codesign", "--version"],
        &probe_root,
        "hm78-a1-t3-probe",
    ));
    if !probe.is_ok_and(|response| response.exit == 0) {
        eprintln!("SKIP: no host codesign — the macOS CI corpus lane records the oracle");
        let _ = std::fs::remove_dir_all(&probe_root);
        return;
    }
    let _ = std::fs::remove_dir_all(&probe_root);
    let root = corpus_scratch("a1-t3");
    let image_path = root.join("SealedApp");
    let sealed = AdhocSigner
        .seal(
            &macho_execute_image(b"executable payload bytes\n"),
            &identity(),
        )
        .expect("the image seals");
    std::fs::write(&image_path, &sealed.sealed).expect("sealed image written");
    let verdict = driver.run(&hbr_exec::ToolRequest::new(
        &[
            "codesign",
            "--verify",
            "--strict",
            image_path.to_string_lossy().as_ref(),
        ],
        &root,
        "hm78-a1-t3-verify",
    ));
    assert!(
        verdict.is_ok_and(|response| response.exit == 0),
        "codesign --verify --strict accepts the sealed image (T3)"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Strip → re-append round trip: stripping a freshly sealed image
/// restores the original bytes exactly (the strip is the exact inverse of
/// the re-append).
#[test]
fn t1_stripping_a_sealed_image_restores_the_original_bytes() {
    let image = macho_execute_image(b"executable payload bytes\n");
    let sealed = AdhocSigner
        .seal(&image, &identity())
        .expect("the image seals");
    let stripped = strip_signature(&sealed.sealed).expect("the seal strips");
    assert_eq!(
        stripped.len(),
        image.len(),
        "strip preserves the pre-seal extent"
    );
    let first_diff = stripped.iter().zip(&image).position(|(a, b)| a != b);
    assert_eq!(
        first_diff, None,
        "strip is the exact inverse of the re-append (first diff at {first_diff:?})"
    );
    assert_eq!(
        stripped, image,
        "strip is the exact inverse of the re-append"
    );
}

/// A Mach-O execute image without a `__LINKEDIT` segment is a typed
/// failure, not a panic (`HBR-1403`).
#[test]
fn t1_a_linkedit_less_execute_image_fails_closed() {
    let image = macho_execute_image_without_linkedit(b"payload");
    let error = AdhocSigner
        .seal(&image, &identity())
        .expect_err("no __LINKEDIT fails closed");
    assert_eq!(
        error.diagnostic().code().to_string(),
        "HBR-1403",
        "the Mach-O edit failure is the 1403 diagnostic"
    );
}

/// A synthetic little-endian arm64 `MH_EXECUTE` image: the header page
/// (header, the `__TEXT`/`__LINKEDIT` segment commands, zero padding to
/// the page boundary) followed by `payload` as the `__LINKEDIT` content.
/// The shape matches what the re-seal edits — no `LC_CODE_SIGNATURE`, so
/// the seal takes the strip → re-append path.
fn macho_execute_image(payload: &[u8]) -> Vec<u8> {
    execute_image(payload, true)
}

/// The same execute image without the `__LINKEDIT` segment command: the
/// fail-closed fixture for the Mach-O edit diagnostics.
fn macho_execute_image_without_linkedit(payload: &[u8]) -> Vec<u8> {
    execute_image(payload, false)
}

/// Builds the execute image; `linkedit` decides whether the second
/// segment command is present (the payload follows the header page
/// either way).
fn execute_image(payload: &[u8], linkedit: bool) -> Vec<u8> {
    const SEGMENT_SIZE: u32 = 72;
    const PAGE: usize = 4096;
    let ncmds: u32 = if linkedit { 2 } else { 1 };
    let sizeofcmds = SEGMENT_SIZE * ncmds;
    let mut out = Vec::with_capacity(PAGE + payload.len());
    // mach_header_64 (little-endian)
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // cputype arm64
    out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
    out.extend_from_slice(&2_u32.to_le_bytes()); // filetype MH_EXECUTE
    out.extend_from_slice(&ncmds.to_le_bytes());
    out.extend_from_slice(&sizeofcmds.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    // LC_SEGMENT_64 __TEXT: the header page
    out.extend_from_slice(&0x19_u32.to_le_bytes());
    out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
    push_segment_name(&mut out, "__TEXT");
    out.extend_from_slice(&0_u64.to_le_bytes()); // vmaddr
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmsize
    out.extend_from_slice(&0_u64.to_le_bytes()); // fileoff
    out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // filesize
    out.extend_from_slice(&5_u32.to_le_bytes()); // maxprot R|X
    out.extend_from_slice(&5_u32.to_le_bytes()); // initprot R|X
    out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    if linkedit {
        // LC_SEGMENT_64 __LINKEDIT: the payload at the page boundary;
        // vmsize follows the arm64 16 KiB page the re-seal aligns to.
        let payload_len = payload.len();
        let vmsize = payload_len.div_ceil(0x4000) * 0x4000;
        out.extend_from_slice(&0x19_u32.to_le_bytes());
        out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
        push_segment_name(&mut out, "__LINKEDIT");
        out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmaddr
        out.extend_from_slice(&u64::try_from(vmsize).expect("vmsize").to_le_bytes());
        out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // fileoff
        out.extend_from_slice(&u64::try_from(payload_len).expect("filesize").to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes()); // maxprot R
        out.extend_from_slice(&1_u32.to_le_bytes()); // initprot R
        out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
        out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    }
    out.resize(PAGE, 0); // the header page padding the load commands live in
    out.extend_from_slice(payload);
    out
}

/// Pushes a 16-byte NUL-padded segment name.
fn push_segment_name(out: &mut Vec<u8>, name: &str) {
    let mut bytes = [0_u8; 16];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    out.extend_from_slice(&bytes);
}
