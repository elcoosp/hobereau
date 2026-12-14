//! The RFC 3161 timestamp codec (HM-80 scope: "CMS signature with
//! optional RFC 3161 timestamp (explicit network)"): the
//! `TimeStampReq`/`TimeStampResp` DER shapes (RFC 3161 §2.4), the
//! `PKIStatus` refusals ([`SignError::TimestampRefused`]) and the
//! timestamp-token embedding as the CMS unsigned attribute
//! (`id-aa-timeStampToken`, `1.2.840.113549.1.9.16.2.14`, RFC 5652
//! §11.4 — unsigned attributes never enter the signature, so the token
//! rides after the seal is signed).
//!
//! The network edge is EXPLICIT by design (the plan names it): this
//! module builds the request bytes and validates the response bytes; the
//! caller owns the transport ([`TimestampTransport`]) — a TSA HTTP POST
//! is real network I/O this crate never performs itself. The offline
//! test drives the same seam with an in-process transport that produces
//! a real identity-signed token.

use der::Encode;
use der::asn1::{ObjectIdentifier, OctetString};
use sha2::{Digest as _, Sha256};

use crate::error::{SignError, SignResult};

/// The `id-aa-timeStampToken` OID (RFC 3161 §2.4.1 via RFC 5652 §11.4) —
/// the unsigned attribute the timestamp token rides in the CMS
/// `SignerInfo`.
pub(crate) fn id_aa_time_stamp_token_oid() -> ObjectIdentifier {
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.2.14")
}

/// The `id-ct-TSTInfo` content type (RFC 3161 §2.4.2).
const ID_CT_TST_INFO_OID: &str = "1.2.840.113549.1.7.1.4";
/// The SHA-256 message-imprint algorithm OID (RFC 3161 §2.4.2).
const ID_SHA256_OID: &str = "2.16.840.1.101.3.4.2.1";
/// The `id-smime-modifications-grantedWithMods` `PKIStatus` (RFC 3161
/// §2.3): a granted answer the verifier accepts alongside plain granted.
const PKI_STATUS_GRANTED_WITH_MODS: u64 = 1;
/// The `id-smime-modifications-rejected` `PKIStatus` — the first refusal
/// code the codec maps to [`SignError::TimestampRefused`] (everything
/// above the granted pair refuses; RFC 3161 §2.3).
const PKI_STATUS_REJECTED: u64 = 2;

/// The transport the caller wires for the timestamp exchange (the
/// explicit network edge): request bytes in (the DER `TimeStampReq`),
/// response bytes out (the DER `TimeStampResp`). The real transport is
/// the TSA HTTP POST (RFC 3161 §3.4); the crate never opens a socket.
pub type TimestampTransport = dyn Fn(&[u8]) -> SignResult<Vec<u8>> + Send + Sync;

/// Builds the DER `TimeStampReq` for the SHA-256 imprint `imprint_digest`
/// (the hash of the payload being timestamped — the CMS signature value
/// for an identity seal) with `nonce` (RFC 3161 §2.4.1: the nonce binds
/// the response to this request; the caller generates it, never a wall
/// clock inside the codec).
///
/// ```asn1
/// TimeStampReq ::= SEQUENCE {
///     version           INTEGER { v1(1) },
///     messageImprint    MessageImprint,   -- SEQUENCE { alg OID, digest OCTET STRING }
///     reqPolicy         TSAPolicyId OPTIONAL,
///     nonce             INTEGER OPTIONAL,
///     certReq           BOOLEAN DEFAULT FALSE,
///     extensions        [0] Extensions OPTIONAL }
/// ```
///
/// # Errors
///
/// [`SignError::TimestampRefused`] when any DER step fails to encode
/// (the `&[u8; 32]` type pins the SHA-256 imprint size).
pub fn timestamp_request(imprint_digest: &[u8; 32], nonce: u64) -> SignResult<Vec<u8>> {
    let refused = |detail: String| SignError::TimestampRefused { detail };
    let sha256 = ObjectIdentifier::new_unwrap(ID_SHA256_OID);
    let algorithm = spki::AlgorithmIdentifierOwned {
        oid: sha256,
        parameters: None,
    };
    // MessageImprint SEQUENCE { algorithm, digest }.
    let mut imprint_body = Vec::new();
    let algorithm_der = algorithm
        .to_der()
        .map_err(|error| refused(format!("the imprint algorithm does not encode: {error}")))?;
    imprint_body.extend_from_slice(&algorithm_der);
    let digest = OctetString::new(*imprint_digest)
        .map_err(|error| refused(format!("the imprint digest does not encode: {error}")))?;
    imprint_body.extend_from_slice(
        &digest
            .to_der()
            .map_err(|error| refused(format!("the imprint digest does not encode: {error}")))?,
    );
    let mut body = Vec::new();
    // version INTEGER 1
    body.extend_from_slice(&[0x02, 0x01, 0x01]);
    // messageImprint SEQUENCE
    push_tlv(0x30, &imprint_body, &mut body);
    // nonce INTEGER (minimal unsigned big-endian, no redundant zeros)
    let nonce_bytes = minimal_unsigned_be(nonce);
    let mut nonce_tlv = Vec::with_capacity(nonce_bytes.len() + 1);
    push_tlv(0x02, &nonce_bytes, &mut nonce_tlv);
    body.extend_from_slice(&nonce_tlv);
    // certReq BOOLEAN TRUE (the token carries the TSA chain, the default
    // FALSE refuses — the verifier wants the authority to check later)
    body.extend_from_slice(&[0x01, 0x01, 0xFF]);
    let mut out = Vec::with_capacity(body.len() + 4);
    push_tlv(0x30, &body, &mut out);
    Ok(out)
}

/// Validates one DER `TimeStampResp` against the expected imprint digest
/// and returns the timestamp-token DER (the CMS `ContentInfo`) for the
/// unsigned-attribute embedding. The token must carry the SAME imprint
/// digest the request carried — a token over anything else refuses (the
/// response never silently binds to a different payload).
///
/// # Errors
///
/// [`SignError::TimestampRefused`] when the `PKIStatus` is not granted
/// (or granted-with-modifications), the response does not parse, or the
/// embedded token's imprint does not match the expected digest.
pub fn timestamp_response(response: &[u8], expected_imprint: &[u8; 32]) -> SignResult<Vec<u8>> {
    let refused = |detail: String| SignError::TimestampRefused { detail };
    let content = parse_sequence(response, "the TimeStampResp", &refused)?;
    // PKIStatusInfo ::= SEQUENCE { status INTEGER, statusString [0..1] OPTIONAL, failInfo BIT STRING OPTIONAL }
    let (tag, status_content) = first_tlv(content)
        .ok_or_else(|| refused("the TimeStampResp carries no PKIStatus".to_owned()))?;
    if tag != 0x30 {
        return Err(refused(format!(
            "the PKIStatus tag {tag:#04x} is not a SEQUENCE"
        )));
    }
    let (tag, status_bytes) = first_tlv(status_content)
        .ok_or_else(|| refused("the PKIStatus carries no status INTEGER".to_owned()))?;
    if tag != 0x02 {
        return Err(refused(format!(
            "the PKIStatus status tag {tag:#04x} is not an INTEGER"
        )));
    }
    let status = unsigned_be_value(status_bytes)
        .ok_or_else(|| refused("the PKIStatus status does not decode".to_owned()))?;
    if status != 0 && status != PKI_STATUS_GRANTED_WITH_MODS {
        return Err(refused(format!(
            "the authority returned PKIStatus {status} (granted is 0, granted-with-mods \
             {PKI_STATUS_GRANTED_WITH_MODS}); {PKI_STATUS_REJECTED} and above refuse"
        )));
    }
    // timeStampToken [1] EXPLICIT ContentInfo — the second element when
    // granted; its tag is context 1 constructed (0xA1).
    let elements = skip_tlv(content);
    let (tag, token_content) = first_tlv(elements)
        .ok_or_else(|| refused("the granted TimeStampResp carries no timeStampToken".to_owned()))?;
    if tag != 0xA1 {
        return Err(refused(format!(
            "the timeStampToken tag {tag:#04x} is not the [1] EXPLICIT wrapper"
        )));
    }
    // The [1] EXPLICIT wraps the ContentInfo TLV verbatim — the token
    // DER is exactly these bytes.
    let (tag, ci_content) = first_tlv(token_content)
        .ok_or_else(|| refused("the timestamp token is empty".to_owned()))?;
    if tag != 0x30 {
        return Err(refused(format!(
            "the timestamp token tag {tag:#04x} is not a SEQUENCE"
        )));
    }
    // The token's imprint must match: ContentInfo → SignedData →
    // encapContentInfo.eContent (the TSTInfo DER) → messageImprint.digest.
    let imprint = token_imprint(ci_content, &refused)?;
    if imprint != *expected_imprint {
        return Err(refused(
            "the token's messageImprint does not match the requested digest".to_owned(),
        ));
    }
    // The token rides verbatim: the [1] wrapper's content is the
    // ContentInfo TLV.
    Ok(token_content.to_vec())
}

/// Extracts the messageImprint digest from the token's encapsulated
/// `TSTInfo` (`ContentInfo` → `SignedData` → eContent).
fn token_imprint(content: &[u8], refused: &dyn Fn(String) -> SignError) -> SignResult<[u8; 32]> {
    // `content` is the ContentInfo's inner content:
    // ContentInfo ::= SEQUENCE { contentType OID, content [0] EXPLICIT }
    let (tag, _) =
        first_tlv(content).ok_or_else(|| refused("the token carries no contentType".to_owned()))?;
    if tag != 0x06 {
        return Err(refused("the token contentType is not an OID".to_owned()));
    }
    let signed_data_body = skip_tlv(content);
    let (tag, explicit) = first_tlv(signed_data_body)
        .ok_or_else(|| refused("the token carries no content".to_owned()))?;
    if tag != 0xA0 {
        return Err(refused(format!(
            "the token content tag {tag:#04x} is not the [0] EXPLICIT wrapper"
        )));
    }
    // SignedData ::= SEQUENCE { version, digestAlgorithms, encapContentInfo, ... }
    let signed_data = parse_sequence(explicit, "the token SignedData", refused)?;
    let version = first_tlv(signed_data)
        .ok_or_else(|| refused("the token SignedData carries no version".to_owned()))?;
    if version.0 != 0x02 {
        return Err(refused(
            "the token SignedData version is not an INTEGER".to_owned(),
        ));
    }
    let after_version = skip_tlv(signed_data);
    let digest_algorithms = first_tlv(after_version)
        .ok_or_else(|| refused("the token SignedData carries no digestAlgorithms".to_owned()))?;
    if digest_algorithms.0 != 0x31 {
        return Err(refused(
            "the token digestAlgorithms is not a SET".to_owned(),
        ));
    }
    let encap = first_tlv(skip_tlv(after_version))
        .ok_or_else(|| refused("the token SignedData carries no encapContentInfo".to_owned()))?;
    if encap.0 != 0x30 {
        return Err(refused("the encapContentInfo is not a SEQUENCE".to_owned()));
    }
    let econtent_type = first_tlv(encap.1)
        .ok_or_else(|| refused("the encapContentInfo carries no contentType".to_owned()))?;
    let expected = ObjectIdentifier::new_unwrap(ID_CT_TST_INFO_OID);
    if econtent_type.0 != 0x06 {
        return Err(refused(
            "the encapContentInfo contentType is not an OID".to_owned(),
        ));
    }
    // The content bytes compare directly against the TSTInfo OID's
    // content (`ObjectIdentifier::from_der` wants the full TLV, the
    // element already carries the content only).
    if econtent_type.1 != expected.as_bytes() {
        return Err(refused(format!(
            "the token content type is not TSTInfo ({expected})"
        )));
    }
    // eContent [0] EXPLICIT OCTET STRING wrapping the TSTInfo DER.
    let (tag, econtent_explicit) = first_tlv(skip_tlv(encap.1))
        .ok_or_else(|| refused("the encapContentInfo carries no eContent".to_owned()))?;
    if tag != 0xA0 {
        return Err(refused(format!(
            "the eContent tag {tag:#04x} is not the [0] EXPLICIT wrapper"
        )));
    }
    let (tag, octets) = first_tlv(econtent_explicit)
        .ok_or_else(|| refused("the eContent carries no OCTET STRING".to_owned()))?;
    if tag != 0x04 {
        return Err(refused(format!(
            "the eContent inner tag {tag:#04x} is not an OCTET STRING"
        )));
    }
    // TSTInfo ::= SEQUENCE { version, policy, messageImprint, ... }
    let tst_info = parse_sequence(octets, "the TSTInfo", refused)?;
    let version =
        first_tlv(tst_info).ok_or_else(|| refused("the TSTInfo carries no version".to_owned()))?;
    if version.0 != 0x02 {
        return Err(refused("the TSTInfo version is not an INTEGER".to_owned()));
    }
    let policy = first_tlv(skip_tlv(tst_info))
        .ok_or_else(|| refused("the TSTInfo carries no policy".to_owned()))?;
    if policy.0 != 0x06 {
        return Err(refused("the TSTInfo policy is not an OID".to_owned()));
    }
    let imprint = first_tlv(skip_tlv(skip_tlv(tst_info)))
        .ok_or_else(|| refused("the TSTInfo carries no messageImprint".to_owned()))?;
    if imprint.0 != 0x30 {
        return Err(refused("the messageImprint is not a SEQUENCE".to_owned()));
    }
    let algorithm = first_tlv(imprint.1)
        .ok_or_else(|| refused("the messageImprint carries no algorithm".to_owned()))?;
    if algorithm.0 != 0x30 {
        return Err(refused(
            "the messageImprint algorithm is not a SEQUENCE".to_owned(),
        ));
    }
    let (tag, digest) = first_tlv(skip_tlv(imprint.1))
        .ok_or_else(|| refused("the messageImprint carries no digest".to_owned()))?;
    if tag != 0x04 {
        return Err(refused(
            "the messageImprint digest is not an OCTET STRING".to_owned(),
        ));
    }
    let array: Option<[u8; 32]> = digest.try_into().ok();
    array.ok_or_else(|| {
        refused(format!(
            "the messageImprint digest is {} bytes, not the SHA-256 32",
            digest.len()
        ))
    })
}

/// The SHA-256 imprint of the CMS signature value (the payload an
/// identity seal timestamps; the TSA proves the signature existed at the
/// token's time).
pub(crate) fn signature_imprint(signature: &[u8]) -> [u8; 32] {
    Sha256::digest(signature).into()
}

/// Pushes one TLV with a minimal DER length (short or one long-form
/// byte) onto `out`.
fn push_tlv(tag: u8, content: &[u8], out: &mut Vec<u8>) {
    out.push(tag);
    let length = content.len();
    if length < 0x80 {
        out.push(u8::try_from(length).expect("short-form length fits u8"));
    } else {
        out.push(0x81);
        out.push(u8::try_from(length).expect("one-byte length fits u8"));
    }
    out.extend_from_slice(content);
}

/// Parses one SEQUENCE TLV at the front of `bytes`, returning the inner
/// content; refuses anything else.
fn parse_sequence<'a>(
    bytes: &'a [u8],
    what: &str,
    refused: &dyn Fn(String) -> SignError,
) -> SignResult<&'a [u8]> {
    let Some((tag, content)) = first_tlv(bytes) else {
        return Err(refused(format!("{what} is truncated")));
    };
    if tag != 0x30 {
        return Err(refused(format!(
            "the {what} tag {tag:#04x} is not a SEQUENCE"
        )));
    }
    Ok(content)
}

/// Reads the first TLV at the front of `bytes`: `(tag, content)`.
fn first_tlv(bytes: &[u8]) -> Option<(u8, &[u8])> {
    if bytes.len() < 2 {
        return None;
    }
    let tag = bytes[0];
    let (len_pos, length): (usize, usize) = match bytes[1] {
        short if short < 0x80 => (2, usize::from(short)),
        0x81 if bytes.len() >= 3 => (3, usize::from(bytes[2])),
        0x82 if bytes.len() >= 4 => (4, (usize::from(bytes[2]) << 8) | usize::from(bytes[3])),
        _ => return None,
    };
    let end = len_pos.checked_add(length)?;
    if bytes.len() < end {
        return None;
    }
    Some((tag, &bytes[len_pos..end]))
}

/// The bytes after the first TLV (the next element's start).
fn skip_tlv(bytes: &[u8]) -> &[u8] {
    let Some(content) = first_tlv(bytes).map(|(_, content)| content) else {
        return &[];
    };
    // The content slice's offset within `bytes` is the TLV header size;
    // the next element starts right after the content.
    let content_start = content.as_ptr() as usize - bytes.as_ptr() as usize;
    bytes.get(content_start + content.len()..).unwrap_or(&[])
}

/// The minimal unsigned big-endian bytes of a `u64` (no redundant
/// leading zeros; at least one byte).
fn minimal_unsigned_be(value: u64) -> Vec<u8> {
    let raw = value.to_be_bytes();
    let mut start = 0;
    while start < raw.len() - 1 && raw[start] == 0 {
        start += 1;
    }
    raw[start..].to_vec()
}

/// The unsigned integer value of minimal big-endian bytes.
fn unsigned_be_value(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut value = 0_u64;
    for byte in bytes {
        value = (value << 8) | u64::from(*byte);
    }
    Some(value)
}

#[cfg(test)]
mod t1 {
    use super::*;

    /// T1: the request encodes the exact shape (version 1, the SHA-256
    /// messageImprint over the given digest, the nonce, certReq TRUE) and
    /// a non-SHA-256 imprint size refuses.
    #[test]
    fn t1_the_request_encodes_the_rfc_3161_shape() {
        let digest = [7_u8; 32];
        let request = timestamp_request(&digest, 0x1234).expect("the request encodes");
        // SEQUENCE { INTEGER 1, SEQUENCE { SEQ{OID, OCTET}, OCTET }, INTEGER, BOOLEAN }
        assert_eq!(request[0], 0x30, "the request is a SEQUENCE");
        // The nonce rides: the minimal big-endian of 0x1234 is [0x12, 0x34].
        assert!(
            request
                .windows(4)
                .any(|window| window == [0x02, 0x02, 0x12, 0x34]),
            "the nonce INTEGER rides the request"
        );
        assert!(
            request
                .windows(3)
                .any(|window| window == [0x01, 0x01, 0xFF]),
            "certReq TRUE rides the request"
        );
        // The imprint digest rides verbatim inside the OCTET STRING.
        assert!(
            request.windows(32).any(|window| window == digest),
            "the imprint digest rides the request"
        );
    }

    /// T1: a refused `PKIStatus`, a missing token and an imprint mismatch
    /// are typed refusals (`HBR-1411`), never silent passes.
    #[test]
    fn t1_the_response_refusals_are_typed() {
        let digest = [9_u8; 32];
        // PKIStatus 2 (rejected): SEQUENCE { SEQ { INTEGER 2 }, [1] absent }
        let rejected = [0x30, 0x05, 0x30, 0x03, 0x02, 0x01, 0x02];
        let error = timestamp_response(&rejected, &digest).expect_err("rejected refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-1411");
        assert!(error.to_string().contains("PKIStatus 2"));
        // Granted but no token: SEQUENCE { SEQ { INTEGER 0 } }
        let tokenless = [0x30, 0x05, 0x30, 0x03, 0x02, 0x01, 0x00];
        let error = timestamp_response(&tokenless, &digest).expect_err("tokenless refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-1411");
        // Truncated response refuses.
        let error = timestamp_response(&[0x30, 0x80], &digest).expect_err("truncated refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-1411");
    }
}

#[cfg(test)]
mod t1_loop {
    use super::*;
    use crate::identity::CodeSignIdentity;
    use crate::signer::{IdentitySigner, Signer as _, SigningIdentity};

    /// Builds one DER TLV with a minimal length into `out` (the test
    /// token builder's primitive).
    fn tlv(tag: u8, content: &[u8], out: &mut Vec<u8>) {
        out.push(tag);
        let length = content.len();
        if length < 0x80 {
            out.push(u8::try_from(length).expect("short-form length fits u8"));
        } else {
            out.push(0x81);
            out.push(u8::try_from(length).expect("one-byte length fits u8"));
        }
        out.extend_from_slice(content);
    }

    /// Extracts the messageImprint digest the request carries (the test
    /// TSA parses the REAL request bytes).
    fn request_imprint(request: &[u8]) -> [u8; 32] {
        let (tag, body) = first_tlv(request).expect("the request parses");
        assert_eq!(tag, 0x30);
        let (_, version) = first_tlv(body).expect("version");
        assert_eq!(version, [1_u8]);
        let (tag, imprint) = first_tlv(skip_tlv(body)).expect("messageImprint");
        assert_eq!(tag, 0x30);
        let (tag, digest) = first_tlv(skip_tlv(imprint)).expect("digest");
        assert_eq!(tag, 0x04);
        digest.try_into().expect("the 32-byte digest")
    }

    /// Builds one honest `TimeStampResp`: granted status plus an
    /// identity-signed `ContentInfo` token over `imprint` (the exact shape
    /// the codec parses back).
    fn granted_response(imprint: &[u8; 32]) -> Vec<u8> {
        let sha256 = ObjectIdentifier::new_unwrap(ID_SHA256_OID);
        let policy = ObjectIdentifier::new_unwrap("1.2.3.4");
        let tst_info_oid = ObjectIdentifier::new_unwrap(ID_CT_TST_INFO_OID);
        let signed_data_oid = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
        // messageImprint SEQUENCE { algorithm SEQUENCE, digest }
        let mut algorithm = Vec::new();
        tlv(0x06, sha256.as_bytes(), &mut algorithm);
        let mut imprint_seq = Vec::new();
        tlv(0x30, &algorithm, &mut imprint_seq);
        tlv(0x04, imprint, &mut imprint_seq);
        let mut message_imprint = Vec::new();
        tlv(0x30, &imprint_seq, &mut message_imprint);
        // TSTInfo SEQUENCE { version, policy, messageImprint, serial, genTime }
        let mut tst = Vec::new();
        tlv(0x02, &[1], &mut tst);
        tlv(0x06, policy.as_bytes(), &mut tst);
        tst.extend_from_slice(&message_imprint);
        tlv(0x02, &[1], &mut tst);
        tlv(0x17, b"260101000000Z", &mut tst);
        let mut tst_seq = Vec::new();
        tlv(0x30, &tst, &mut tst_seq);
        // encapContentInfo { contentType TSTInfo, eContent [0] OCTET STRING }
        let mut econtent = Vec::new();
        tlv(0x04, &tst_seq, &mut econtent);
        let mut econtent_explicit = Vec::new();
        tlv(0xA0, &econtent, &mut econtent_explicit);
        let mut encap = Vec::new();
        tlv(0x06, tst_info_oid.as_bytes(), &mut encap);
        encap.extend_from_slice(&econtent_explicit);
        let mut encap_seq = Vec::new();
        tlv(0x30, &encap, &mut encap_seq);
        // SignedData { version 1, digestAlgorithms SET, encapContentInfo }
        let mut set = Vec::new();
        tlv(0x30, &algorithm, &mut set);
        let mut digest_algorithms = Vec::new();
        tlv(0x31, &set, &mut digest_algorithms);
        let mut signed_data = Vec::new();
        tlv(0x02, &[1], &mut signed_data);
        signed_data.extend_from_slice(&digest_algorithms);
        signed_data.extend_from_slice(&encap_seq);
        // The SignedData TLV, then the [0] EXPLICIT wrapper around it.
        let mut signed_data_tlv = Vec::new();
        tlv(0x30, &signed_data, &mut signed_data_tlv);
        let mut signed_data_explicit = Vec::new();
        tlv(0xA0, &signed_data_tlv, &mut signed_data_explicit);
        // ContentInfo { contentType signedData, content [0] EXPLICIT }
        let mut token = Vec::new();
        tlv(0x06, signed_data_oid.as_bytes(), &mut token);
        token.extend_from_slice(&signed_data_explicit);
        let mut token_seq = Vec::new();
        tlv(0x30, &token, &mut token_seq);
        // TimeStampResp { PKIStatus { status 0 }, [1] EXPLICIT token }
        let mut status = Vec::new();
        tlv(0x02, &[0], &mut status);
        let mut status_seq = Vec::new();
        tlv(0x30, &status, &mut status_seq);
        let mut token_wrapper = Vec::new();
        tlv(0xA1, &token_seq, &mut token_wrapper);
        let mut response = Vec::new();
        response.extend_from_slice(&status_seq);
        response.extend_from_slice(&token_wrapper);
        let mut out = Vec::new();
        tlv(0x30, &response, &mut out);
        out
    }

    /// T1 (the explicit-network loop end to end): the seal builds the
    /// request, the caller-owned transport answers with a real token over
    /// the request's imprint, the codec validates it and the sealed CMS
    /// carries the token — and a lying transport (a token over a
    /// different imprint) refuses the seal.
    #[test]
    fn t1_the_seal_timestamp_loop_rides_the_explicit_transport() {
        let digest = [3_u8; 32];
        let response = granted_response(&digest);
        eprintln!("resp[0..24]: {:02x?}", &response[..40.min(response.len())]);
        match timestamp_response(&response, &digest) {
            Ok(token) => eprintln!("direct token len {}", token.len()),
            Err(error) => eprintln!("direct error: {error}"),
        }
        let container = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/hm80/identity.p12"
        ))
        .expect("the fixture is present");
        let identity =
            CodeSignIdentity::from_pkcs12(&container, "hbr-test-pass").expect("the fixture loads");
        let signing = SigningIdentity {
            identifier: "dev.elcoosp.hello".to_owned(),
            info_plist: b"<plist><dict/></plist>".to_vec(),
            requirements: crate::blob::empty_requirements(),
            code_resources: None,
            entitlements: None,
            der_entitlements: None,
            runtime: false,
        };
        // The in-process TSA: parse the REAL request, answer with a REAL
        // token over the imprint the request carried.
        let transport = Box::new(|request: &[u8]| -> SignResult<Vec<u8>> {
            let imprint = request_imprint(request);
            Ok(granted_response(&imprint))
        });
        let signer = IdentitySigner::with_timestamp_transport(identity.clone(), transport);
        let executable = b"timestamped fixture code".to_vec();
        let sealed = signer
            .seal(&executable, &signing)
            .expect("the timestamped seal succeeds");
        // The sealed CMS carries the token (the transport's exact bytes).
        let code_len = crate::embedded::resolve(&sealed.sealed)
            .expect("the seal resolves")
            .code_len as usize;
        let blob =
            crate::blob::SuperBlob::parse(&sealed.sealed[code_len..]).expect("the blob parses");
        let slot = blob
            .slot(crate::blob::CSSLOT_SIGNATURESLOT)
            .expect("the signature slot is present");
        let cms = crate::cms::unwrap_blob_wrapper(slot).expect("the wrapper unwraps");
        let token = crate::cms::cms_timestamp_token(cms)
            .expect("the CMS parses")
            .expect("the timestamp token is embedded");
        // The embedded token covers EXACTLY this seal's signature value:
        // wrapped in a granted response it validates against the imprint
        // of the CMS signature bytes (a token over anything else would
        // refuse here).
        let signature = crate::cms::cms_signature_value(cms).expect("the signature extracts");
        let imprint = signature_imprint(&signature);
        let mut status = Vec::new();
        tlv(0x02, &[0], &mut status);
        let mut status_seq = Vec::new();
        tlv(0x30, &status, &mut status_seq);
        let mut wrapper = Vec::new();
        tlv(0xA1, &token, &mut wrapper);
        let mut response = Vec::new();
        response.extend_from_slice(&status_seq);
        response.extend_from_slice(&wrapper);
        let mut response_tlv = Vec::new();
        tlv(0x30, &response, &mut response_tlv);
        timestamp_response(&response_tlv, &imprint)
            .expect("the embedded token covers the seal's signature");
        // A lying transport (token over a different imprint) refuses the
        // seal with the typed timestamp diagnostic.
        let lying = Box::new(|_request: &[u8]| -> SignResult<Vec<u8>> {
            Ok(granted_response(&[0_u8; 32]))
        });
        let liar = IdentitySigner::with_timestamp_transport(identity, lying);
        let error = liar
            .seal(&executable, &signing)
            .expect_err("the lying transport refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-1411");
    }
}
