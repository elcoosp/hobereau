//! Runnable demo of HM-78 (`hbr-sign` I): the ad-hoc sealing of a Mach-O
//! executable image through the [`Signer`] seam, the page-hash
//! verification of the sealed image, and the strip → re-append round
//! trip. The image is a synthetic arm64 fixture (no host toolchain, no
//! Apple tool is invoked — the whole demo runs on Linux with fakes).
//!
//! Run: `cargo run -p hbr-sign --example sign_adhoc`

use hbr_sign::{AdhocSigner, Signer, SigningIdentity, SuperBlob, strip_signature, verify_image};

fn main() {
    // A synthetic little-endian arm64 `MH_EXECUTE` image: header page
    // (header + `__TEXT`/`__LINKEDIT` segment commands + zero padding)
    // and a `__LINKEDIT` payload. No `LC_CODE_SIGNATURE` — the seal takes
    // the strip → re-append path and inserts one.
    let image = macho_execute_image(b"executable payload bytes for the sign_adhoc demo\n");
    println!(
        "image: {} bytes (header page + __LINKEDIT payload), no signature region",
        image.len()
    );

    // The identity the seal covers: identifier + the special-slot
    // payloads (Info.plist −1, requirements −2, CodeResources −3).
    let identity = SigningIdentity {
        identifier: "dev.elcoosp.hello".to_owned(),
        info_plist: b"<plist><dict><key>CFBundleIdentifier</key>\
                      <string>dev.elcoosp.hello</string></dict></plist>"
            .to_vec(),
        requirements: hbr_sign::empty_requirements(),
        code_resources: Some(b"<plist version=\"1.0\"><dict/></plist>".to_vec()),
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    };

    // Seal: deterministic, timestamp-free (A2), zero tool invocations.
    let signer = AdhocSigner;
    let sealed = signer.seal(&image, &identity).expect("the image seals");
    println!(
        "sealed: {} bytes, mechanism {:?}, blob sha256 {}",
        sealed.sealed.len(),
        sealed.mechanism,
        sealed.blob_sha256
    );
    let info = sealed.image_info.as_ref().expect("a Mach-O image");
    println!(
        "load command: LC_CODE_SIGNATURE dataoff {} datasize {} (ncmds {}, sizeofcmds {})",
        info.dataoff, info.datasize, info.ncmds, info.sizeofcmds
    );
    println!(
        "__LINKEDIT resized: filesize {} vmsize {} (page-aligned)",
        info.linkedit_filesize, info.linkedit_vmsize
    );

    // Verify (A4 parity semantics): a clean seal reports no mismatches.
    let clean = verify_image(&sealed.sealed).expect("the clean seal verifies");
    println!(
        "verify: identifier {}, {} code slots, {} special slots, {} mismatches",
        clean.identifier,
        clean.code_slots,
        clean.special_slots,
        clean.mismatches.len()
    );

    // Inject a page-hash mismatch: flip one byte under the seal. The
    // verifier reports the exact page with the HBR-1401 diagnostic.
    let mut tampered = sealed.sealed.clone();
    tampered[4096 + 17] ^= 0xFF;
    let report = verify_image(&tampered).expect("the structure still parses");
    for mismatch in &report.mismatches {
        let diagnostic = mismatch.diagnostic();
        println!(
            "verify: {} {} — remediation: {}",
            diagnostic.code(),
            diagnostic.message(),
            diagnostic.remediation()
        );
    }

    // Determinism (A2): the same image and identity seal to the same
    // bytes, every time.
    let again = signer.seal(&image, &identity).expect("the image re-seals");
    println!(
        "re-signing is deterministic: {}",
        if again.sealed == sealed.sealed {
            "byte-identical"
        } else {
            "NOT identical (a bug)"
        }
    );

    // Strip → re-append round trip: the strip is the exact inverse of
    // the seal's re-append.
    let stripped = strip_signature(&sealed.sealed).expect("the seal strips");
    println!(
        "strip round trip: {}",
        if stripped == image {
            "the original image bytes are restored"
        } else {
            "MISMATCH (a bug)"
        }
    );

    // The blob structure of the seal (A1's T2 shape): the ascending slot
    // index of the embedded SuperBlob.
    let blob_bytes = info
        .signature_bytes(&sealed.sealed)
        .expect("the signature extent");
    let kinds: Vec<u32> = SuperBlob::parse(blob_bytes)
        .expect("the blob parses")
        .slots
        .iter()
        .map(|slot| slot.kind)
        .collect();
    println!("blob slots: {kinds:#x?}");
}

/// Builds the synthetic `MH_EXECUTE` image the demo seals (the same
/// shape the HM-78 T2 fixtures use).
fn macho_execute_image(payload: &[u8]) -> Vec<u8> {
    const SEGMENT_SIZE: u32 = 72;
    const PAGE: usize = 4096;
    let mut out = Vec::with_capacity(PAGE + payload.len());
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // cputype arm64
    out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
    out.extend_from_slice(&2_u32.to_le_bytes()); // filetype MH_EXECUTE
    out.extend_from_slice(&2_u32.to_le_bytes()); // ncmds
    out.extend_from_slice(&(SEGMENT_SIZE * 2).to_le_bytes()); // sizeofcmds
    out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    for (name, maxprot) in [("__TEXT", 5_u32), ("__LINKEDIT", 1_u32)] {
        out.extend_from_slice(&0x19_u32.to_le_bytes()); // LC_SEGMENT_64
        out.extend_from_slice(&SEGMENT_SIZE.to_le_bytes());
        let mut segname = [0_u8; 16];
        segname[..name.len()].copy_from_slice(name.as_bytes());
        out.extend_from_slice(&segname);
        let vmsize = if name == "__TEXT" {
            PAGE
        } else {
            // The arm64 16 KiB page the re-seal's `__LINKEDIT` resize
            // aligns to.
            payload.len().div_ceil(0x4000) * 0x4000
        };
        out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // vmaddr
        out.extend_from_slice(&u64::try_from(vmsize).expect("fits").to_le_bytes());
        out.extend_from_slice(&(PAGE as u64).to_le_bytes()); // fileoff
        out.extend_from_slice(
            &u64::try_from(if name == "__TEXT" {
                PAGE
            } else {
                payload.len()
            })
            .expect("fits")
            .to_le_bytes(), // filesize
        );
        out.extend_from_slice(&maxprot.to_le_bytes()); // maxprot
        out.extend_from_slice(&maxprot.to_le_bytes()); // initprot
        out.extend_from_slice(&0_u32.to_le_bytes()); // nsects
        out.extend_from_slice(&0_u32.to_le_bytes()); // flags
    }
    out.resize(PAGE, 0);
    out.extend_from_slice(payload);
    out
}
