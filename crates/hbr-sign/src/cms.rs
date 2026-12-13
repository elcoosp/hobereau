//! The CMS signature (HM-80 scope: "CMS signature with optional RFC 3161
//! timestamp"): the detached `SignedData` over the `CodeDirectory` hash,
//! emitted and verified with the RustCrypto `cms`/`der` types (the
//! external crate's types, not a mirror). The signed attributes carry
//! the content type, the message digest (SHA-256 over the CodeDirectory
//! bytes) and the signing time; the signature rides the
//! [`crate::blob::CSMAGIC_BLOBWRAPPER`] slot exactly as ad-hoc sealing
//! rides the empty one.

use der::asn1::{ObjectIdentifier, OctetString, SetOfVec};
use der::{Any, Decode, Encode, Tag};
use sha2::Sha256;
use x509_cert::attr::{Attribute, Attributes};
use x509_cert::certificate::Certificate;
use x509_cert::name::Name;

use crate::error::{SignError, SignResult};
use crate::identity::{CodeSignIdentity, IdentityKey};

/// The CMS `signedData` content type (RFC 5652).
const ID_SIGNED_DATA_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
/// The CMS `data` content type — the detached content's type.
pub(crate) const ID_DATA_OID: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
/// The SHA-256 digest algorithm OID (RFC 5912).
const ID_SHA256_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
/// The `contentType` signed attribute OID (RFC 5652 §11.1).
const ID_CONTENT_TYPE_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
/// The `messageDigest` signed attribute OID (RFC 5652 §11.2).
const ID_MESSAGE_DIGEST_OID: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
/// The `signingTime` signed attribute OID (RFC 5652 §11.3).
pub(crate) const ID_SIGNING_TIME_OID: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.5");
/// The ECDSA-with-SHA256 signature algorithm OID (RFC 5758).
const ID_ECDSA_WITH_SHA256_OID: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
/// The SHA256-with-RSA-encryption signature algorithm OID (RFC 8017).
const ID_SHA256_WITH_RSA_OID: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
/// The EC public-key algorithm OID (RFC 5480) — selects the verifier.
const EC_PUBLIC_KEY_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
/// The RSA public-key algorithm OID (RFC 8017) — selects the verifier.
const RSA_ENCRYPTION_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");

/// The outcome of verifying one CMS signature blob against the
/// CodeDirectory hash. The cryptographic facts only — expiry is a
/// warning, never a silent pass, and a chain gap is reported, never
/// hidden (A1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CmsVerification {
    /// Whether the CMS carries a real signature (false for the ad-hoc
    /// empty wrapper).
    pub cms_present: bool,
    /// Whether the signed attributes verify under the signer
    /// certificate's public key.
    pub signature_valid: bool,
    /// Whether the `messageDigest` signed attribute covers the
    /// CodeDirectory hash.
    pub directory_hash_matched: bool,
    /// Whether the leaf's issuer chain resolves inside the embedded
    /// certificates and every link's signature verifies.
    pub chain_verified: bool,
    /// The expiry warnings (`HBR-1409` texts): certificates whose
    /// validity window does not cover the current time.
    pub expiry_warnings: Vec<String>,
    /// The SHA-1 fingerprint of the signer certificate DER (the codesign
    /// identity naming convention), when a leaf is present.
    pub signer_fingerprint: Option<String>,
}

/// Builds the signed attributes over `directory_digest` (the SHA-256 of
/// the CodeDirectory bytes) at `signing_time_unix`. Attribute order is
/// the DER SET order (ascending encoded TLVs): contentType,
/// messageDigest, signingTime.
fn signed_attributes(
    directory_digest: &[u8; 32],
    signing_time_unix: u64,
) -> SignResult<Attributes> {
    let malformed = |detail: String| SignError::CmsMalformed { detail };
    let content_type = Attribute {
        oid: ID_CONTENT_TYPE_OID,
        values: single_value(any_value(
            Tag::ObjectIdentifier,
            ID_DATA_OID.as_bytes(),
            &malformed,
        )?)?,
    };
    let message_digest = Attribute {
        oid: ID_MESSAGE_DIGEST_OID,
        values: single_value(any_value(Tag::OctetString, directory_digest, &malformed)?)?,
    };
    let moment =
        der::DateTime::from_unix_duration(std::time::Duration::from_secs(signing_time_unix))
            .and_then(der::asn1::UtcTime::from_date_time)
            .map_err(|error| {
                malformed(format!(
                    "the signing time is out of the UTCTime range: {error}"
                ))
            })?;
    let moment_der = moment
        .to_der()
        .map_err(|error| malformed(format!("the signing time does not encode: {error}")))?;
    let moment_content = &moment_der[der_header_len(&moment_der)..];
    let signing_time = Attribute {
        oid: ID_SIGNING_TIME_OID,
        values: single_value(any_value(Tag::UtcTime, moment_content, &malformed)?)?,
    };
    // DER SET OF order: ascending encoded TLVs — contentType <
    // messageDigest < signingTime.
    let mut attrs = SetOfVec::new();
    for attribute in [content_type, message_digest, signing_time] {
        attrs
            .insert(attribute)
            .map_err(|error| malformed(format!("the signed attributes do not sort: {error}")))?;
    }
    Ok(attrs)
}

/// Builds one owned `Any` from a tag and its content bytes (the `Any`
/// constructor wants `Into<Box<[u8]>>`).
fn any_value(tag: Tag, content: &[u8], malformed: &dyn Fn(String) -> SignError) -> SignResult<Any> {
    Any::new(tag, content.to_vec())
        .map_err(|error| malformed(format!("the attribute value does not encode: {error}")))
}

/// Wraps one value into a single-element `SetOfVec` (the attribute value
/// set; every attribute carries exactly one).
fn single_value(value: Any) -> SignResult<SetOfVec<Any>> {
    let malformed = |detail: String| SignError::CmsMalformed { detail };
    let mut set = SetOfVec::new();
    set.insert(value)
        .map_err(|error| malformed(format!("the attribute value does not sort: {error}")))?;
    Ok(set)
}

/// Emits the CMS DER for one seal: a detached `SignedData` (the content
/// is the CodeDirectory hash, carried by the `messageDigest` attribute)
/// with the identity's chain embedded and one signer info. The
/// signing time rides the clock seam, never a wall clock inside the
/// crypto (A4's second build differs exactly here plus the signature).
///
/// # Errors
///
/// [`SignError::CmsMalformed`] when any encoding step fails,
/// [`SignError::CmsSignatureInvalid`] when the key rejects the signed
/// attributes.
pub fn emit_cms(
    identity: &CodeSignIdentity,
    directory_digest: &[u8; 32],
    signing_time_unix: u64,
) -> SignResult<Vec<u8>> {
    let malformed = |detail: String| SignError::CmsMalformed { detail };
    let leaf = identity.leaf();
    let attrs = signed_attributes(directory_digest, signing_time_unix)?;
    // RFC 5652 §5.4: the signature covers the DER encoding of the SET
    // OF Attribute — the universal SET tag, not the [0] IMPLICIT one the
    // SignerInfo field carries. `Attributes` is a `SetOfVec` alias, so
    // its own `to_der` is exactly the signed bytes.
    let signed_bytes = attrs
        .to_der()
        .map_err(|error| malformed(format!("the signed attributes do not encode: {error}")))?;
    let signature = identity.key().sign(&signed_bytes)?;
    let signature_algorithm = match identity.key() {
        IdentityKey::EcdsaP256(_) => ID_ECDSA_WITH_SHA256_OID,
        IdentityKey::RsaPkcs1Sha256(_) => ID_SHA256_WITH_RSA_OID,
    };
    let signer_info = cms::signed_data::SignerInfo {
        version: cms::content_info::CmsVersion::V1,
        sid: cms::signed_data::SignerIdentifier::IssuerAndSerialNumber(
            cms::cert::IssuerAndSerialNumber {
                issuer: leaf.tbs_certificate.issuer.clone(),
                serial_number: leaf.tbs_certificate.serial_number.clone(),
            },
        ),
        digest_alg: spki::AlgorithmIdentifierOwned {
            oid: ID_SHA256_OID,
            parameters: None,
        },
        signed_attrs: Some(attrs),
        signature_algorithm: spki::AlgorithmIdentifierOwned {
            oid: signature_algorithm,
            parameters: None,
        },
        signature: OctetString::new(signature)
            .map_err(|error| malformed(format!("the signature is too long: {error}")))?,
        unsigned_attrs: None,
    };
    let mut digest_algorithms = SetOfVec::new();
    digest_algorithms
        .insert(spki::AlgorithmIdentifierOwned {
            oid: ID_SHA256_OID,
            parameters: None,
        })
        .map_err(|error| malformed(format!("the digest algorithm set does not sort: {error}")))?;
    let mut certificates = SetOfVec::new();
    for certificate in &identity.chain {
        certificates
            .insert(cms::cert::CertificateChoices::Certificate(
                certificate.clone(),
            ))
            .map_err(|error| malformed(format!("the certificate set does not sort: {error}")))?;
    }
    let signed_data = cms::signed_data::SignedData {
        version: cms::content_info::CmsVersion::V1,
        digest_algorithms,
        encap_content_info: cms::signed_data::EncapsulatedContentInfo {
            econtent_type: ID_DATA_OID,
            econtent: None,
        },
        certificates: Some(cms::signed_data::CertificateSet(certificates)),
        crls: None,
        signer_infos: cms::signed_data::SignerInfos({
            let mut set = SetOfVec::new();
            set.insert(signer_info)
                .map_err(|error| malformed(format!("the signer info does not sort: {error}")))?;
            set
        }),
    };
    let signed_data_der = signed_data
        .to_der()
        .map_err(|error| malformed(format!("the SignedData does not encode: {error}")))?;
    let content_info = cms::content_info::ContentInfo {
        content_type: ID_SIGNED_DATA_OID,
        content: Any::new(
            Tag::Sequence,
            &signed_data_der[der_header_len(&signed_data_der)..],
        )
        .map_err(|error| malformed(format!("the SignedData content does not encode: {error}")))?,
    };
    content_info
        .to_der()
        .map_err(|error| malformed(format!("the CMS ContentInfo does not encode: {error}")))
}

/// The TLV header length of a DER encoding (the `Any` content
/// constructor wants content bytes only; the minimal parse avoids
/// `Header::from_der`'s whole-message validation).
fn der_header_len(der_bytes: &[u8]) -> usize {
    let first = der_bytes[1] as usize;
    if first < 0x80 { 2 } else { 2 + (first & 0x7F) }
}

/// Wraps CMS DER into the signature slot payload: the BlobWrapper magic
/// (`0xfade0b01`), its length, then the CMS bytes.
pub fn blob_wrapper(cms_der: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cms_der.len() + 8);
    out.extend_from_slice(&crate::blob::CSMAGIC_BLOBWRAPPER.to_be_bytes());
    out.extend_from_slice(
        &u32::try_from(cms_der.len() + 8)
            .expect("wrapper fits u32")
            .to_be_bytes(),
    );
    out.extend_from_slice(cms_der);
    out
}

/// Reads the CMS DER out of a signature slot payload (the BlobWrapper
/// header carries the exact length; trailing slot padding is ignored).
///
/// # Errors
///
/// [`SignError::CmsMalformed`] when the wrapper magic or length is
/// wrong.
pub fn unwrap_blob_wrapper(slot: &[u8]) -> SignResult<&[u8]> {
    let malformed = |detail: String| SignError::CmsMalformed { detail };
    if slot.len() < 8 {
        return Err(malformed(
            "the signature slot is shorter than a BlobWrapper".to_owned(),
        ));
    }
    let magic = u32::from_be_bytes([slot[0], slot[1], slot[2], slot[3]]);
    if magic != crate::blob::CSMAGIC_BLOBWRAPPER {
        return Err(malformed(format!(
            "the signature slot magic {magic:#010x} is not a BlobWrapper"
        )));
    }
    let length = u32::from_be_bytes([slot[4], slot[5], slot[6], slot[7]]) as usize;
    if length < 8 || length > slot.len() {
        return Err(malformed(format!(
            "the BlobWrapper length {length} exceeds the slot bytes {}",
            slot.len()
        )));
    }
    Ok(&slot[8..length])
}

/// Verifies one CMS blob against the CodeDirectory digest (A1): the
/// signature over the signed attributes, the message digest coverage,
/// the embedded-chain resolution and the expiry windows. A chain gap or
/// a bad signature is reported in the [`CmsVerification`] — the caller
/// decides what a policy does with it; only unparseable structure
/// errors out.
///
/// # Errors
///
/// [`SignError::CmsMalformed`] when the CMS does not parse.
pub fn verify_cms(cms_der: &[u8], directory_digest: &[u8; 32]) -> SignResult<CmsVerification> {
    let malformed = |detail: String| SignError::CmsMalformed { detail };
    let content_info = cms::content_info::ContentInfo::from_der(cms_der)
        .map_err(|error| malformed(format!("the CMS does not parse: {error}")))?;
    if content_info.content_type != ID_SIGNED_DATA_OID {
        return Err(malformed(format!(
            "the CMS content type {} is not signedData",
            content_info.content_type
        )));
    }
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
    let certs: Vec<Certificate> = signed_data
        .certificates
        .as_ref()
        .map(|set| {
            set.0
                .iter()
                .filter_map(|choice| match choice {
                    cms::cert::CertificateChoices::Certificate(cert) => Some(cert.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let leaf = certs
        .first()
        .cloned()
        .ok_or_else(|| malformed("the CMS embeds no certificates".to_owned()))?;
    // The signed bytes: the signed attributes re-encoded as the
    // universal SET (the RFC 5652 §5.4 bytes).
    let signed_bytes = signer_info
        .signed_attrs
        .as_ref()
        .map(|attrs| attrs.to_der())
        .transpose()
        .map_err(|error| malformed(format!("the signed attributes do not re-encode: {error}")))?
        .ok_or_else(|| malformed("the CMS carries no signed attributes".to_owned()))?;
    // Dispatch the verifier on the leaf's public-key algorithm.
    let spki = &leaf.tbs_certificate.subject_public_key_info;
    let key_bytes = spki.subject_public_key.raw_bytes();
    let signature_valid = match spki.algorithm.oid {
        oid if oid == EC_PUBLIC_KEY_OID => {
            let verifying_key =
                p256::ecdsa::VerifyingKey::from_sec1_bytes(key_bytes).map_err(|error| {
                    malformed(format!("the leaf EC public key does not load: {error}"))
                })?;
            let signature = p256::ecdsa::Signature::from_der(signer_info.signature.as_bytes())
                .map_err(|error| {
                    malformed(format!("the ECDSA signature does not parse: {error}"))
                })?;
            use signature::Verifier as _;
            verifying_key.verify(&signed_bytes, &signature).is_ok()
        }
        oid if oid == RSA_ENCRYPTION_OID => {
            let public_key =
                rsa::pkcs1::DecodeRsaPublicKey::from_pkcs1_der(key_bytes).map_err(|error| {
                    malformed(format!("the leaf RSA public key does not load: {error}"))
                })?;
            let signature = rsa::pkcs1v15::Signature::try_from(signer_info.signature.as_bytes())
                .map_err(|error| malformed(format!("the RSA signature does not parse: {error}")))?;
            let verifying_key = rsa::pkcs1v15::VerifyingKey::<Sha256>::new(public_key);
            use signature::Verifier as _;
            verifying_key.verify(&signed_bytes, &signature).is_ok()
        }
        oid => {
            return Err(malformed(format!(
                "the leaf key algorithm {oid} is unsupported (ECDSA P-256 or RSA)"
            )));
        }
    };
    // The messageDigest attribute must cover the CodeDirectory digest.
    let directory_hash_matched = signer_info
        .signed_attrs
        .as_ref()
        .map(|attrs| {
            attrs.iter().any(|attribute| {
                attribute.oid == ID_MESSAGE_DIGEST_OID
                    && attribute
                        .values
                        .iter()
                        .any(|value| value.value() == directory_digest.as_slice())
            })
        })
        .unwrap_or(false);
    // The chain: every embedded certificate resolves to its issuer
    // inside the set; the walk ends at a self-signed root.
    let chain_verified = chain_verifies(&certs);
    // The expiry windows (warning, never a refusal).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let expiry_warnings = certs
        .iter()
        .filter_map(|certificate| {
            let validity = &certificate.tbs_certificate.validity;
            let subject = certificate.tbs_certificate.subject.to_string();
            if now < validity.not_before.to_unix_duration() {
                Some(format!("HBR-1409: {subject} is not yet valid"))
            } else if now > validity.not_after.to_unix_duration() {
                Some(format!("HBR-1409: {subject} has expired"))
            } else {
                None
            }
        })
        .collect();
    let leaf_der = leaf
        .to_der()
        .map_err(|error| malformed(format!("the leaf certificate does not re-encode: {error}")))?;
    Ok(CmsVerification {
        cms_present: true,
        signature_valid,
        directory_hash_matched,
        chain_verified,
        expiry_warnings,
        signer_fingerprint: Some(sha1_hex(&leaf_der)),
    })
}

/// Whether every embedded certificate (except a self-signed root) has
/// its issuer inside the set AND its TBS signature verifies under that
/// issuer's public key. A set with only the leaf verifies only when the
/// leaf is self-signed — the gap case reports false (A1's chain-gap
/// clause).
fn chain_verifies(certs: &[Certificate]) -> bool {
    for certificate in certs {
        let issuer_der = certificate.tbs_certificate.issuer.to_der();
        let issuer = certs
            .iter()
            .find(|candidate| candidate.tbs_certificate.subject.to_der() == issuer_der);
        let Some(issuer) = issuer else {
            // No issuer inside the set: only acceptable for a self-signed
            // root (issuer == subject).
            if certificate.tbs_certificate.subject.to_der() != issuer_der {
                return false;
            }
            continue;
        };
        let spki = &issuer.tbs_certificate.subject_public_key_info;
        let key_bytes = spki.subject_public_key.raw_bytes();
        let tbs_der = match certificate.tbs_certificate.to_der() {
            Ok(bytes) => bytes,
            Err(_) => return false,
        };
        let signature_bytes = certificate.signature.raw_bytes();
        let ok = match spki.algorithm.oid {
            oid if oid == EC_PUBLIC_KEY_OID => {
                let verifying_key = p256::ecdsa::VerifyingKey::from_sec1_bytes(key_bytes);
                let signature = p256::ecdsa::Signature::from_der(signature_bytes);
                match (verifying_key, signature) {
                    (Ok(key), Ok(sig)) => {
                        use signature::Verifier as _;
                        key.verify(&tbs_der, &sig).is_ok()
                    }
                    _ => false,
                }
            }
            oid if oid == RSA_ENCRYPTION_OID => {
                let public_key = rsa::pkcs1::DecodeRsaPublicKey::from_pkcs1_der(key_bytes);
                let signature = rsa::pkcs1v15::Signature::try_from(signature_bytes);
                match (public_key, signature) {
                    (Ok(pk), Ok(sig)) => {
                        let verifying_key = rsa::pkcs1v15::VerifyingKey::<Sha256>::new(pk);
                        use signature::Verifier as _;
                        verifying_key.verify(&tbs_der, &sig).is_ok()
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// The SHA-1 hex fingerprint (the codesign identity naming convention;
/// SHA-1 is the naming handle, not a security dependency — every
/// verification above is SHA-256 based).
pub(crate) fn sha1_hex(bytes: &[u8]) -> String {
    use sha1::Digest as _;
    let digest = sha1::Sha1::digest(bytes);
    digest.iter().map(|b| format!("{b:02X}")).collect()
}

/// The issuer name of a certificate (the diff and chain helpers share
/// the DER comparison).
pub(crate) fn issuer_name(certificate: &Certificate) -> Name {
    certificate.tbs_certificate.issuer.clone()
}
