//! Ad-hoc and identity code-signature sealing for hobereau (HM-13
//! heritage, completed by HM-78, extended by HM-80): parse, build, verify
//! and re-seal `CS_SuperBlob`/`CS_CodeDirectory` signatures — the
//! [`Signer`] seam with [`AdhocSigner`] and [`IdentitySigner`], the
//! identity sources ([`crate::identity::CodeSignIdentity`] from PKCS#12
//! or PEM in Rust), the CMS emission and verification
//! ([`crate::cms::emit_cms`]/[`crate::cms::verify_cms`]), the embedded
//! Mach-O edits ([`strip_signature`]/[`append_signature`]), the
//! page-hash verifier ([`verify_image`]) and the deterministic bundle
//! re-seal ([`crate::reseal::reseal`]). Notarization stays fenced (ADR-0026
//! records the no-go on the apple-codesign dependency and the in-house
//! subset decision).
//!
//! Plan pins, quoted verbatim from `milestones/HM-78.md` and
//! `milestones/HM-80.md`:
//!
//! > **A1** "A mutated bundle re-seals to a blob that codesign --verify
//! > --strict accepts (T3) and matches golden blob structure (T2)."
//! > **A2** "Re-signing is deterministic: ad-hoc signatures contain no
//! > timestamps."
//! > **A3** "Parsing then re-serializing an existing superblob without
//! > changes is byte-identical."
//! > **A4** "An injected page-hash mismatch is reported by hbr-sign
//! > verify."
//!
//! > **A1** (HM-80) "A binary signed with a PKCS#12 identity verifies
//! > against its embedded certificate chain without Keychain access (T2
//! > with a test CA; T3 against codesign --verify)."
//! > **A2** (HM-80) "DER entitlements and XML entitlements agree for the
//! > fixture entitlements (golden)."
//! > **A3** (HM-80) "The designated requirement compiles to the same blob
//! > as codesign for the standard templates (golden from recorded
//! > codesign)."
//! > **A4** (HM-80) "Two signed builds differ only in CMS signing-time
//! > and signature bytes; the diff tool names exactly those regions."
//! > **A5** (HM-80) "Private key material never appears in logs,
//! > journals or CAS (redaction test)."

pub mod blob;
pub mod cms;
pub mod code_directory;
pub mod code_resources;
pub mod deep;
pub mod diff;
pub mod embedded;
pub mod entitlements;
pub mod error;
pub mod identity;
pub mod profile;
pub mod provisioning;
pub mod requirements;
pub mod reseal;
pub mod signer;
pub mod timestamp;
pub mod verify;

pub use blob::{
    CSMAGIC_BLOBWRAPPER, CSMAGIC_CODEDIRECTORY, CSMAGIC_EMBEDDED_ENTITLEMENTS,
    CSMAGIC_EMBEDDED_SIGNATURE, CSMAGIC_REQUIREMENTS, CSSLOT_CODEDIRECTORY,
    CSSLOT_DER_ENTITLEMENTS, CSSLOT_ENTITLEMENTS, CSSLOT_REQUIREMENTS, CSSLOT_SIGNATURESLOT, Slot,
    SuperBlob, empty_adhoc_wrapper, empty_requirements,
};
pub use cms::CmsVerification;
pub use code_directory::{
    CD_VERSION, CS_ADHOC, CS_EXECSEG_MAIN_BINARY, CS_HASHTYPE_SHA256, CS_RUNTIME, CodeDirectory,
    SpecialSlot, page_hashes, special_hash,
};
pub use code_resources::{NestedCode, ResourceEntry};
pub use deep::{
    ADHOC_IDENTITY_TAG, ComponentKind, ComponentSeal, DeepComponent, DeepSealCache,
    DeepSealOptions, DeepSealReport, SealOutcome, deep_reseal, discover_components,
    sign_action_key, signing_order,
};
pub use diff::SignatureDiff;
pub use embedded::{CodeRegion, MachOImageInfo, SealMechanism, append_signature, strip_signature};
pub use entitlements::{DerPlistValue, decode_der_entitlements, encode_der_entitlements};
pub use error::{SignError, SignResult};
pub use identity::{CodeSignIdentity, IdentityKey};
pub use profile::{
    ProfileDocument, parse_profile_document, profile_cms_content, seal_profile_document,
    verify_profile_cms,
};
pub use provisioning::{
    CandidateReport, MatchRequest, MatchRule, RuleRefusal, explain_json, match_profile,
    match_profiles, validate_entitlements,
};
pub use requirements::{
    DesignatedRequirementTemplate, MatchExpression, RequirementExpression,
    compiled_designated_requirement,
};
pub use reseal::{ResealReport, reseal, reseal_flat};
pub use signer::{AdhocSigner, IdentitySigner, SealedImage, Signer, SigningIdentity};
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
