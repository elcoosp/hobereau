//! The identity seam (HM-80 scope: "Identity sources: Keychain via
//! codesign/security delegation on macOS; PKCS#12 and PEM in Rust
//! (`RustCrypto`); remote signer trait for KMS/HSM later"). A
//! [`CodeSignIdentity`] is a certificate chain (leaf first) plus a
//! signing key, loaded from a PKCS#12 container (RFC 7292, decoded with
//! the `RustCrypto` `pkcs12`/`pkcs8` crates) or from PEM (PKCS#8 key +
//! concatenated certificates). No Keychain, no tool invocation — every
//! byte is parsed in Rust. The private key is wrapped in
//! [`hbr_model::Secret`] the moment it loads (HM-79): it is zeroized on
//! drop and never rendered (A5).

use der::asn1::ObjectIdentifier;
use der::{Decode, Encode, Tagged};
use hbr_model::Secret;
// The key-loading traits and the digest type ride the unified 0.11-era
// crypto stack: `rsa` 0.10 and `p256` 0.14 re-export the same
// `pkcs8` 0.11 / `signature` 3.0 crates, so one import serves both key
// halves. The crate's direct `pkcs8` 0.10 (the `encryption` feature)
// stays for the PBES2 shrouded-key path below.
use rsa::pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _};
use sha2::Sha256;
use x509_cert::certificate::Certificate;

use crate::error::{SignError, SignResult};

/// The EC public-key algorithm OID (RFC 5480).
const EC_PUBLIC_KEY_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
/// The P-256 curve OID (RFC 5480 prime256v1).
const PRIME256V1_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
/// The RSA public-key algorithm OID (RFC 8017).
const RSA_ENCRYPTION_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
/// The PBES2 encryption-scheme OID (RFC 8018) for the authenticated-safe
/// `encryptedData` variant the loader decrypts itself (the shrouded key
/// bag rides through `pkcs8::EncryptedPrivateKeyInfo`, which handles its
/// own PBES2).
const PBES2_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.5.13");
/// The CMS `encryptedData` content type (RFC 5652) — how OpenSSL packs
/// the authenticated safe by default.
const ID_ENCRYPTED_DATA_OID: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.6");
/// The CMS `data` content type (RFC 5652).
const ID_DATA_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
/// The SHA-256 digest OID (RFC 5912), the MAC digest this loader accepts.
const ID_SHA256_OID: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");

/// The signing key of a loaded identity. The plan names ECDSA/RSA via
/// the `RustCrypto` stack; other algorithms refuse with
/// [`SignError::IdentityKeyUnsupported`] (`HBR-1405`), never silently.
#[derive(Clone)]
pub enum IdentityKey {
    /// An ECDSA P-256 key (the test CA and modern Developer ID
    /// alternates). Signs deterministic ECDSA (RFC 6979) with SHA-256.
    EcdsaP256(p256::ecdsa::SigningKey),
    /// An RSA key over SHA-256 with PKCS#1 v1.5 padding — the shape real
    /// `codesign` identity signing produces for Developer ID
    /// certificates. Boxed: the RSA private key dwarfs the EC variant.
    RsaPkcs1Sha256(Box<rsa::pkcs1v15::SigningKey<rsa::sha2::Sha256>>),
}

impl IdentityKey {
    /// Signs `message` with the identity key. ECDSA signatures are the
    /// DER-encoded `ECDSA-Sig-Value`, RSA signatures the raw PKCS#1 v1.5
    /// `s` bytes; both ride the CMS `SignatureValue` OCTET STRING as-is.
    ///
    /// # Errors
    ///
    /// [`SignError::CmsSignatureInvalid`] when the key rejects the
    /// message (never observed for the supported algorithms).
    pub fn sign(&self, message: &[u8]) -> SignResult<Vec<u8>> {
        // One `signature` (3.0) serves both key halves: `p256` 0.14 and
        // `rsa` 0.10 re-export the same crate.
        use rsa::signature::{SignatureEncoding as _, Signer as _};
        match self {
            IdentityKey::EcdsaP256(key) => {
                let signature: p256::ecdsa::Signature = key.sign(message);
                Ok(signature.to_der().to_vec())
            }
            IdentityKey::RsaPkcs1Sha256(key) => {
                let signature: rsa::pkcs1v15::Signature = key.sign(message);
                Ok(signature.to_vec())
            }
        }
    }
}

/// A loaded signing identity: the certificate chain (leaf first) and the
/// signing key. The chain is what the CMS embeds; the key is what signs.
pub struct CodeSignIdentity {
    /// The certificate chain, leaf first (the CMS `certificates` set).
    pub chain: Vec<Certificate>,
    /// The signing key (private; never rendered).
    key: IdentityKey,
    /// The PKCS#8 DER of the key, wrapped for zeroize-on-drop and
    /// explicit-reveal-only access (HM-79 `Secret`; A5).
    key_secret: Secret<Vec<u8>>,
}

impl Clone for CodeSignIdentity {
    fn clone(&self) -> Self {
        // The Secret is rebuilt from the signing key's canonical DER;
        // cloning never reads the raw bytes back from the Secret (the
        // key objects are cloned directly). Both arms collapse to an
        // `Option`: the RSA key encodes through `rsa`'s own `pkcs8`
        // (0.11 in the 0.10 series) while the P-256 key encodes through
        // the crate's direct `pkcs8` 0.10, and the fallback below
        // discards the cause either way.
        let key_secret = match &self.key {
            IdentityKey::EcdsaP256(key) => key
                .to_pkcs8_der()
                .ok()
                .map(|document| document.as_bytes().to_vec()),
            IdentityKey::RsaPkcs1Sha256(key) => key
                .as_ref()
                .to_pkcs8_der()
                .ok()
                .map(|document| document.as_bytes().to_vec()),
        }
        .map_or_else(
            || Secret::new(self.key_secret.expose().clone()),
            Secret::new,
        );
        Self {
            chain: self.chain.clone(),
            key: self.key.clone(),
            key_secret,
        }
    }
}

impl std::fmt::Debug for CodeSignIdentity {
    /// Never renders key material (A5): the chain's leaf fingerprint and
    /// the chain length only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeSignIdentity")
            .field("chain_len", &self.chain.len())
            .field("leaf_sha1", &self.leaf_fingerprint_sha1())
            .field("key", &"<redacted>")
            // The chain and the Secret stay out of the rendering on
            // purpose (A5): the Debug contract is the fingerprint only.
            .finish_non_exhaustive()
    }
}

impl CodeSignIdentity {
    /// Loads an identity from a PKCS#12 container (RFC 7292). The
    /// container's MAC is verified when present (SHA-256, OpenSSL 3's
    /// default); the authenticated safe must be plain `data` or PBES2
    /// `encryptedData` (OpenSSL 3's default packing); the key bag must
    /// be a `pkcs8ShroudedKeyBag`. The container in
    /// `tests/fixtures/hm80/` is produced by the real `openssl pkcs12`
    /// tool, so this loader is proven against an external producer.
    ///
    /// # Errors
    ///
    /// [`SignError::IdentityUnreadable`] (`HBR-1404`) when the container,
    /// its MAC, its PBES2 packing or its key bag does not decode,
    /// [`SignError::IdentityKeyUnsupported`] (`HBR-1405`) when the key is
    /// not ECDSA P-256 or RSA.
    pub fn from_pkcs12(container: &[u8], password: &str) -> SignResult<Self> {
        let unreadable = |detail: String| SignError::IdentityUnreadable { detail };
        let pfx = pkcs12::pfx::Pfx::from_der(container).map_err(|error| {
            unreadable(format!("the PKCS#12 container does not parse: {error}"))
        })?;
        // The MAC covers the full OCTET STRING TLV of the authSafe
        // content field (OpenSSL's convention; pinned by the T1 test
        // against the recorded fixture digest).
        let mac_input = pfx.auth_safe.content.value();
        let content_bytes = octet_string_content(&pfx.auth_safe.content).ok_or_else(|| {
            unreadable("the authenticated safe is not an octet-string content".to_owned())
        })?;
        if let Some(mac_data) = &pfx.mac_data {
            verify_container_mac(mac_input, mac_data, password, &unreadable)?;
        }

        // The authenticated safe: plain data or PBES2-encrypted data.
        let safe_bytes = match pfx.auth_safe.content_type {
            oid if oid == ID_ENCRYPTED_DATA_OID => {
                let encrypted = cms::encrypted_data::EncryptedData::from_der(content_bytes)
                    .map_err(|error| {
                        unreadable(format!("the encrypted safe does not parse: {error}"))
                    })?;
                let info = &encrypted.enc_content_info;
                let ciphertext = info
                    .encrypted_content
                    .as_ref()
                    .ok_or_else(|| unreadable("the encrypted safe has no content".to_owned()))?
                    .as_bytes();
                pbes2_decrypt(&info.content_enc_alg, ciphertext, password, &unreadable)?
            }
            oid if oid == ID_DATA_OID => content_bytes.to_vec(),
            oid => {
                return Err(unreadable(format!(
                    "the authenticated safe content type {oid} is unsupported (data or encryptedData)"
                )));
            }
        };
        // Walk the bags: certificate bags build the chain, the shrouded
        // key bag becomes the identity key.
        let safe = decode_sequence_of::<cms::content_info::ContentInfo>(sequence_body(
            &safe_bytes,
            &unreadable,
        )?)
        .map_err(|error| unreadable(format!("the authenticated safe does not parse: {error}")))?;
        let mut chain = Vec::new();
        let mut key: Option<IdentityKey> = None;
        let mut key_der: Option<Vec<u8>> = None;
        for content_info in &safe {
            let contents = decode_safe_entry(content_info, password, &unreadable)?;
            let bags = decode_sequence_of::<pkcs12::safe_bag::SafeBag>(sequence_body(
                &contents,
                &unreadable,
            )?)
            .map_err(|error| unreadable(format!("the safe contents do not parse: {error}")))?;
            for bag in &bags {
                // The bagValue the SafeBag carries is the raw TLV of
                // the [0] EXPLICIT wrapper — strip its header before
                // the typed bag decode.
                let header_len = der_tlv_header_len(&bag.bag_value)
                    .ok_or_else(|| unreadable("the bag value header is incomplete".to_owned()))?;
                let bag_body = bag
                    .bag_value
                    .get(header_len..)
                    .ok_or_else(|| unreadable("the bag value is truncated".to_owned()))?;
                if bag.bag_id == pkcs12::PKCS_12_CERT_BAG_OID {
                    let cert_bag =
                        pkcs12::cert_type::CertBag::from_der(bag_body).map_err(|error| {
                            unreadable(format!("the cert bag does not parse: {error}"))
                        })?;
                    let cert =
                        Certificate::from_der(cert_bag.cert_value.as_bytes()).map_err(|error| {
                            unreadable(format!("the bagged certificate does not parse: {error}"))
                        })?;
                    chain.push(cert);
                } else if bag.bag_id == pkcs12::PKCS_12_PKCS8_KEY_BAG_OID {
                    let encrypted_key = pkcs8::EncryptedPrivateKeyInfo::from_der(bag_body)
                        .map_err(|error| {
                            unreadable(format!("the shrouded key bag does not parse: {error}"))
                        })?;
                    let document = encrypted_key.decrypt(password).map_err(|error| {
                        unreadable(format!("the shrouded key bag does not decrypt: {error}"))
                    })?;
                    let (resolved_key, resolved_der) =
                        identity_key_from_pkcs8(document.as_bytes())?;
                    key = Some(resolved_key);
                    key_der = Some(resolved_der);
                } else {
                    return Err(unreadable(format!(
                        "the bag {} is unsupported (certBag or pkcs8ShroudedKeyBag)",
                        bag.bag_id
                    )));
                }
            }
        }
        let key = key.ok_or_else(|| {
            unreadable(
                "the container carries no shrouded key bag (the identity has no key)".to_owned(),
            )
        })?;
        let key_der = key_der.ok_or_else(|| {
            unreadable("the key DER is missing after the key bag resolved".to_owned())
        })?;
        if chain.is_empty() {
            return Err(unreadable(
                "the container carries no certificate bag (the identity has no chain)".to_owned(),
            ));
        }
        Ok(Self {
            chain,
            key,
            key_secret: Secret::new(key_der),
        })
    }

    /// Loads an identity from PEM: a PKCS#8 private key block plus zero
    /// or more certificate blocks (concatenated, leaf first). The
    /// key/chain correspondence is the caller's contract, exactly as the
    /// PEM files on disk read.
    ///
    /// # Errors
    ///
    /// [`SignError::IdentityUnreadable`] (`HBR-1404`) when a block does
    /// not decode, [`SignError::IdentityKeyUnsupported`] (`HBR-1405`)
    /// when the key is not ECDSA P-256 or RSA.
    pub fn from_pem(key_pem: &[u8], chain_pem: &[u8]) -> SignResult<Self> {
        let unreadable = |detail: String| SignError::IdentityUnreadable { detail };
        let blocks = pem_blocks(key_pem, &unreadable);
        let key_der = blocks
            .first()
            .ok_or_else(|| unreadable("the key PEM carries no block".to_owned()))?;
        let (key, key_der) = identity_key_from_pkcs8(key_der)?;
        let mut chain = Vec::new();
        for block in pem_blocks(chain_pem, &unreadable) {
            let certificate = Certificate::from_der(&block).map_err(|error| {
                unreadable(format!("a PEM certificate block does not decode: {error}"))
            })?;
            chain.push(certificate);
        }
        if chain.is_empty() {
            return Err(unreadable(
                "the PEM chain carries no certificate block".to_owned(),
            ));
        }
        Ok(Self {
            chain,
            key,
            key_secret: Secret::new(key_der),
        })
    }

    /// The leaf certificate (chain element 0; the loader keeps the chain
    /// leaf-first and refuses an empty chain).
    ///
    /// # Errors
    ///
    /// [`SignError::IdentityUnreadable`] when the chain is empty (never
    /// observed through the loaders, which refuse empty chains).
    ///
    /// # Panics
    ///
    /// Never through the loaders: they refuse an empty chain at
    /// construction, so the `first` unwrap is unreachable in practice.
    #[must_use]
    pub fn leaf(&self) -> &Certificate {
        self.chain
            .first()
            .expect("the loader refuses an empty chain")
    }

    /// Rebuilds the identity over a different chain (the leaf must stay
    /// element 0). Used to prove chain-gap reporting (A1).
    #[must_use]
    pub fn with_chain(&self, chain: Vec<Certificate>) -> Self {
        Self {
            chain,
            key: self.key.clone(),
            key_secret: Secret::new(self.key_secret.expose().clone()),
        }
    }

    /// The signing key (the private seam the CMS emission calls).
    pub(crate) fn key(&self) -> &IdentityKey {
        &self.key
    }

    /// The PKCS#8 DER of the private key, behind the HM-79 [`Secret`]
    /// (explicit reveal only; the redaction test uses it to prove the
    /// scrubbing, A5).
    #[must_use]
    pub fn key_secret(&self) -> &Secret<Vec<u8>> {
        &self.key_secret
    }

    /// The SHA-1 fingerprint of the leaf certificate DER (the codesign
    /// convention for naming a signing identity). Safe to render — it is
    /// derived from public material.
    #[must_use]
    pub fn leaf_fingerprint_sha1(&self) -> String {
        let leaf = self.leaf();
        leaf.to_der()
            .map(|der| crate::cms::sha1_hex(&der))
            .unwrap_or_default()
    }
}

/// Verifies the PKCS#12 container MAC over the authSafe content octets
/// (`RFC 7292` §4): the SHA-256 RFC 7292 KDF, the exact inputs the real
/// `openssl pkcs12` tool recorded for the committed fixture.
fn verify_container_mac(
    mac_input: &[u8],
    mac_data: &pkcs12::mac_data::MacData,
    password: &str,
    unreadable: &dyn Fn(String) -> SignError,
) -> SignResult<()> {
    use hmac::Mac as _;
    let algorithm = mac_data.mac.algorithm.oid;
    if algorithm != ID_SHA256_OID {
        return Err(unreadable(format!(
            "the container MAC digest {algorithm} is unsupported (SHA-256 only)"
        )));
    }
    let mac_key = pkcs12::kdf::derive_key_utf8::<Sha256>(
        password,
        mac_data.mac_salt.as_bytes(),
        pkcs12::kdf::Pkcs12KeyType::Mac,
        mac_data.iterations,
        32,
    )
    .map_err(|error| unreadable(format!("the MAC key derivation failed: {error}")))?;
    let mut mac = <hmac::Hmac<Sha256> as hmac::Mac>::new_from_slice(&mac_key)
        .map_err(|_| unreadable("the MAC key length is invalid".to_owned()))?;
    mac.update(mac_input);
    let computed = mac.finalize().into_bytes();
    let expected = mac_data.mac.digest.as_bytes();
    if computed.as_slice() != expected {
        return Err(unreadable(
            "the container MAC does not verify (wrong password or corrupted container)".to_owned(),
        ));
    }
    Ok(())
}

/// Decodes one authenticated-safe entry into its bag bytes: plain `data`
/// (an OCTET STRING) or PBES2 `encryptedData` (the [0] EXPLICIT content
/// is the `EncryptedData` SEQUENCE itself, not an octet string).
fn decode_safe_entry(
    content_info: &cms::content_info::ContentInfo,
    password: &str,
    unreadable: &dyn Fn(String) -> SignError,
) -> SignResult<Vec<u8>> {
    match content_info.content_type {
        oid if oid == ID_ENCRYPTED_DATA_OID => {
            let encrypted_tlv = content_info.content.to_der().map_err(|error| {
                unreadable(format!("the safe entry does not re-encode: {error}"))
            })?;
            let encrypted =
                cms::encrypted_data::EncryptedData::from_der(&encrypted_tlv).map_err(|error| {
                    unreadable(format!("the encrypted safe entry does not parse: {error}"))
                })?;
            let info = &encrypted.enc_content_info;
            let ciphertext = info
                .encrypted_content
                .as_ref()
                .ok_or_else(|| unreadable("the encrypted safe entry has no content".to_owned()))?
                .as_bytes();
            pbes2_decrypt(&info.content_enc_alg, ciphertext, password, unreadable)
        }
        oid if oid == ID_DATA_OID => octet_string_content(&content_info.content)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| unreadable("the safe entry is not an octet-string content".to_owned())),
        oid => Err(unreadable(format!(
            "the safe entry {oid} is unsupported (data or encryptedData)"
        ))),
    }
}

/// The content bytes of a SEQUENCE TLV (the value the SEQUENCE OF walk
/// covers; the loaders receive full TLVs through the OCTET STRING
/// contents).
fn sequence_body<'a>(
    bytes: &'a [u8],
    unreadable: &dyn Fn(String) -> SignError,
) -> SignResult<&'a [u8]> {
    let header_len = der_tlv_header_len(bytes)
        .ok_or_else(|| unreadable("the SEQUENCE header is incomplete".to_owned()))?;
    bytes
        .get(header_len..)
        .ok_or_else(|| unreadable("the SEQUENCE header length exceeds the encoding".to_owned()))
}

/// The TLV header length of one DER encoding (tag byte + short- or
/// long-form length); the minimal parse (der's `Header::from_der`
/// demands a header-only message, never the wrapper-plus-body slices
/// the loaders work with).
pub(crate) fn der_tlv_header_len(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 2 {
        return None;
    }
    let first = bytes[1] as usize;
    if first < 0x80 {
        Some(2)
    } else {
        let count = first & 0x7F;
        Some(2 + count)
    }
}

/// Decodes a SEQUENCE OF by walking the TLVs (the arbitrary-length form;
/// `der::asn1::SequenceOf` is the fixed-size array variant).
fn decode_sequence_of<'a, T: der::Decode<'a>>(bytes: &'a [u8]) -> der::Result<Vec<T>> {
    use der::Reader as _;
    let mut reader = der::SliceReader::new(bytes)?;
    let mut out = Vec::new();
    while !reader.is_finished() {
        out.push(T::decode(&mut reader)?);
    }
    Ok(out)
}

/// The PBES2 KDF shape this loader accepts (PBKDF2 with the SHA-256 or
/// SHA-512 PRF; OpenSSL 3 defaults to SHA-256).
struct KdfShape {
    salt: Vec<u8>,
    rounds: u32,
    prf_sha256: bool,
}

fn kdf_shape(
    kdf: &pkcs5::pbes2::Kdf<'_>,
    unreadable: &dyn Fn(String) -> SignError,
) -> SignResult<KdfShape> {
    match kdf {
        pkcs5::pbes2::Kdf::Pbkdf2(params) => {
            let prf_sha256 = match params.prf {
                pkcs5::pbes2::Pbkdf2Prf::HmacWithSha256 => true,
                pkcs5::pbes2::Pbkdf2Prf::HmacWithSha512 => false,
                other => {
                    return Err(unreadable(format!(
                        "the PBES2 PRF {other:?} is unsupported (SHA-256/SHA-512 PBKDF2)"
                    )));
                }
            };
            Ok(KdfShape {
                salt: params.salt.to_vec(),
                rounds: params.iteration_count,
                prf_sha256,
            })
        }
        _ => Err(unreadable(
            "the PBES2 KDF is unsupported (PBKDF2 only)".to_owned(),
        )),
    }
}

/// Decrypts one PBES2-protected body (the authenticated safe entries
/// OpenSSL 3 packs: PBKDF2-SHA256/SHA-512 with AES-256/128-CBC).
fn pbes2_decrypt(
    algorithm: &spki::AlgorithmIdentifierOwned,
    ciphertext: &[u8],
    password: &str,
    unreadable: &dyn Fn(String) -> SignError,
) -> SignResult<Vec<u8>> {
    if algorithm.oid != PBES2_OID {
        return Err(unreadable(format!(
            "the safe encryption {} is unsupported (PBES2 only)",
            algorithm.oid
        )));
    }
    let params_any = algorithm
        .parameters
        .as_ref()
        .ok_or_else(|| unreadable("the PBES2 parameters are missing".to_owned()))?;
    let params_der = params_any
        .to_der()
        .map_err(|error| unreadable(format!("the PBES2 parameters do not encode: {error}")))?;
    let params = pkcs5::pbes2::Parameters::from_der(params_der.as_slice())
        .map_err(|error| unreadable(format!("the PBES2 parameters do not parse: {error}")))?;
    // The cipher decides the key length (AES-256: 32 bytes) — never the
    // IV (16 bytes for every AES-CBC variant).
    let (key_len, iv): (usize, Vec<u8>) = match params.encryption {
        pkcs5::pbes2::EncryptionScheme::Aes256Cbc { iv } => (32, iv.to_vec()),
        pkcs5::pbes2::EncryptionScheme::Aes128Cbc { iv } => (16, iv.to_vec()),
        scheme => {
            return Err(unreadable(format!(
                "the safe cipher {scheme:?} is unsupported (AES-CBC only)"
            )));
        }
    };
    // RFC 8018 §6.2: the KDF derives ONLY the key; the IV rides the
    // encryption-scheme parameters directly.
    let KdfShape {
        salt,
        rounds,
        prf_sha256,
    } = kdf_shape(&params.kdf, &unreadable)?;
    let key = pbes2_derive(password, &salt, rounds, prf_sha256, key_len);
    pbes2_cbc_decrypt(&key, &iv, ciphertext, &unreadable)
}

/// Runs PBKDF2 with the chosen PRF over `length` output bytes.
fn pbes2_derive(
    password: &str,
    salt: &[u8],
    rounds: u32,
    prf_sha256: bool,
    length: usize,
) -> Vec<u8> {
    let mut out = vec![0_u8; length];
    if prf_sha256 {
        pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, rounds, &mut out);
    } else {
        pbkdf2::pbkdf2_hmac::<sha2::Sha512>(password.as_bytes(), salt, rounds, &mut out);
    }
    out
}

/// AES-CBC decrypt with PKCS#7 unpadding (the PBES2 cipher body).
fn pbes2_cbc_decrypt(
    key: &[u8],
    iv: &[u8],
    ciphertext: &[u8],
    unreadable: &dyn Fn(String) -> SignError,
) -> SignResult<Vec<u8>> {
    use cbc::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
    type Aes256Cbc = cbc::Decryptor<aes::Aes256>;
    type Aes128Cbc = cbc::Decryptor<aes::Aes128>;

    match key.len() {
        32 => {
            let decryptor = Aes256Cbc::new_from_slices(key, iv)
                .map_err(|error| unreadable(format!("the AES-256 key is invalid: {error}")))?;
            decryptor
                .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
                .map_err(|error| {
                    unreadable(format!(
                        "the PBES2 cipher body does not unpad: {error} (wrong password?)"
                    ))
                })
        }
        16 => {
            let decryptor = Aes128Cbc::new_from_slices(key, iv)
                .map_err(|error| unreadable(format!("the AES-128 key is invalid: {error}")))?;
            decryptor
                .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
                .map_err(|error| {
                    unreadable(format!(
                        "the PBES2 cipher body does not unpad: {error} (wrong password?)"
                    ))
                })
        }
        length => Err(unreadable(format!(
            "the PBES2 key length {length} is unsupported (AES-128/256)"
        ))),
    }
}

/// Resolves a PKCS#8 `PrivateKeyInfo` into the [`IdentityKey`] and its
/// canonical DER. Unsupported algorithms refuse with `HBR-1405` (P2:
/// typed, named, remediated — never guessed).
fn identity_key_from_pkcs8(pkcs8_der: &[u8]) -> SignResult<(IdentityKey, Vec<u8>)> {
    let unsupported = |detail: String| SignError::IdentityKeyUnsupported { detail };
    let info = pkcs8::PrivateKeyInfo::try_from(pkcs8_der).map_err(|error| {
        unsupported(format!("the PKCS#8 PrivateKeyInfo does not parse: {error}"))
    })?;
    let key = match info.algorithm.oid {
        oid if oid == EC_PUBLIC_KEY_OID => {
            let curve = info
                .algorithm
                .parameters
                .as_ref()
                .and_then(|any| any.decode_as::<ObjectIdentifier>().ok())
                .ok_or_else(|| unsupported("the EC key carries no curve parameter".to_owned()))?;
            if curve != PRIME256V1_OID {
                return Err(unsupported(format!(
                    "the EC curve {curve} is unsupported (P-256 only)"
                )));
            }
            IdentityKey::EcdsaP256(
                p256::ecdsa::SigningKey::from_pkcs8_der(pkcs8_der).map_err(|error| {
                    unsupported(format!("the P-256 key does not load: {error}"))
                })?,
            )
        }
        oid if oid == RSA_ENCRYPTION_OID => {
            let private_key = rsa::PrivateKey::from_pkcs8_der(pkcs8_der)
                .map_err(|error| unsupported(format!("the RSA key does not load: {error}")))?;
            IdentityKey::RsaPkcs1Sha256(Box::new(
                rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(private_key),
            ))
        }
        oid => {
            return Err(unsupported(format!(
                "the key algorithm {oid} is unsupported (ECDSA P-256 or RSA)"
            )));
        }
    };
    let der = pkcs8_der.to_vec();
    Ok((key, der))
}

/// Splits a PEM buffer into its DER payloads (every block in order).
fn pem_blocks(pem: &[u8], unreadable: &dyn Fn(String) -> SignError) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(pem);
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.by_ref().next() {
        if line.starts_with("-----BEGIN ") {
            // The whole block (markers included) is what the RFC 7468
            // decoder validates and strips.
            let mut block = String::from(line);
            block.push('\n');
            for content in lines.by_ref() {
                block.push_str(content.trim());
                block.push('\n');
                if content.starts_with("-----END ") {
                    break;
                }
            }
            let decoded = pem_rfc7468::decode_vec(block.as_bytes())
                .map_err(|error| unreadable(format!("a PEM block does not decode: {error}")))
                .map(|(_, der)| der)
                .unwrap_or_default();
            out.push(decoded);
        }
    }
    out
}

/// The extra octet-string helper: the CMS `ContentInfo` content is an
/// `Any`; for `data` and the authenticated safe it is an OCTET STRING.
/// Extracts the content octets (never re-encodes).
fn octet_string_content(any: &der::Any) -> Option<&[u8]> {
    if any.tag() != der::Tag::OctetString {
        return None;
    }
    // `Any::value` is the OCTET STRING's value — the embedded encoding,
    // header already sliced off by the Any parse.
    Some(any.value())
}

#[cfg(test)]
mod t1_mac {
    use super::*;
    use hmac::Mac as _;

    /// T1: the container MAC reproduces the recorded digest — the RFC
    /// 7292 KDF (`RustCrypto` `pkcs12::kdf`, SHA-256 PRF, the `BMPString`
    /// password) over the full authSafe content TLV, the exact inputs
    /// the real `openssl pkcs12` tool used for the committed fixture.
    #[test]
    fn t1_the_container_mac_verifies_the_recorded_openssl_digest() {
        let container = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/hm80/identity.p12"
        ))
        .expect("the fixture is present");
        let pfx = pkcs12::pfx::Pfx::from_der(&container).expect("the PFX parses");
        let mac_data = pfx.mac_data.as_ref().expect("the container carries a MAC");
        let key = pkcs12::kdf::derive_key_utf8::<Sha256>(
            "hbr-test-pass",
            mac_data.mac_salt.as_bytes(),
            pkcs12::kdf::Pkcs12KeyType::Mac,
            mac_data.iterations,
            32,
        )
        .expect("the MAC key derives");
        let mut mac = hmac::Hmac::<Sha256>::new_from_slice(&key).expect("the key length");
        mac.update(pfx.auth_safe.content.value());
        let computed = mac.finalize().into_bytes();
        assert_eq!(
            computed.as_slice(),
            mac_data.mac.digest.as_bytes(),
            "the RFC 7292 MAC over the full content TLV reproduces the openssl digest"
        );
    }
}
