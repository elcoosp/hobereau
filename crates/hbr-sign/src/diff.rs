//! The signature diff tool (HM-80 A4): "Two signed builds differ only
//! in CMS signing-time and signature bytes; the diff tool names exactly
//! those regions." Two seals of the same image and identity share every
//! slot byte except the signature slot; inside the two CMS blobs the
//! signed attributes differ only in `signingTime` and the signature
//! value. This module names the regions that differ — and refuses to
//! call a diff "signature-only" when the code or special slots moved
//! (that would hide a real content change).

use der::{Decode as _, Encode as _};

use crate::blob::{
    CSSLOT_CODEDIRECTORY, CSSLOT_DER_ENTITLEMENTS, CSSLOT_ENTITLEMENTS, CSSLOT_REQUIREMENTS,
    CSSLOT_SIGNATURESLOT, SuperBlob,
};
use crate::error::{SignError, SignResult};

/// The result of diffing two signed images. The named regions are the
/// pin's answer: exactly `CMS signing-time` and `CMS signature value`
/// when the two seals differ only where an identity seal must.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureDiff {
    /// Whether the CodeDirectory slots are byte-identical (the code
    /// extent and the identity payloads).
    pub code_slots_equal: bool,
    /// Whether the special slots (requirements −2, entitlements −5, DER
    /// entitlements −7) are byte-identical.
    pub special_slots_equal: bool,
    /// The CMS regions that differ, in canonical order (`CMS
    /// signing-time` first, then `CMS signature value`).
    named: Vec<&'static str>,
}

impl SignatureDiff {
    /// Diffs two sealed images. Both must parse as embedded signatures.
    ///
    /// # Errors
    ///
    /// [`SignError::MalformedSignature`] when either image carries no
    /// parseable blob, [`SignError::CmsMalformed`] when a signature slot
    /// does not unwrap to a CMS.
    pub fn diff(first: &[u8], second: &[u8]) -> SignResult<Self> {
        let bad = |detail: String| SignError::MalformedSignature { detail };
        let malformed = |detail: String| SignError::CmsMalformed { detail };
        let first_blob = Self::blob(first, &bad)?;
        let second_blob = Self::blob(second, &bad)?;
        let code_slots_equal = Self::slot_equal(&first_blob, &second_blob, CSSLOT_CODEDIRECTORY);
        let special_slots_equal = Self::slot_equal(&first_blob, &second_blob, CSSLOT_REQUIREMENTS)
            && Self::slot_equal(&first_blob, &second_blob, CSSLOT_ENTITLEMENTS)
            && Self::slot_equal(&first_blob, &second_blob, CSSLOT_DER_ENTITLEMENTS);
        let first_cms = crate::cms::unwrap_blob_wrapper(
            first_blob
                .slot(CSSLOT_SIGNATURESLOT)
                .ok_or_else(|| bad("the first seal carries no signature slot".to_owned()))?,
        )
        .map_err(|error| malformed(error.to_string()))?;
        let second_cms = crate::cms::unwrap_blob_wrapper(
            second_blob
                .slot(CSSLOT_SIGNATURESLOT)
                .ok_or_else(|| bad("the second seal carries no signature slot".to_owned()))?,
        )
        .map_err(|error| malformed(error.to_string()))?;
        let mut named = Vec::new();
        let (first_time, first_sig) = Self::cms_regions(first_cms, &malformed)?;
        let (second_time, second_sig) = Self::cms_regions(second_cms, &malformed)?;
        if first_time != second_time {
            named.push("CMS signing-time");
        }
        if first_sig != second_sig {
            named.push("CMS signature value");
        }
        Ok(Self {
            code_slots_equal,
            special_slots_equal,
            named,
        })
    }

    /// The named regions, in canonical order.
    #[must_use]
    pub fn named_regions(&self) -> Vec<&'static str> {
        self.named.clone()
    }

    /// Parses the embedded signature blob of one image.
    fn blob(executable: &[u8], bad: &dyn Fn(String) -> SignError) -> SignResult<SuperBlob> {
        let region = crate::embedded::resolve(executable)?;
        let bytes = executable
            .get(region.code_len as usize..)
            .ok_or_else(|| bad("the code extent exceeds the executable bytes".to_owned()))?;
        SuperBlob::parse(bytes).map_err(|error| bad(error.to_string()))
    }

    /// Whether one slot kind is byte-identical in both blobs (missing
    /// slots compare equal only when both miss it).
    fn slot_equal(first: &SuperBlob, second: &SuperBlob, kind: u32) -> bool {
        match (first.slot(kind), second.slot(kind)) {
            (Some(a), Some(b)) => {
                // The CodeDirectory carries page hashes whose length
                // depends only on the code extent; byte equality is the
                // real question (no re-hash games).
                a == b
            }
            (None, None) => true,
            _ => false,
        }
    }

    /// Extracts the (signing-time, signature-value) region bytes from
    /// one CMS: the `signingTime` attribute value and the
    /// `SignatureValue` octets. Byte equality over these two decides the
    /// named regions; a re-seal with a fresh clock changes the signing
    /// time, and the deterministic-key signature over the changed
    /// attributes changes with it (A4).
    fn cms_regions(
        cms_der: &[u8],
        malformed: &dyn Fn(String) -> SignError,
    ) -> SignResult<(Vec<u8>, Vec<u8>)> {
        let content_info = cms::content_info::ContentInfo::from_der(cms_der)
            .map_err(|error| malformed(format!("the CMS does not parse: {error}")))?;
        let signed_data = content_info
            .content
            .decode_as::<cms::signed_data::SignedData>()
            .map_err(|error| malformed(format!("the SignedData does not parse: {error}")))?;
        let signer_info = signed_data
            .signer_infos
            .0
            .iter()
            .next()
            .cloned()
            .ok_or_else(|| malformed("the CMS carries no signer info".to_owned()))?;
        let signing_time = signer_info
            .signed_attrs
            .as_ref()
            .map(|attrs| {
                attrs
                    .iter()
                    .find(|attribute| attribute.oid == crate::cms::ID_SIGNING_TIME_OID)
                    .map(|attribute| {
                        attribute
                            .values
                            .iter()
                            .flat_map(|value| value.to_der())
                            .next()
                            .unwrap_or_default()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let signature = signer_info.signature.as_bytes().to_vec();
        Ok((signing_time, signature))
    }
}
