//! Page-hash verification (HM-78 A4: "An injected page-hash mismatch is
//! reported by hbr-sign verify") with parity to the peregrine
//! `pgr-verify` page-hash semantics (docs/contracts/peregrine.md,
//! docs/HM-13-SIGN.md §3.3): 4096-byte pages hashed exactly as-is, the
//! final partial page hashed over its own length, no pages past the code
//! extent. A mismatch is reported as data ([`VerifyReport`]) — the
//! structure still parses, so the report names what changed instead of
//! failing the parse.

use hbr_diag::{Code, Diagnostic};
use sha2::{Digest, Sha256};

use crate::blob::{
    CSSLOT_CODEDIRECTORY, CSSLOT_DER_ENTITLEMENTS, CSSLOT_ENTITLEMENTS, CSSLOT_REQUIREMENTS,
    CSSLOT_SIGNATURESLOT, SuperBlob,
};
use crate::code_directory::{CodeDirectory, page_hashes, special_hash};
use crate::embedded;
use crate::error::{SignError, SignResult};

/// The 1-based diagnostic codes of the verifier, per the append-only
/// registry (the HM-78 HBR-14xx block).
mod codes {
    /// `HBR-1401`: a code page hash does not match the sealed bytes.
    pub const PAGE_MISMATCH: u16 = 1401;
    /// `HBR-1402`: a special-slot hash does not match its payload.
    pub const SPECIAL_MISMATCH: u16 = 1402;
}

/// One verification mismatch: the sealed bytes differ from what the
/// signature covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyMismatch {
    /// The hash of code page `page` does not match the sealed bytes.
    Page {
        /// The 0-based page index inside the code extent.
        page: u32,
    },
    /// The hash of special slot −`slot` does not match the payload the
    /// blob carries for it.
    Special {
        /// The slot number (the magnitude of Apple's negative index).
        slot: u32,
    },
}

impl VerifyMismatch {
    /// The registry diagnostic for surfacing this mismatch (HBR-1401
    /// page hashes, HBR-1402 special slots — append-only registry).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            VerifyMismatch::Page { page } => Diagnostic::new(
                Code::new(codes::PAGE_MISMATCH),
                format!("code page {page} hash mismatch"),
                "the executable bytes under the seal changed after signing; re-sign the \
                 image (or re-seal the bundle) and verify again",
            ),
            VerifyMismatch::Special { slot } => Diagnostic::new(
                Code::new(codes::SPECIAL_MISMATCH),
                format!("special slot \u{2212}{slot} hash mismatch"),
                "the identity payload the slot covers changed after signing; re-sign the \
                 image (or re-seal the bundle) and verify again",
            ),
        }
    }
}

/// The verification report of one sealed executable image: the identity
/// it carries, the slot counts, and every mismatch the re-hash found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyReport {
    /// The `CodeDirectory` identifier of the seal.
    pub identifier: String,
    /// The number of code-slot page hashes the directory carries.
    pub code_slots: u32,
    /// The number of special-slot hashes the directory carries.
    pub special_slots: u32,
    /// Every mismatch, page slots first (ascending page order), then
    /// special slots (ascending slot order).
    pub mismatches: Vec<VerifyMismatch>,
    /// The CMS verification of the signature slot (A1): defaulted for an
    /// ad-hoc empty wrapper, the cryptographic facts for a real CMS.
    pub cms: crate::cms::CmsVerification,
}

/// Verifies a sealed executable image (A4): the code extent is re-hashed
/// page by page against the `CodeDirectory`, and every special slot whose
/// payload the blob carries (requirements −2, entitlements −5, DER
/// entitlements −7) is re-hashed against its directory hash. Slots the
/// blob does not carry (the `Info.plist` and `CodeResources` live in the
/// bundle tree, not the image) are the bundle re-seal's parity, not the
/// image verifier's.
///
/// # Errors
///
/// [`SignError::MalformedSignature`] when the image carries no
/// parseable signature (the verifier reports mismatches, never guesses
/// through unparseable structure).
pub fn verify_image(executable: &[u8]) -> SignResult<VerifyReport> {
    let bad = |detail: String| SignError::MalformedSignature { detail };
    let region = embedded::resolve(executable)?;
    let code_len = region.code_len as usize;
    let blob_bytes = executable.get(code_len..).ok_or_else(|| {
        bad(format!(
            "the code extent {code_len} exceeds the {} executable bytes",
            executable.len()
        ))
    })?;
    if blob_bytes.is_empty() {
        return Err(bad("the image carries no signature blob".to_owned()));
    }
    let blob = SuperBlob::parse(blob_bytes)?;
    let directory_bytes = blob
        .slot(CSSLOT_CODEDIRECTORY)
        .ok_or_else(|| bad("the signature blob carries no CodeDirectory slot".to_owned()))?;
    let directory = CodeDirectory::parse(directory_bytes)?;

    let mut mismatches = Vec::new();
    let expected_pages = page_hashes(&executable[..code_len]);
    let page_count = expected_pages.len().max(directory.code_slots.len());
    for page in 0..page_count {
        let expected = expected_pages.get(page).copied();
        let carried = directory.code_slots.get(page).copied();
        if expected != carried {
            mismatches.push(VerifyMismatch::Page {
                page: u32::try_from(page).map_err(|_| {
                    bad("the page index exceeds the 32-bit slot numbering".to_owned())
                })?,
            });
        }
    }
    // The special slots whose payload the blob itself carries; the
    // zero-filled −4/−6 gap positions are absent from both sides.
    for (kind, slot) in [
        (CSSLOT_REQUIREMENTS, 2_u32),
        (CSSLOT_ENTITLEMENTS, 5_u32),
        (CSSLOT_DER_ENTITLEMENTS, 7_u32),
    ] {
        let Some(payload) = blob.slot(kind) else {
            continue;
        };
        let digest = special_hash(payload);
        let carried = directory
            .special
            .iter()
            .find(|(special, _)| special.slot() == slot)
            .map(|(_, hash)| *hash);
        if carried != Some(digest) {
            mismatches.push(VerifyMismatch::Special { slot });
        }
    }
    // The CMS verification (A1): a real signature slot unwraps to a CMS
    // SignedData and verifies against the CodeDirectory digest; the
    // ad-hoc empty wrapper (8 bytes) carries no CMS and the fields stay
    // defaulted. A malformed CMS errors (P2); a chain gap or a bad
    // signature is reported in the fields, never hidden.
    let signature_slot = blob.slot(CSSLOT_SIGNATURESLOT).unwrap_or(&[]);
    let cms = if signature_slot.len() > 8 {
        let digest: [u8; 32] = Sha256::digest(directory_bytes).into();
        crate::cms::verify_cms(crate::cms::unwrap_blob_wrapper(signature_slot)?, &digest)?
    } else {
        crate::cms::CmsVerification::default()
    };
    Ok(VerifyReport {
        identifier: directory.identifier,
        code_slots: embedded::narrow(directory.code_slots.len())?,
        special_slots: embedded::narrow(directory.special.len())?,
        mismatches,
        cms,
    })
}
