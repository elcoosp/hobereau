//! The `hbr-sign` error type and its mapping into [`Diagnostic`]s
//! (`HBR-0807`…`HBR-0810` from HM-13, `HBR-1401`…`HBR-1403` from HM-78;
//! the codes are appended to the registry, never reused).

use hbr_diag::{Code, Diagnostic};

/// The 1-based diagnostic codes for this crate, per the append-only registry.
mod codes {
    /// `HBR-0807`: bundle signature inputs are unreadable.
    pub const INPUTS_UNREADABLE: u16 = 807;
    /// `HBR-0808`: an existing embedded signature is malformed.
    pub const MALFORMED_SIGNATURE: u16 = 808;
    /// `HBR-0809`: the re-sealed blob does not fit its reserved space.
    pub const BLOB_SPACE_EXHAUSTED: u16 = 809;
    /// `HBR-0810`: the `Info.plist` carries no `CFBundleIdentifier`.
    pub const MISSING_IDENTIFIER: u16 = 810;
    /// `HBR-1403`: the Mach-O signature edit (strip / re-append) failed.
    pub const MACH_O_EDIT: u16 = 1403;
    /// `HBR-1404`: the signing identity (PKCS#12/PEM) is unreadable.
    pub const IDENTITY_UNREADABLE: u16 = 1404;
    /// `HBR-1405`: the identity key algorithm is unsupported.
    pub const IDENTITY_KEY_UNSUPPORTED: u16 = 1405;
    /// `HBR-1406`: the CMS signature blob is malformed.
    pub const CMS_MALFORMED: u16 = 1406;
    /// `HBR-1407`: the CMS signature does not verify.
    pub const CMS_SIGNATURE_INVALID: u16 = 1407;
    /// `HBR-1408`: the CMS certificate chain does not verify.
    pub const CMS_CHAIN_UNVERIFIED: u16 = 1408;
    /// `HBR-1409`: a certificate is expired or not yet valid (warning).
    pub const CERTIFICATE_EXPIRED: u16 = 1409;
    /// `HBR-1410`: the RFC 3161 timestamp authority is unreachable.
    pub const TIMESTAMP_UNREACHABLE: u16 = 1410;
    /// `HBR-1411`: the timestamp authority refused the request.
    pub const TIMESTAMP_REFUSED: u16 = 1411;
    /// `HBR-1412`: the designated requirement is invalid.
    pub const DESIGNATED_REQUIREMENT_INVALID: u16 = 1412;
    /// `HBR-1413`: the entitlements payload is invalid.
    pub const ENTITLEMENTS_INVALID: u16 = 1413;
    /// `HBR-1414`: the provisioning profile container is unreadable.
    pub const PROFILE_UNREADABLE: u16 = 1414;
    /// `HBR-1415`: the provisioning profile's CMS wrapper does not verify.
    pub const PROFILE_CMS_INVALID: u16 = 1415;
    /// `HBR-1416`: the provisioning profile payload is not a profile plist.
    pub const PROFILE_PAYLOAD_INVALID: u16 = 1416;
}

/// Errors raised by `hbr-sign` while re-sealing an assembled bundle.
/// Every variant maps to a registered HBR code via
/// [`SignError::diagnostic`] (§8 convention).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// `Contents/Info.plist` or `Contents/MacOS/<executable>` is missing
    /// or unreadable (the bundle was never assembled, or was cleaned).
    #[error("bundle signature inputs are unreadable at {path}: {detail}")]
    InputsUnreadable {
        /// The unread file, relative to the bundle root.
        path: String,
        /// The underlying error text or the missing-key detail.
        detail: String,
    },
    /// The executable carries a trailing signature magic that does not
    /// parse as a well-formed embedded `CS_SuperBlob`.
    #[error("existing code signature is malformed: {detail}")]
    MalformedSignature {
        /// What failed to parse.
        detail: String,
    },
    /// The emitted blob exceeds the reserved `LC_CODE_SIGNATURE` space,
    /// or the executable exceeds the 32-bit `CodeDirectory` extent.
    #[error("the re-sealed signature does not fit: {detail}")]
    BlobSpaceExhausted {
        /// The concrete size mismatch.
        detail: String,
    },
    /// The `Info.plist` has no `CFBundleIdentifier`; the identifier is the
    /// `CodeDirectory`'s identity and cannot be invented.
    #[error("Info.plist carries no CFBundleIdentifier")]
    MissingIdentifier,
    /// The Mach-O strip / re-append edit failed: the image does not take
    /// load-command edits (no `__LINKEDIT`, no header-page room, wrong
    /// filetype, or an existing region that must be stripped first).
    #[error("the Mach-O signature edit failed: {detail}")]
    MachOEdit {
        /// The concrete edit that could not be applied.
        detail: String,
    },
    /// The signing identity (PKCS#12 container or PEM chain) does not
    /// decode, its MAC does not verify, or its packing is unsupported
    /// (HM-80).
    #[error("signing identity is unreadable: {detail}")]
    IdentityUnreadable {
        /// The concrete decode step that failed.
        detail: String,
    },
    /// The identity key algorithm is not ECDSA P-256 or RSA (HM-80).
    #[error("signing identity key algorithm is unsupported: {detail}")]
    IdentityKeyUnsupported {
        /// The unsupported algorithm or shape.
        detail: String,
    },
    /// The CMS signature blob does not parse as a detached `SignedData`
    /// (HM-80).
    #[error("the CMS signature blob is malformed: {detail}")]
    CmsMalformed {
        /// The concrete parse step that failed.
        detail: String,
    },
    /// The CMS signature does not verify under the signer certificate
    /// (HM-80).
    #[error("the CMS signature does not verify: {detail}")]
    CmsSignatureInvalid {
        /// The concrete verification step that failed.
        detail: String,
    },
    /// The CMS certificate chain does not verify (HM-80).
    #[error("the CMS certificate chain does not verify: {detail}")]
    CmsChainUnverified {
        /// The concrete chain step that failed.
        detail: String,
    },
    /// A certificate's validity window does not cover the current time
    /// (HM-80; a warning surfaced through the error for the refusal
    /// paths).
    #[error("certificate expired or not yet valid: {detail}")]
    CertificateExpired {
        /// The certificate and its window.
        detail: String,
    },
    /// The RFC 3161 timestamp authority is unreachable (HM-80).
    #[error("the timestamp authority is unreachable: {detail}")]
    TimestampUnreachable {
        /// The transport failure detail.
        detail: String,
    },
    /// The RFC 3161 timestamp authority refused the request (HM-80).
    #[error("the timestamp authority refused the request: {detail}")]
    TimestampRefused {
        /// The `PKIStatus` failure detail.
        detail: String,
    },
    /// The designated requirement does not compile (HM-80).
    #[error("the designated requirement is invalid: {detail}")]
    DesignatedRequirementInvalid {
        /// The concrete compile step that failed.
        detail: String,
    },
    /// The entitlements payload does not parse (HM-80).
    #[error("the entitlements payload is invalid: {detail}")]
    EntitlementsInvalid {
        /// The concrete parse step that failed.
        detail: String,
    },
    /// The provisioning profile container is unreadable (HM-81).
    #[error("provisioning profile is unreadable: {detail}")]
    ProfileUnreadable {
        /// The concrete container step that failed.
        detail: String,
    },
    /// The provisioning profile's CMS wrapper does not verify (HM-81).
    #[error("provisioning profile signature is invalid: {detail}")]
    ProfileCmsInvalid {
        /// The concrete verification step that failed.
        detail: String,
    },
    /// The provisioning profile payload is not a profile plist (HM-81).
    #[error("provisioning profile payload is invalid: {detail}")]
    ProfilePayloadInvalid {
        /// The missing key or the malformed shape.
        detail: String,
    },
}

impl SignError {
    /// Maps this error into its registered [`Diagnostic`].
    ///
    /// Codes (append-only registry, `crates/hbr-diag/registry.toml`):
    /// `HBR-0807` unreadable inputs, `HBR-0808` malformed existing
    /// signature, `HBR-0809` blob space exhausted, `HBR-0810` missing
    /// bundle identifier, `HBR-1403` Mach-O signature edit failure
    /// (HM-78).
    ///
    /// # Panics
    ///
    /// Never: every `SignError` variant maps to a registered diagnostic
    /// (the HM-81 profile-container arms ride a helper via the catch-all
    /// below; the `expect` documents exhaustiveness, it cannot fire).
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        let (code, message, remediation) = match self {
            SignError::InputsUnreadable { path, detail } => (
                codes::INPUTS_UNREADABLE,
                format!("bundle signature inputs are unreadable at {path}: {detail}"),
                "the bundle tree must be assembled (HM-11) before re-sealing; \
                 Contents/Info.plist and Contents/MacOS/<executable> must exist and be \
                 readable",
            ),
            SignError::MalformedSignature { detail } => (
                codes::MALFORMED_SIGNATURE,
                format!("existing code signature is malformed: {detail}"),
                "the executable carries a trailing signature magic that does not parse as \
                 an embedded CS_SuperBlob; re-link the binary before re-sealing",
            ),
            SignError::BlobSpaceExhausted { detail } => (
                codes::BLOB_SPACE_EXHAUSTED,
                format!("the re-sealed signature does not fit: {detail}"),
                "the emitted blob exceeds the reserved LC_CODE_SIGNATURE space (or the \
                 32-bit CodeDirectory extent); re-link the binary with additional \
                 signature space",
            ),
            SignError::MissingIdentifier => (
                codes::MISSING_IDENTIFIER,
                "Info.plist carries no CFBundleIdentifier".to_owned(),
                "set the bundle identifier via PRODUCT_BUNDLE_IDENTIFIER / \
                 INFOPLIST_KEY_CFBundleIdentifier or the [project].bundle_identifier \
                 manifest field (HM-12)",
            ),
            SignError::MachOEdit { detail } => (
                codes::MACH_O_EDIT,
                format!("the Mach-O signature edit failed: {detail}"),
                "the executable must be a Mach-O execute-family image with a __LINKEDIT \
                 segment and header-page room for an LC_CODE_SIGNATURE load command; \
                 re-link the binary, or strip its declared signature region first",
            ),
            SignError::IdentityUnreadable { detail } => (
                codes::IDENTITY_UNREADABLE,
                format!("signing identity is unreadable: {detail}"),
                "check the PKCS#12 container or PEM chain and the password; the container \
                 must decode as PFX (RFC 7292) with a PBES2-protected key bag, or the PEM \
                 must carry a PKCS#8 key and certificate chain",
            ),
            SignError::IdentityKeyUnsupported { detail } => (
                codes::IDENTITY_KEY_UNSUPPORTED,
                format!("signing identity key algorithm is unsupported: {detail}"),
                "the identity key must be an ECDSA P-256 key (OID 1.2.840.10045.2.1 with the \
                 prime256v1 curve) or an RSA key (OID 1.2.840.113549.1.1.1); re-encode the \
                 PKCS#12 or PEM with a supported algorithm",
            ),
            SignError::CmsMalformed { detail } => (
                codes::CMS_MALFORMED,
                format!("the CMS signature blob is malformed: {detail}"),
                "the signature slot must carry a BlobWrapper over a detached CMS SignedData \
                 (RFC 5652) with a signerInfos entry; re-seal the image",
            ),
            SignError::CmsSignatureInvalid { detail } => (
                codes::CMS_SIGNATURE_INVALID,
                format!("the CMS signature does not verify: {detail}"),
                "the signed attributes must be signed by the signer certificate's public \
                 key with the named signature algorithm; the seal was mutated or the \
                 identity does not match, re-seal",
            ),
            SignError::CmsChainUnverified { detail } => (
                codes::CMS_CHAIN_UNVERIFIED,
                format!("the CMS certificate chain does not verify: {detail}"),
                "the CMS must embed the full chain and each certificate must be signed by \
                 its issuer; append the issuer certificates to the identity or the container",
            ),
            SignError::CertificateExpired { detail } => (
                codes::CERTIFICATE_EXPIRED,
                format!("certificate expired or not yet valid: {detail}"),
                "renew the signing certificate; the verification still reports the \
                 cryptographic checks, the expiry is a warning, never a silent pass",
            ),
            SignError::TimestampUnreachable { detail } => (
                codes::TIMESTAMP_UNREACHABLE,
                format!("the timestamp authority is unreachable: {detail}"),
                "the RFC 3161 timestamp request is explicit network I/O; check the \
                 authority URL and connectivity, or sign without a timestamp",
            ),
            SignError::TimestampRefused { detail } => (
                codes::TIMESTAMP_REFUSED,
                format!("the timestamp authority refused the request: {detail}"),
                "the authority returned a non-granted PKIStatus; check the request nonce, \
                 policy and certificate requirement against the authority's policy",
            ),
            SignError::DesignatedRequirementInvalid { detail } => (
                codes::DESIGNATED_REQUIREMENT_INVALID,
                format!("the designated requirement is invalid: {detail}"),
                "the requirement program must compile to the codesign opcode set \
                 (RFC-mirrored codesign requirement syntax); check the template fields \
                 (team identifier, bundle identifier, anchor)",
            ),
            SignError::EntitlementsInvalid { detail } => (
                codes::ENTITLEMENTS_INVALID,
                format!("the entitlements payload is invalid: {detail}"),
                "the XML entitlements must parse as a plist dictionary of string, bool, \
                 integer or array-of-strings values before the DER form is derived; fix \
                 the payload and re-seal",
            ),
            // The HM-81 profile-container arms live in their own helper
            // (the pedantic line budget; the codes and texts are the
            // merged form's). Every variant is registered, so the
            // unwrap never fires.
            other => profile_diagnostic_parts(other)
                .expect("every SignError variant maps to a registered diagnostic"),
        };
        Diagnostic::new(Code::new(code), message, remediation)
    }
}

/// The HM-81 profile-container diagnostic parts (the three arms split
/// out of `SignError::diagnostic` to keep both halves under the
/// pedantic line budget; the codes and texts are the merged form's).
fn profile_diagnostic_parts(error: &SignError) -> Option<(u16, String, &'static str)> {
    let (code, message, remediation) = match error {
        SignError::ProfileUnreadable { detail } => (
            codes::PROFILE_UNREADABLE,
            format!("provisioning profile is unreadable: {detail}"),
            "the file must decode as a .mobileprovision/.provisionprofile container: \
             a CMS SignedData wrapper over an XML plist payload, or the raw XML \
             plist; re-download the profile from the Apple developer portal",
        ),
        SignError::ProfileCmsInvalid { detail } => (
            codes::PROFILE_CMS_INVALID,
            format!("provisioning profile signature is invalid: {detail}"),
            "the profile's CMS wrapper does not verify under its embedded chain (or \
             the messageDigest does not cover the payload); re-download the profile \
             from the Apple developer portal and check the system clock",
        ),
        SignError::ProfilePayloadInvalid { detail } => (
            codes::PROFILE_PAYLOAD_INVALID,
            format!("provisioning profile payload is invalid: {detail}"),
            "the profile payload must be an XML plist carrying at least Name and \
             UUID alongside the Entitlements dictionary; re-download the profile \
             from the Apple developer portal",
        ),
        _ => return None,
    };
    Some((code, message, remediation))
}

/// The result alias for `hbr-sign` operations.
pub type SignResult<T> = Result<T, SignError>;
