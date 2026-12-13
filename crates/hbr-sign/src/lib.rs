//! Ad-hoc code-signature sealing for hobereau (HM-13 heritage, completed
//! by HM-78): parse, build, verify and re-seal
//! `CS_SuperBlob`/`CS_CodeDirectory` signatures — the [`Signer`] seam
//! with [`AdhocSigner`], the embedded Mach-O edits
//! ([`strip_signature`]/[`append_signature`]), the page-hash verifier
//! ([`verify_image`]) and the deterministic bundle re-seal
//! ([`crate::reseal::reseal`]).
//! CMS signing, identities and notarization stay fenced (HM-80; ADR-0026
//! records the no-go on the apple-codesign dependency and the in-house
//! subset decision).
//!
//! Plan pins, quoted verbatim from `milestones/HM-78.md`:
//!
//! > **A1** "A mutated bundle re-seals to a blob that codesign --verify
//! > --strict accepts (T3) and matches golden blob structure (T2)."
//! > **A2** "Re-signing is deterministic: ad-hoc signatures contain no
//! > timestamps."
//! > **A3** "Parsing then re-serializing an existing superblob without
//! > changes is byte-identical."
//! > **A4** "An injected page-hash mismatch is reported by hbr-sign
//! > verify."

pub mod blob;
pub mod code_directory;
pub mod code_resources;
pub mod embedded;
pub mod error;
pub mod reseal;
pub mod signer;
pub mod verify;

pub use blob::{
    CSMAGIC_BLOBWRAPPER, CSMAGIC_CODEDIRECTORY, CSMAGIC_EMBEDDED_ENTITLEMENTS,
    CSMAGIC_EMBEDDED_SIGNATURE, CSMAGIC_REQUIREMENTS, CSSLOT_CODEDIRECTORY,
    CSSLOT_DER_ENTITLEMENTS, CSSLOT_ENTITLEMENTS, CSSLOT_REQUIREMENTS, CSSLOT_SIGNATURESLOT, Slot,
    SuperBlob, empty_adhoc_wrapper, empty_requirements,
};
pub use code_directory::{
    CD_VERSION, CS_ADHOC, CS_EXECSEG_MAIN_BINARY, CS_HASHTYPE_SHA256, CS_RUNTIME, CodeDirectory,
    SpecialSlot, page_hashes, special_hash,
};
pub use code_resources::ResourceEntry;
pub use embedded::{CodeRegion, MachOImageInfo, SealMechanism, append_signature, strip_signature};
pub use error::{SignError, SignResult};
pub use reseal::{ResealReport, reseal};
pub use signer::{AdhocSigner, SealedImage, Signer, SigningIdentity};
pub use verify::{VerifyMismatch, VerifyReport, verify_image};

/// Lowercase hex of a digest (the shared formatting of the reports).
pub(crate) fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
