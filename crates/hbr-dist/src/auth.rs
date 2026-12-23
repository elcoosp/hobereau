//! The App Store Connect JWT auth (HM-81 A3): a bearer token is a JWS
//! compact serialization with `alg ES256` over the claims Apple documents
//! (`iss` = the key's issuer id, `iat`/`exp` a bounded lifetime,
//! `aud = appstoreconnect-v1`). Signing rides `p256`'s RFC 6979
//! deterministic ECDSA, so the token bytes are a pure function of the key,
//! the key id, the issuer id and the fixed clock — no wall clock anywhere
//! inside this module, the caller passes `now_unix`.

use p256::ecdsa::{Signature, SigningKey, signature::Signer};
// The PKCS#8 decode rides the trait: `from_pkcs8_der` is a trait method, not
// an inherent one (p256's default features carry the `pkcs8` module).
use p256::pkcs8::DecodePrivateKey;
// The raw-scalar path feeds `from_bytes` a `FieldBytes` (the 32-byte
// array the curve arithmetic names); `p256::FieldBytes` is the
// P-256-qualified alias, and the scalar is already type-enforced as
// `[u8; 32]` before the conversion, so the `From` construction is
// total.
use p256::FieldBytes;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::base64url;
use crate::error::{DistError, DistResult};

/// The `aud` claim value Apple documents for App Store Connect tokens.
pub const ASC_AUDIENCE: &str = "appstoreconnect-v1";

/// The token lifetime in seconds: Apple caps App Store Connect tokens at
/// 20 minutes, so the foundation issues the maximum-lived token (`exp`
/// = `iat` + 1200).
pub const TOKEN_LIFETIME_SECONDS: u64 = 1200;

/// The key material a [`AscAuth`] signs with, held zeroize-on-drop: either
/// the PKCS#8 DER of the `.p8` file Apple issues, or a raw 32-byte P-256
/// scalar (what the tests and the fixed-key demo ride).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
enum KeyMaterial {
    /// A DER-encoded PKCS#8 `PrivateKeyInfo` (the decoded `.p8` contents).
    Pkcs8Der(Vec<u8>),
    /// A raw 32-byte P-256 scalar.
    RawScalar([u8; 32]),
}

/// The App Store Connect credential set: the API key material plus the two
/// identifiers every token carries. The key rides the HM-79
/// [`Secret`](hbr_model::Secret) type — it zeroizes on drop, never formats,
/// debug-prints or serializes.
pub struct AscAuth {
    key_id: String,
    issuer_id: String,
    key: hbr_model::Secret<KeyMaterial>,
}

impl std::fmt::Debug for AscAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key material is a credential: the debug shape names the two
        // public identifiers and never the wrapped bytes (HM-79 A5).
        f.debug_struct("AscAuth")
            .field("key_id", &self.key_id)
            .field("issuer_id", &self.issuer_id)
            .finish_non_exhaustive()
    }
}

impl AscAuth {
    /// Builds the auth from the decoded contents of the `.p8` file Apple
    /// issues (a PKCS#8 `PrivateKeyInfo`).
    ///
    /// # Errors
    ///
    /// [`DistError::KeyUnreadable`] when the DER does not decode as a
    /// P-256 signing key (checked eagerly, at construction).
    pub fn from_pkcs8_der(
        key_id: impl Into<String>,
        issuer_id: impl Into<String>,
        der: &hbr_model::Secret<Vec<u8>>,
    ) -> DistResult<Self> {
        SigningKey::from_pkcs8_der(der.expose()).map_err(|detail| DistError::KeyUnreadable {
            detail: detail.to_string(),
        })?;
        Ok(Self {
            key_id: key_id.into(),
            issuer_id: issuer_id.into(),
            key: hbr_model::Secret::new(KeyMaterial::Pkcs8Der(der.expose().clone())),
        })
    }

    /// Builds the auth from a raw 32-byte P-256 scalar (the test and demo
    /// path; production keys arrive as `.p8` DER).
    ///
    /// # Errors
    ///
    /// [`DistError::KeyUnreadable`] when the bytes are not a valid scalar.
    pub fn from_raw_scalar(
        key_id: impl Into<String>,
        issuer_id: impl Into<String>,
        scalar: &hbr_model::Secret<Vec<u8>>,
    ) -> DistResult<Self> {
        let bytes: [u8; 32] =
            scalar
                .expose()
                .as_slice()
                .try_into()
                .map_err(|_| DistError::KeyUnreadable {
                    detail: format!(
                        "the raw scalar is {} bytes, not the 32 a P-256 scalar needs",
                        scalar.expose().len()
                    ),
                })?;
        SigningKey::from_bytes(&FieldBytes::from(bytes)).map_err(|detail| {
            DistError::KeyUnreadable {
                detail: detail.to_string(),
            }
        })?;
        Ok(Self {
            key_id: key_id.into(),
            issuer_id: issuer_id.into(),
            key: hbr_model::Secret::new(KeyMaterial::RawScalar(bytes)),
        })
    }

    /// The `kid` header claim every token carries.
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// The `iss` claim every token carries.
    #[must_use]
    pub fn issuer_id(&self) -> &str {
        &self.issuer_id
    }

    /// Signs the ES256 bearer token for the fixed instant `now_unix`
    /// (A3: deterministic given a fixed clock). The claims are
    /// `iss`/`iat`/`exp`/`aud`; the signature is RFC 6979 deterministic
    /// ECDSA over the signing input, so identical inputs yield identical
    /// token bytes.
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the key arithmetic or the claim
    /// construction fails (the fixed clock overflowing the lifetime).
    pub fn bearer_token(&self, now_unix: u64) -> DistResult<String> {
        let exp = now_unix
            .checked_add(TOKEN_LIFETIME_SECONDS)
            .ok_or_else(|| DistError::JwtSignFailed {
                detail: format!(
                    "the fixed clock {now_unix} overflows the {TOKEN_LIFETIME_SECONDS}-second \
                     token lifetime"
                ),
            })?;
        let header = serde_json::json!({
            "alg": "ES256",
            "kid": self.key_id,
            "typ": "JWT",
        });
        let claims = serde_json::json!({
            "aud": ASC_AUDIENCE,
            "exp": exp,
            "iat": now_unix,
            "iss": self.issuer_id,
        });
        let signing_input = format!(
            "{}.{}",
            base64url::encode(header.to_string().as_bytes()),
            base64url::encode(claims.to_string().as_bytes())
        );
        let key = self.signing_key()?;
        let signature: Signature = key.sign(signing_input.as_bytes());
        Ok(format!(
            "{signing_input}.{}",
            base64url::encode(signature.to_bytes().as_slice())
        ))
    }

    /// The signing key parsed fresh from the zeroized-held material: the
    /// parsed key never outlives this call, so only the wrapped source
    /// bytes persist (and they zeroize with the auth).
    fn signing_key(&self) -> DistResult<SigningKey> {
        match self.key.expose() {
            KeyMaterial::Pkcs8Der(der) => {
                SigningKey::from_pkcs8_der(der).map_err(|detail| DistError::KeyUnreadable {
                    detail: detail.to_string(),
                })
            }
            KeyMaterial::RawScalar(bytes) => SigningKey::from_bytes(&FieldBytes::from(*bytes))
                .map_err(|detail| DistError::KeyUnreadable {
                    detail: detail.to_string(),
                }),
        }
    }
}
