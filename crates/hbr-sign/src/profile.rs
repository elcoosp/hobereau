//! The provisioning-profile container codec (HM-81 slice a): parse and
//! verify `.mobileprovision` / `.provisionprofile` containers. The real
//! container is a CMS `SignedData` whose ATTACHED `eContent` is the XML
//! plist payload (Apple's recorded profiles); the raw unsigned XML form
//! shares the codec for the search-directory lane. The plist payload
//! rides the repo's own reader (`hbr-resources::parse_xml_plist`) — the
//! same tree the entitlements codecs consume.

use std::collections::BTreeMap;
use std::path::Path;

use der::Decode;
use der::asn1::ObjectIdentifier;
use hbr_resources::PlistValue;
use sha2::{Digest as _, Sha256};

use crate::cms::{CmsVerification, sha1_hex, verify_cms};
use crate::error::{SignError, SignResult};
use crate::identity::CodeSignIdentity;

const ID_SIGNED_DATA_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");

/// One decoded provisioning profile: the fields the matching rules
/// (HM-81 A1/A4) and the entitlement validator (A2) read, plus the
/// embedded certificate chain as DER and its SHA-1 fingerprints (the
/// codesign identity naming convention).
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileDocument {
    /// The profile's human name (`Name`).
    pub name: String,
    /// The profile UUID (`UUID`), the search-directory identity.
    pub uuid: String,
    /// The team identifiers (`TeamIdentifier`).
    pub team_identifiers: Vec<String>,
    /// The team display name (`TeamName`), when carried.
    pub team_name: Option<String>,
    /// The `AppID` rule (`Entitlements.application-identifier`, the
    /// authoritative `TEAMID.bundle` shape the bundle-id rule matches).
    pub application_identifier: Option<String>,
    /// The platforms the profile provisions (`Platform`).
    pub platforms: Vec<String>,
    /// The creation date (`CreationDate`), canonical ISO-8601 UTC.
    pub creation_date: Option<String>,
    /// The expiry date (`ExpirationDate`), canonical ISO-8601 UTC — the
    /// expiry rule's input.
    pub expiration_date: Option<String>,
    /// The provisioned device UDIDs (`ProvisionedDevices`); empty for
    /// distribution profiles.
    pub provisioned_devices: Vec<String>,
    /// Whether the profile provisions every device
    /// (`ProvisionsAllDevices`, the enterprise form).
    pub provisions_all_devices: bool,
    /// The embedded certificate chain as DER (`DeveloperCertificates`).
    pub developer_certificates: Vec<Vec<u8>>,
    /// The SHA-1 fingerprint of each embedded certificate DER.
    pub certificate_fingerprints: Vec<String>,
    /// The entitlements the profile grants (`Entitlements`).
    pub entitlements: BTreeMap<String, PlistValue>,
}

/// Parses one profile container: the attached-CMS wrapper (the signed
/// form) or the raw XML plist (the unsigned form). Both decode to the
/// same [`ProfileDocument`].
///
/// # Errors
///
/// [`SignError::ProfileUnreadable`] (`HBR-1414`) when the bytes are
/// neither a CMS container nor a plist, [`SignError::ProfilePayloadInvalid`]
/// (`HBR-1416`) when the payload plist lacks the profile-required keys.
pub fn parse_profile_document(bytes: &[u8]) -> SignResult<ProfileDocument> {
    let unreadable = |detail: String| SignError::ProfileUnreadable { detail };
    let plist_xml: Vec<u8> = if bytes.first() == Some(&0x30) {
        // The signed form: a DER SEQUENCE — the CMS wrapper. A DER SEQUENCE
        // that does not parse as ContentInfo is not recoverable as plist
        // XML (the forms are disjoint by first byte).
        profile_cms_content(bytes)?
    } else {
        bytes.to_vec()
    };
    let text = String::from_utf8(plist_xml)
        .map_err(|_| unreadable("the payload is not UTF-8 plist text".to_owned()))?;
    let tree = hbr_resources::parse_xml_plist(&text, Path::new("profile.plist"))
        .map_err(|error| unreadable(format!("the payload plist does not parse: {error}")))?;
    let PlistValue::Dictionary(dict) = tree else {
        return Err(unreadable(
            "the payload plist is not a dictionary".to_owned(),
        ));
    };
    // The required keys: the profile identity. Everything else the
    // matcher reads is optional-by-format (devices may be absent for
    // distribution profiles, dates ride the Apple epoch).
    let name = string_entry(&dict, "Name")
        .ok_or_else(|| payload_invalid("the payload lacks the Name key".to_owned()))?;
    let uuid = string_entry(&dict, "UUID")
        .ok_or_else(|| payload_invalid("the payload lacks the UUID key".to_owned()))?;
    let entitlements = match dict.get("Entitlements") {
        Some(PlistValue::Dictionary(entries)) => entries.clone(),
        Some(_) => {
            return Err(payload_invalid(
                "the Entitlements entry is not a dictionary".to_owned(),
            ));
        }
        None => BTreeMap::new(),
    };
    let developer_certificates: Vec<Vec<u8>> = match dict.get("DeveloperCertificates") {
        Some(PlistValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                PlistValue::Data(der) => Some(der.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let certificate_fingerprints = developer_certificates
        .iter()
        .map(|der| sha1_hex(der))
        .collect();
    Ok(ProfileDocument {
        name,
        uuid,
        team_identifiers: string_list(&dict, "TeamIdentifier"),
        team_name: string_entry(&dict, "TeamName"),
        application_identifier: entitlements
            .get("application-identifier")
            .and_then(|value| match value {
                PlistValue::String(text) => Some(text.clone()),
                _ => None,
            }),
        platforms: string_list(&dict, "Platform"),
        creation_date: date_entry(&dict, "CreationDate"),
        expiration_date: date_entry(&dict, "ExpirationDate"),
        provisioned_devices: string_list(&dict, "ProvisionedDevices"),
        provisions_all_devices: dict.get("ProvisionsAllDevices") == Some(&PlistValue::Bool(true)),
        developer_certificates,
        certificate_fingerprints,
        entitlements,
    })
}

/// Extracts the attached plist payload from the profile's CMS wrapper
/// (the real `.mobileprovision` shape).
///
/// # Errors
///
/// [`SignError::ProfileUnreadable`] when the wrapper does not parse as a
/// CMS `SignedData` or carries no attached content.
pub fn profile_cms_content(cms_der: &[u8]) -> SignResult<Vec<u8>> {
    let unreadable = |detail: String| SignError::ProfileUnreadable { detail };
    let content_info = cms::content_info::ContentInfo::from_der(cms_der)
        .map_err(|error| unreadable(format!("the CMS container does not parse: {error}")))?;
    if content_info.content_type != ID_SIGNED_DATA_OID {
        return Err(unreadable(format!(
            "the CMS content type {} is not signedData",
            content_info.content_type
        )));
    }
    let signed_data = content_info
        .content
        .decode_as::<cms::signed_data::SignedData>()
        .map_err(|error| unreadable(format!("the SignedData does not parse: {error}")))?;
    let attached = signed_data
        .encap_content_info
        .econtent
        .ok_or_else(|| unreadable("the wrapper carries no attached payload".to_owned()))?;
    // `Any::value()` is the CONTENT octets of the OCTET STRING TLV: the
    // plist bytes exactly (the same layering the HM-80 container parse
    // rides).
    Ok(attached.value().to_vec())
}

/// Verifies the profile's CMS wrapper: the signature under the embedded
/// leaf, the `messageDigest` attribute covering the attached payload,
/// the chain resolution and the expiry warnings.
///
/// # Errors
///
/// [`SignError::ProfileUnreadable`] when the wrapper does not parse,
/// [`SignError::ProfileCmsInvalid`] (`HBR-1415`) when the signature does
/// not verify or the digest does not cover the payload.
pub fn verify_profile_cms(cms_der: &[u8]) -> SignResult<CmsVerification> {
    let content = profile_cms_content(cms_der)?;
    let digest: [u8; 32] = Sha256::digest(&content).into();
    let verification = verify_cms(cms_der, &digest)?;
    if !verification.signature_valid {
        return Err(SignError::ProfileCmsInvalid {
            detail: "the signature does not verify under the embedded leaf".to_owned(),
        });
    }
    if !verification.directory_hash_matched {
        return Err(SignError::ProfileCmsInvalid {
            detail: "the messageDigest attribute does not cover the payload".to_owned(),
        });
    }
    Ok(verification)
}

/// Seals one plist payload with the attached-CMS profile wrapper (the
/// counterpart of the recorded Apple form; the T2 fixtures seal the
/// recorded test identity this way).
///
/// # Errors
///
/// [`SignError::CmsMalformed`] when any encoding step fails,
/// [`SignError::CmsSignatureInvalid`] when the key rejects the signed
/// attributes.
pub fn seal_profile_document(
    identity: &CodeSignIdentity,
    plist_xml: &str,
    signing_time_unix: u64,
) -> SignResult<Vec<u8>> {
    crate::cms::emit_cms_attached(identity, plist_xml.as_bytes(), signing_time_unix)
}

/// One string entry of the payload dictionary.
fn string_entry(dict: &BTreeMap<String, PlistValue>, key: &str) -> Option<String> {
    match dict.get(key) {
        Some(PlistValue::String(text)) => Some(text.clone()),
        _ => None,
    }
}

/// One string-array entry of the payload dictionary (absent or a
/// non-array reads as empty — distribution profiles carry no devices).
fn string_list(dict: &BTreeMap<String, PlistValue>, key: &str) -> Vec<String> {
    match dict.get(key) {
        Some(PlistValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                PlistValue::String(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// One date entry rendered as canonical ISO-8601 UTC (the plist reader
/// stores Apple-epoch seconds; `date_text` renders the canonical form).
fn date_entry(dict: &BTreeMap<String, PlistValue>, key: &str) -> Option<String> {
    match dict.get(key) {
        Some(value @ PlistValue::Date(_)) => value.date_text(),
        _ => None,
    }
}

/// The payload-shape refusal (`HBR-1416`).
fn payload_invalid(detail: String) -> SignError {
    SignError::ProfilePayloadInvalid { detail }
}
