//! The HM-102 pin suite (`hbr-dist`): the cross-host identity gate —
//! slice c of the Linux ship row. The pre-signature digest rides the
//! real `hbr_sign::strip_signature` seam over a Mach-O execute image
//! the real `AdhocSigner` sealed, and the gate's refusals are typed
//! (`HBR-1529`/`HBR-1530`). The T4 comparison job itself (the macOS
//! reference digest against the Linux ship's) is the ignored `ship-t4`
//! lane of `crates/hbr-cli/tests/hm102_pins.rs`, run by
//! `.github/workflows/linux-ship-t4.yml`.
//!
//! Plan pin, quoted verbatim from `milestones/HM-102.md`:
//!
//! > **A1** "For the fixture app the pre-signature binary digest from a Linux host equals the macOS host's (T4 comparison job)."

use hbr_dist::DistError;
use hbr_dist::identity::{
    IdentityComparison, compare_identity, pre_signature_digest, require_identity,
};
use hbr_fs::Digest;
use hbr_sign::{AdhocSigner, Signer, SigningIdentity, strip_signature};

/// `cmd` for `LC_SEGMENT_64`.
const LC_SEGMENT_64: u32 = 0x19;
/// `filetype` for `MH_EXECUTE` (the execute family the seal edits).
const MH_EXECUTE: u32 = 2;
/// The header page of the fixture image.
const PAGE: usize = 4096;

/// A tiny deterministic arm64 `MH_EXECUTE` image: a `__TEXT` segment
/// command over the header page, a `__LINKEDIT` segment command over
/// the payload after the page — the shape the real seal edits.
fn execute_image(payload: &[u8]) -> Vec<u8> {
    const SEGMENT_SIZE: u32 = 72;
    let mut out = Vec::with_capacity(PAGE + payload.len());
    let u32_at = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&value.to_le_bytes());
    let u64_at = |out: &mut Vec<u8>, value: u64| out.extend_from_slice(&value.to_le_bytes());
    // mach_header_64 (little-endian)
    u32_at(&mut out, 0xFEED_FACF); // MH_MAGIC_64
    u32_at(&mut out, 0x0100_000C); // cputype arm64
    u32_at(&mut out, 0); // cpusubtype
    u32_at(&mut out, MH_EXECUTE);
    u32_at(&mut out, 2); // ncmds
    u32_at(&mut out, SEGMENT_SIZE * 2); // sizeofcmds
    u32_at(&mut out, 0); // flags
    u32_at(&mut out, 0); // reserved
    for segment in ["__TEXT", "__LINKEDIT"] {
        u32_at(&mut out, LC_SEGMENT_64);
        u32_at(&mut out, SEGMENT_SIZE);
        let mut name = [0_u8; 16];
        name[..segment.len()].copy_from_slice(segment.as_bytes());
        out.extend_from_slice(&name);
        u64_at(&mut out, 0); // vmaddr
        u64_at(&mut out, PAGE as u64); // vmsize
        u64_at(&mut out, 0); // fileoff
        u64_at(&mut out, PAGE as u64); // filesize
        u32_at(&mut out, 5); // maxprot R|X
        u32_at(&mut out, 5); // initprot
        u32_at(&mut out, 0); // nsects
        u32_at(&mut out, 0); // flags
    }
    out.resize(PAGE, 0);
    out.extend_from_slice(payload);
    out
}

/// The ad-hoc identity the T2 pins seal with.
fn adhoc_identity() -> SigningIdentity {
    SigningIdentity {
        identifier: "dev.elcoosp.helloship".to_owned(),
        info_plist: Vec::new(),
        requirements: hbr_sign::empty_requirements().clone(),
        code_resources: None,
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    }
}

/// The digest is OF the unsealed image: a sealed executable digests to
/// its stripped image (the seal itself never counts), the hash is
/// BLAKE3-256 over the exact bytes, and bytes that are not a Mach-O
/// digest as they are.
#[test]
fn a1_t2_the_digest_is_of_the_unsealed_image() {
    let image = execute_image(b"hello from the linux ship lane");
    let sealed = AdhocSigner
        .seal(&image, &adhoc_identity())
        .expect("the image seals")
        .sealed;
    assert_ne!(sealed, image, "the seal changed the bytes");
    let stripped = strip_signature(&sealed).expect("the seal strips");

    let unsealed = pre_signature_digest(&image).expect("the image digests");
    let resealed = pre_signature_digest(&sealed).expect("the sealed image digests");
    assert_eq!(
        resealed,
        Digest::of_bytes(&stripped).to_hex(),
        "the digest is of the stripped image"
    );
    let other = AdhocSigner
        .seal(&execute_image(b"another payload"), &adhoc_identity())
        .expect("the image seals")
        .sealed;
    assert_ne!(
        pre_signature_digest(&other).expect("digests"),
        resealed,
        "a different program digests differently"
    );
    assert_eq!(unsealed, Digest::of_bytes(&image).to_hex());
    assert_eq!(unsealed.len(), 64, "BLAKE3-256 hex");
    assert_ne!(
        resealed,
        Digest::of_bytes(&sealed).to_hex(),
        "the sealed bytes themselves are not what digests"
    );
    assert_eq!(
        pre_signature_digest(b"not a mach-o").expect("plain bytes digest"),
        Digest::of_bytes(b"not a mach-o").to_hex(),
        "bytes without an image digest as they are"
    );
}

/// The gate passes equal digests and refuses a mismatch typed with
/// both digests in the message (the comparison the T4 job runs).
#[test]
fn a1_t2_the_gate_passes_equal_digests_and_refuses_a_mismatch_typed() {
    let linux = pre_signature_digest(&execute_image(b"same payload")).expect("digests");
    let macos = pre_signature_digest(&execute_image(b"same payload")).expect("digests");
    let other = pre_signature_digest(&execute_image(b"other payload")).expect("digests");

    assert_eq!(
        compare_identity(&linux, &macos),
        IdentityComparison {
            linux: linux.clone(),
            macos: macos.clone(),
            identical: true,
        }
    );
    assert!(!compare_identity(&linux, &other).identical);
    assert!(
        require_identity(&linux, &macos)
            .expect("equal digests pass")
            .identical
    );

    let error = require_identity(&linux, &other).expect_err("differing digests refuse");
    assert_eq!(
        error,
        DistError::ShipIdentityMismatch {
            linux: linux.clone(),
            macos: other.clone(),
        }
    );
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-1530");
    assert!(
        diagnostic.message().contains(&linux) && diagnostic.message().contains(&other),
        "{}",
        diagnostic.message()
    );
}

/// An image whose header does not read refuses typed before any digest.
#[test]
fn a1_t2_a_malformed_image_refuses_typed() {
    // The header still declares two load commands; the file ends before
    // the first one does.
    let image = execute_image(b"truncated");
    let malformed = &image[..40];
    let error = pre_signature_digest(malformed).expect_err("a malformed image refuses");
    assert!(
        matches!(error, DistError::IdentitySourceUnreadable { .. }),
        "{error}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-1529");
}
